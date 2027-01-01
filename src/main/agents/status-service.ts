import { rmSync } from 'node:fs';
import { join } from 'node:path';
import { afterUserInput, reduceStatus, type UserInputKind } from '@shared/agents/status-rules';
import { summarize, withTeam, type TeamSummary } from '@shared/agents/team-status';
import { REPORT_TO_STATE, type AgentReport } from '@shared/osc/protocol';
import type { AgentId } from '@shared/types/agent';
import type { AgentState, AgentStatus, AgentStatusEvent, StatusReason } from '@shared/types/agent-status';
import type { SessionId } from '@shared/types/session';
import type { TeamMember, TeamTaskEvent } from '@shared/types/team';
import { TranscriptModelWatch } from './status/model-watch';
import { cleanModel } from './status/parse';
import { EventSpool, type EventMeta } from './status/spool';

export interface StatusServiceDeps {
  /** `<userData>/agent-events` */
  root: string;
  /** Whether the window is focused (a tab in front of a window in the background is not being looked at). */
  windowFocused: () => boolean;
  /** Only a tab that runs an agent may have its status changed by an event file (a one-shot `claude -p` in a shell must not). */
  acceptsEvents?: (id: SessionId) => boolean;
  /** Diagnostics: state changes and dropped events (names only, never prompt or output text). */
  log?: (message: string, extra?: unknown) => void;
  /** How long an agent may stay `starting` without any event (tests shorten it). */
  noEventsMs?: number;
  /** What the agent is doing now, for the name of the tab; null once it is not working on anything. */
  onActivity?: (id: SessionId, activity: string | null) => void;
  /** Conversation title reported by the agent; null when cleared (e.g. /clear). */
  onTopic?: (id: SessionId, topic: string | null) => void;
  /** A subagent or teammate of the agent in a tab did something (its hooks); the agent's own state is not touched. */
  onSubagent?: (id: SessionId, s: NonNullable<AgentStatusEvent['subagent']>) => void;
  /** The task list of the team of the agent in a tab changed. */
  onTask?: (id: SessionId, task: TeamTaskEvent) => void;
  /** The agent ended a turn and said which of its subagents still run. */
  onRunning?: (id: SessionId, ids: string[]) => void;
  /** The person pressed Esc or Ctrl+C while a member of the team was asking: the request is gone. */
  onInterrupt?: (id: SessionId) => void;
  /** How long a team that has just gone quiet still counts as busy (tests shorten it). */
  settleMs?: number;
  /** Where to read a transcript the agent named (a path as the agent sees it); null when it cannot be reached from here. */
  transcriptFile?: (id: SessionId, agentPath: string) => string | null;
  onChanged: (status: AgentStatus | null, id: SessionId) => void;
  now?: () => number;
}

/**
 * The single owner of agent status in the main process. Facts come from adapters (hooks, notify), from the PTY lifecycle
 * and from plain terminal signals; they are merged by the pure rules in `@shared/agents/status-rules`.
 * With no trustworthy signal a tab's state is `unknown`: output text is never interpreted.
 */
/** States in which the agent is busy with something, so what it does is worth showing. */
const ACTIVE = new Set<AgentState>(['working', 'needs-approval', 'waiting']);

export const NO_EVENTS_MS = 20_000;

/** A teammate that goes idle wakes its lead a moment later: the tab is not called finished in between. */
export const SETTLE_MS = 3000;

/** How long after an agent's own report the PostToolUse of the call that made it is still ignored. */
const REPORT_HOLD_MS = 3000;

export class AgentStatusService {
  /** What each tab shows. */
  private status = new Map<SessionId, AgentStatus>();
  /** What the agent of each tab says about itself, before its team is taken into account. */
  private own = new Map<SessionId, AgentStatus>();
  private teams = new Map<SessionId, TeamSummary>();
  private settling = new Map<SessionId, ReturnType<typeof setTimeout>>();
  private spools = new Map<SessionId, EventSpool>();
  private readonly now: () => number;

  constructor(private readonly deps: StatusServiceDeps) {
    this.now = deps.now ?? Date.now;
  }

  private activeId: SessionId | null = null;

  private watching(id: SessionId): boolean {
    return id === this.activeId && this.deps.windowFocused();
  }

  /** The renderer's front tab (or the window gaining focus): whatever it has to say is now seen. */
  setActive(id: SessionId | null): void {
    this.activeId = id;
    if (id && this.deps.windowFocused()) this.markRead(id);
  }

  spoolDir(id: SessionId): string {
    return join(this.deps.root, id);
  }

  settingsPath(id: SessionId): string {
    return join(this.deps.root, `${id}.settings.json`);
  }

  agySettingsPath(id: SessionId): string {
    return join(this.deps.root, `${id}.agy-settings.json`);
  }

  /** Starts listening for the hook events of a tab; returns the directory the agent must write to. */
  watch(id: SessionId, nonce: string): string {
    this.spools.get(id)?.stop(); // never two watchers on one tab (a restart, a re-attach)
    const spool = new EventSpool(this.spoolDir(id), id, nonce, (e, meta) => this.apply(e, meta), this.now, this.deps.log);
    this.spools.set(id, spool);
    spool.start();
    return spool.dir;
  }

  private startTimers = new Map<SessionId, ReturnType<typeof setTimeout>>();
  private lastSentAt = new Map<SessionId, number>();

  /**
   * A tab that starts an agent. With hooks in place it is `starting` until the agent's first event; if none comes within
   * `NO_EVENTS_MS` it becomes `unknown` (the time only ever lowers it to unknown, it never confirms anything).
   * Without hooks (nothing will ever be reported) it is `unknown` at once, with the reason in `noHooks`.
   */
  begin(id: SessionId, agentId: AgentId, noHooks?: Extract<StatusReason, `no-hooks-${string}`>): void {
    const hooksExpected = !noHooks;
    this.spools.get(id)?.setFast(true);
    this.lastSentAt.delete(id);
    this.apply({
      sessionId: id, agentId, state: hooksExpected ? 'starting' : 'unknown', timestamp: this.now(),
      source: 'pty', confidence: 'high', detail: { event: hooksExpected ? 'start' : 'start-no-hooks' },
      ...(noHooks ? { reason: noHooks } : {})
    });
    this.cancelStartTimer(id);
    if (!hooksExpected) return;
    const t = setTimeout(() => {
      this.startTimers.delete(id);
      if (this.status.get(id)?.state !== 'starting') return;
      this.apply({ sessionId: id, agentId, state: 'unknown', timestamp: this.now(), source: 'pty', confidence: 'high', detail: { event: 'no-events' }, reason: 'no-events' });
    }, this.deps.noEventsMs ?? NO_EVENTS_MS);
    t.unref?.();
    this.startTimers.set(id, t);
  }

  private cancelStartTimer(id: SessionId): void {
    const t = this.startTimers.get(id);
    if (t) clearTimeout(t);
    this.startTimers.delete(id);
  }

  apply(raw: AgentStatusEvent, meta: EventMeta = {}): void {
    const { activity, topic, transcriptPath, subagent, task, running, ...ev } = raw; // the activity, topic, transcript and team news go elsewhere, not into the status
    if (ev.source !== 'pty' && this.deps.acceptsEvents && !this.deps.acceptsEvents(ev.sessionId)) {
      this.deps.log?.('agent event ignored: no agent runs in this tab', { id: ev.sessionId, event: ev.detail?.event });
      return;
    }
    if (task) this.deps.onTask?.(ev.sessionId, task);
    if (running) this.deps.onRunning?.(ev.sessionId, running);
    if (subagent) {
      this.deps.onSubagent?.(ev.sessionId, subagent);
      return;
    }
    if (ev.detail?.event === 'TaskCreated') return;
    // Claude sends a "needs permission" notification for an AskUserQuestion several seconds after the question is on screen;
    // the question is already shown as waiting, and it is not an approval.
    const cur = this.own.get(ev.sessionId);
    const team = this.teams.get(ev.sessionId);
    // Claude also sends a notification for what a member asks (without saying which): the member's own request already shows it.
    // And a lead that sits idle while its team works has not gone back to `ready`.
    if (ev.detail?.event === 'Notification' && ((ev.state === 'needs-approval' && team?.asking) || (ev.state === 'ready' && team?.busy))) return;
    // The agent said blocked / done / idle with a tool call, and Claude's PostToolUse for that very call arrives right after:
    // it only says the call returned, so it must not undo what the agent just said.
    if (
      cur && (cur.source === 'osc-7501' || cur.source === 'mcp-report') && cur.state !== 'working' && ev.detail?.event?.startsWith('PostToolUse') &&
      ev.timestamp - cur.timestamp < REPORT_HOLD_MS
    ) {
      this.deps.log?.('agent event ignored: the call that reported a state returned', { id: ev.sessionId, event: ev.detail?.event });
      return;
    }
    if (ev.detail?.event === 'Notification' && ev.state === 'needs-approval' && cur?.state === 'waiting' && cur.detail?.tool === 'AskUserQuestion') {
      this.deps.log?.('agent event ignored: the notification belongs to a question', { id: ev.sessionId });
      return;
    }
    if (meta.sentAt !== undefined) {
      // events may be read late or out of order: one written before the newest one already seen is stale
      const last = this.lastSentAt.get(ev.sessionId);
      if (last !== undefined && meta.sentAt < last) {
        this.deps.log?.('agent event ignored: older than one already seen', { id: ev.sessionId, event: ev.detail?.event });
        return;
      }
      this.lastSentAt.set(ev.sessionId, meta.sentAt);
    }
    if (ev.source !== 'pty') this.cancelStartTimer(ev.sessionId);
    if (transcriptPath) {
      this.agentTranscripts.set(ev.sessionId, transcriptPath);
      this.followTranscript(ev.sessionId, transcriptPath);
    }
    if (topic !== undefined) this.deps.onTopic?.(ev.sessionId, topic);
    if (ev.state === 'exited') this.stopTranscript(ev.sessionId);
    const next = reduceStatus(cur, ev, this.watching(ev.sessionId));
    if (next === cur) return;
    // the tool's label lasts as long as the tool call; after it (and when the agent stops) the tab goes back to the session's name
    const toolDone = ev.detail?.event === 'PostToolUse' || ev.detail?.event === 'PostToolUseFailure';
    if (ACTIVE.has(next.state) && !toolDone) {
      if (activity) this.deps.onActivity?.(ev.sessionId, activity);
    } else this.deps.onActivity?.(ev.sessionId, null);
    this.own.set(ev.sessionId, next);
    this.deps.log?.('agent status', { id: ev.sessionId, state: next.state, source: next.source, event: ev.detail?.event, ...meta });
    this.publish(ev.sessionId);
  }

  /** Puts the agent's own status and its team together and tells what the tab shows now, when that changed. */
  private publish(id: SessionId): void {
    const own = this.own.get(id);
    if (!own) return;
    const prev = this.status.get(id);
    const next = withTeam(own, this.teams.get(id), prev, this.watching(id), this.now());
    if (prev && next !== own && next.state === prev.state && next.since === prev.since && next.unread === prev.unread && next.model === prev.model && next.message === prev.message) return;
    this.status.set(id, next);
    this.deps.onChanged(next, id);
  }

  /** The members of the team of the agent in a tab, as they are now. */
  setTeam(id: SessionId, members: readonly TeamMember[]): void {
    const next = summarize(members);
    const was = this.teams.get(id);
    this.cancelSettle(id);
    if (was?.busy && !next.busy && !next.asking) {
      const t = setTimeout(() => {
        this.settling.delete(id);
        this.teams.set(id, next);
        this.publish(id);
      }, this.deps.settleMs ?? SETTLE_MS);
      t.unref?.();
      this.settling.set(id, t);
      this.teams.set(id, { busy: true });
    } else this.teams.set(id, next);
    this.publish(id);
  }

  private cancelSettle(id: SessionId): void {
    const t = this.settling.get(id);
    if (t) clearTimeout(t);
    this.settling.delete(id);
  }

  private dropTeam(id: SessionId): void {
    this.cancelSettle(id);
    this.teams.delete(id);
    this.own.delete(id);
  }

  private transcripts = new Map<SessionId, TranscriptModelWatch>();
  private agentTranscripts = new Map<SessionId, string>();

  /**
   * The transcript of a subagent or teammate of the agent in a tab, read from where Claude Code keeps it next to the transcript of the
   * session (never from a path the page gave): `<session transcript without .jsonl>/subagents/agent-<id>.jsonl`.
   */
  subagentTranscriptFile(id: SessionId, agentId: string): string | null {
    const path = this.agentTranscripts.get(id);
    if (!path || !/^[A-Za-z0-9_-]{1,100}$/.test(agentId)) return null;
    return this.deps.transcriptFile?.(id, `${path.replace(/\.jsonl$/, '')}/subagents/agent-${agentId}.jsonl`) ?? null;
  }

  /** The transcript path the agent of a tab last named, as the agent sees it. */
  transcriptPathOf(id: SessionId): string | undefined {
    return this.agentTranscripts.get(id);
  }

  /** `/model` writes to the transcript at once; following it keeps the model of the agent bar current between hook events. */
  private followTranscript(id: SessionId, agentPath: string): void {
    const file = this.deps.transcriptFile?.(id, agentPath);
    if (!file || this.transcripts.get(id)?.file === file) return;
    this.stopTranscript(id);
    const w = new TranscriptModelWatch(file, (model) => this.setModel(id, model));
    this.transcripts.set(id, w);
    w.start();
  }

  private stopTranscript(id: SessionId): void {
    this.transcripts.get(id)?.stop();
    this.transcripts.delete(id);
  }

  /** A model named on its own: the state, its age and its unread mark stay as they are. */
  private setModel(id: SessionId, model: string): void {
    const cur = this.status.get(id);
    const clean = cleanModel(model);
    if (!cur || !clean || cur.model === clean) return;
    const own = this.own.get(id);
    if (own) this.own.set(id, { ...own, model: clean });
    const next = { ...cur, model: clean };
    this.status.set(id, next);
    this.deps.onChanged(next, id);
  }

  /** BEL / OSC 9 / OSC 777 seen in a tab that runs an agent: a hint that something wants attention, nothing more. */
  terminalSignal(id: SessionId, agentId: AgentId): void {
    this.apply({ sessionId: id, agentId, state: 'unknown', timestamp: this.now(), source: 'terminal-signal', confidence: 'low', detail: { event: 'signal' }, reason: 'signal' });
  }

  /**
   * An agent's own word about itself: OSC 7501 in its tab (the tab's nonce proves who wrote it) or the `agent_report_status` tool.
   * It goes through the same reducer as a hook event, so it never overrides a newer one.
   */
  report(id: SessionId, agentId: AgentId, r: AgentReport, source: 'osc-7501' | 'mcp-report'): void {
    const cur = this.own.get(id);
    this.apply({
      sessionId: id, agentId, state: REPORT_TO_STATE[r.state], timestamp: this.now(), source, confidence: 'high',
      detail: { event: `report:${r.state}` }, ...(r.message ? { message: r.message } : {}),
      // a report is not a session event: the id of the agent's session stays (the team rows, the pasted images and the transcript follow it)
      ...(cur?.agentSessionId ? { agentSessionId: cur.agentSessionId } : {})
    });
  }

  /** The process ended; a non-zero `exitCode` (or none, for a failed start) is an abnormal end and counts as news. */
  exited(id: SessionId, agentId: AgentId, exitCode?: number | null): void {
    this.apply({
      sessionId: id, agentId, state: 'exited', timestamp: this.now(), source: 'pty', confidence: 'high',
      detail: { event: 'exit', ...(exitCode ? { exitCode } : {}) }
    });
  }

  userInput(id: SessionId, kind: UserInputKind): void {
    if (kind === 'interrupt' && this.status.get(id)?.member) this.deps.onInterrupt?.(id);
    const cur = this.own.get(id);
    if (!cur) return;
    const next = afterUserInput(cur, this.now(), kind);
    if (next !== cur) {
      this.own.set(id, next);
      this.publish(id);
    }
  }

  markRead(id: SessionId | 'all'): void {
    for (const [k, v] of this.status) {
      if ((id === 'all' || id === k) && v.unread) {
        const next = { ...v, unread: false };
        const own = this.own.get(k);
        if (own) this.own.set(k, { ...own, unread: false });
        this.status.set(k, next);
        this.deps.onChanged(next, k);
      }
    }
  }

  private hookTabs = new Set<SessionId>();
  private noHooksTabs = new Map<SessionId, Extract<StatusReason, `no-hooks-${string}`>>();

  /** This tab's shell was started with the variables that let an agent typed into it report its status. */
  expectHooks(id: SessionId): void {
    this.hookTabs.add(id);
    this.noHooksTabs.delete(id);
  }

  /** This tab's shell cannot report (Windows-native, another shell, unsafe paths): an agent typed into it stays `unknown` with this reason. */
  noHooks(id: SessionId, reason: Extract<StatusReason, `no-hooks-${string}`>): void {
    this.hookTabs.delete(id);
    this.noHooksTabs.set(id, reason);
  }

  hooksExpected(id: SessionId): boolean {
    return this.hookTabs.has(id);
  }

  noHooksReason(id: SessionId): Extract<StatusReason, `no-hooks-${string}`> | undefined {
    return this.hookTabs.has(id) ? undefined : (this.noHooksTabs.get(id) ?? 'no-hooks-shell');
  }

  /** The agent in a shell tab ended: its status goes, the tab keeps listening for the next one. */
  clear(id: SessionId): void {
    this.cancelClear(id);
    this.cancelStartTimer(id);
    this.lastSentAt.delete(id);
    this.agentTranscripts.delete(id);
    // a file the ended agent wrote but we have not read yet must not land on the next agent of this tab
    this.spools.get(id)?.discardPending();
    this.spools.get(id)?.setFast(false);
    this.stopTranscript(id);
    this.dropTeam(id);
    if (this.status.delete(id)) {
      this.deps.log?.('agent status cleared', { id });
      this.deps.onChanged(null, id);
    }
  }

  private clearTimers = new Map<SessionId, ReturnType<typeof setTimeout>>();

  /** Like `clear`, after a short wait that is cancelled if the agent shows up again (the tab's own bookkeeping may flicker). */
  clearSoon(id: SessionId, ms = 1500): void {
    if (!this.status.has(id) || this.clearTimers.has(id)) return;
    const t = setTimeout(() => {
      this.clearTimers.delete(id);
      this.clear(id);
    }, ms);
    t.unref?.();
    this.clearTimers.set(id, t);
  }

  cancelClear(id: SessionId): void {
    const t = this.clearTimers.get(id);
    if (t) clearTimeout(t);
    this.clearTimers.delete(id);
  }

  has(id: SessionId): boolean {
    return this.status.has(id);
  }

  list(): AgentStatus[] {
    return [...this.status.values()];
  }

  forget(id: SessionId): void {
    this.cancelClear(id);
    this.cancelStartTimer(id);
    this.lastSentAt.delete(id);
    this.hookTabs.delete(id);
    this.noHooksTabs.delete(id);
    this.agentTranscripts.delete(id);
    this.stopTranscript(id);
    this.dropTeam(id);
    if (!this.spools.has(id) && !this.status.has(id)) return;
    this.spools.get(id)?.stop();
    this.spools.delete(id);
    try {
      rmSync(this.settingsPath(id), { force: true });
      rmSync(this.agySettingsPath(id), { force: true });
    } catch {
      // removed with the rest of the folder at the next start
    }
    if (this.status.delete(id)) this.deps.onChanged(null, id);
  }

  dropped(): number {
    return [...this.spools.values()].reduce((n, s) => n + s.dropped, 0);
  }
}
