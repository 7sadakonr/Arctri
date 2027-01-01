import { readdirSync, readFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { z } from 'zod';
import type { MemberState, TeamMember, TeamTask, TeamTaskEvent } from '@shared/types/team';
import type { AgentStatusEvent } from '@shared/types/agent-status';

export type { TeamMember, TeamTask };

const config = z.object({
  leadSessionId: z.string().optional(),
  members: z.array(z.object({ name: z.string(), agentType: z.string().optional() }).passthrough()).default([])
}).passthrough();

/**
 * The members of the teams Claude Code keeps in `~/.claude/teams/<team>/config.json`, by the session id of the lead. The folder is
 * Claude Code's own and not a documented interface (its docs say not to edit it), so it is only ever read, and anything unexpected
 * means "no team". The lead itself is left out.
 */
export function readTeams(root = join(homedir(), '.claude', 'teams')): Map<string, TeamMember[]> {
  const out = new Map<string, TeamMember[]>();
  let dirs: string[] = [];
  try {
    dirs = readdirSync(root);
  } catch {
    return out;
  }
  for (const d of dirs) {
    try {
      const c = config.safeParse(JSON.parse(readFileSync(join(root, d, 'config.json'), 'utf8')));
      if (!c.success || !c.data.leadSessionId) continue;
      const members = c.data.members
        .filter((m) => m.agentType !== 'team-lead' && m.name !== 'team-lead')
        .map((m) => ({ name: m.name.slice(0, 60), kind: (m.agentType ?? '').slice(0, 60) }));
      if (members.length) out.set(c.data.leadSessionId, members);
    } catch {
      /* a team being written, or not a team folder */
    }
  }
  return out;
}

const subagentMeta = z.object({
  agentType: z.string().optional(), description: z.string().optional(), finished: z.boolean().optional(),
  name: z.string().optional(), taskKind: z.string().optional(), teamName: z.string().optional()
}).passthrough();

export interface SubagentMeta {
  id: string;
  agentType: string;
  description: string;
  finished: boolean;
  /** An in-process teammate of an agent team: it is never marked finished, its life is the team's. */
  teammate: boolean;
  name?: string;
}

/**
 * What Claude Code records about the subagents of a session: one `agent-<id>.meta.json` per subagent in
 * `<session transcript without .jsonl>/subagents/`. `finished: true` marks a subagent that is done; a teammate of an agent team
 * (`taskKind: in_process_teammate`) never gets it.
 */
export function readSubagentMetas(transcriptFile: string): SubagentMeta[] {
  const dir = join(transcriptFile.replace(/\.jsonl$/, ''), 'subagents');
  let files: string[] = [];
  try {
    files = readdirSync(dir).filter((f) => f.endsWith('.meta.json')).sort();
  } catch {
    return [];
  }
  const out: SubagentMeta[] = [];
  for (const f of files) {
    try {
      const id = /^agent-(.+)\.meta\.json$/.exec(f)?.[1];
      const m = subagentMeta.safeParse(JSON.parse(readFileSync(join(dir, f), 'utf8')));
      if (!id || !m.success) continue;
      out.push({
        id, agentType: (m.data.agentType ?? '').slice(0, 60), description: (m.data.description ?? '').slice(0, 80), finished: m.data.finished === true,
        teammate: m.data.taskKind === 'in_process_teammate', ...(m.data.name ? { name: m.data.name.slice(0, 60) } : {})
      });
    } catch {
      /* being written */
    }
  }
  return out;
}

/** The subagents a session is running (the "<- 2 agents" of its own panel): not finished, and not teammates (the team folder lists those). */
export function readSubagents(transcriptFile: string): TeamMember[] {
  return readSubagentMetas(transcriptFile)
    .filter((m) => !m.finished && !m.teammate)
    .map((m) => ({ id: m.id, name: (m.description || m.agentType || 'agent').slice(0, 80), kind: m.agentType }));
}

export interface TeamWatcherDeps {
  /** The agent tabs that have reported the id of their Claude Code session. */
  tabs: () => Array<{ id: string; agentSessionId: string; /** The session's transcript file, where its subagents are recorded. */ transcript?: string }>;
  onChanged: (sessionId: string, members: TeamMember[]) => void;
  onTasks?: (sessionId: string, tasks: TeamTask[]) => void;
  now?: () => number;
  read?: () => Map<string, TeamMember[]>;
  readSubagents?: (transcript: string) => TeamMember[];
  /** Every meta file of a session, finished or not (to tell which started subagents are over, and to name teammates). */
  readMetas?: (transcript: string) => SubagentMeta[];
  intervalMs?: number;
}

type SubagentEvent = NonNullable<AgentStatusEvent['subagent']>;

/** What the hooks said about one member. */
interface Heard {
  type: string;
  state: MemberState;
  activity?: string;
  tool?: string;
  askedAt?: number;
}

/** The id Claude Code gives a teammate is `a<name>-<hex>`, and its hooks name the teammate as its agent type. */
const isTeammateId = (id: string, name: string): boolean => id.startsWith(`a${name}-`);

const PHASE_STATE: Record<SubagentEvent['phase'], MemberState> = {
  start: 'working', tool: 'working', stop: 'idle', idle: 'idle', 'needs-approval': 'needs-approval', waiting: 'waiting'
};

/** Looks now and then for the teammates of the Claude Code sessions running in tabs, and says when a tab's team changes. */
export class TeamWatcher {
  private timer: ReturnType<typeof setInterval> | undefined;
  private last = new Map<string, string>();
  /** What the SubagentStart / SubagentStop hooks said, by tab: the subagents running now are those started and not yet stopped. */
  private started = new Map<string, Map<string, string>>();
  private stopped = new Map<string, Set<string>>();
  /** The Claude Code session each tab's hook state belongs to: a new one (`/clear`, resume) starts the hook state over. */
  private sessionOf = new Map<string, string>();
  /** Tabs seen as agent tabs at least once: hook state of a tab that has not shown up yet (its first event is still on the way) is kept. */
  private seenLive = new Set<string>();
  /** The team members last read for a lead, and how many polls in a row its folder has been missing: one missed poll is kept (a config being rewritten). */
  private teamSeen = new Map<string, { members: TeamMember[]; missed: number }>();
  /** Hook-started subagents with no meta file: when each was started, to let go of one that never got its Stop. */
  private startedAt = new Map<string, number>();
  /** By tab: what each member is doing, as its hooks said. */
  private heard = new Map<string, Map<string, Heard>>();
  /** By tab: the task list of its team, and what was last told of it. */
  private tasks = new Map<string, Map<string, TeamTask>>();
  private lastTasks = new Map<string, string>();
  /** The members of each tab as last read from disk, without what the hooks said: a tool call is told without reading again. */
  private roster = new Map<string, TeamMember[]>();

  constructor(private readonly deps: TeamWatcherDeps) {}

  start(): void {
    if (this.timer) return;
    this.timer = setInterval(() => this.poll(), this.deps.intervalMs ?? 3000);
    this.timer.unref?.();
  }

  stop(): void {
    if (this.timer) clearInterval(this.timer);
    this.timer = undefined;
  }

  /** The window was reloaded and has no rows: the next poll tells every tab's members again. */
  resend(): void {
    this.last.clear();
    this.lastTasks.clear();
    this.poll();
    for (const id of this.tasks.keys()) this.emitTasks(id);
  }

  /** A hook told what a subagent or teammate of the agent in a tab did: the list is brought up to date at once. */
  noteSubagent(sessionId: string, s: SubagentEvent): void {
    const running = s.phase !== 'stop' && s.phase !== 'idle';
    const m = this.started.get(sessionId) ?? new Map<string, string>();
    const isNew = running && !m.has(s.id);
    if (running) {
      m.set(s.id, s.type);
      this.started.set(sessionId, m);
      if (isNew) this.startedAt.set(`${sessionId}:${s.id}`, this.now());
      this.stopped.get(sessionId)?.delete(s.id);
    } else if (s.phase === 'stop') {
      const st = this.stopped.get(sessionId) ?? new Set<string>();
      st.add(s.id);
      this.stopped.set(sessionId, st);
      this.started.get(sessionId)?.delete(s.id);
    }
    const all = this.heard.get(sessionId) ?? new Map<string, Heard>();
    const was = all.get(s.id);
    const state = PHASE_STATE[s.phase];
    const asks = state === 'needs-approval' || state === 'waiting';
    const activity = state === 'idle' ? undefined : (s.activity ?? was?.activity);
    all.set(s.id, {
      type: s.type || was?.type || '', state,
      ...(activity ? { activity } : {}),
      ...(asks ? { tool: s.tool, askedAt: was?.state === state ? was.askedAt : this.now() } : {})
    });
    this.heard.set(sessionId, all);
    // who is on the list changes with a start or a stop; anything else only changes what is said about one of them
    if (s.phase !== 'stop' && !isNew && this.roster.get(sessionId)?.some((x) => x.id === s.id)) this.emit(sessionId);
    else this.poll();
  }

  /** The task list of the team of a tab changed. */
  noteTask(sessionId: string, t: TeamTaskEvent): void {
    const all = this.tasks.get(sessionId) ?? new Map<string, TeamTask>();
    const was = all.get(t.id);
    if (t.status === 'deleted') all.delete(t.id);
    else {
      const status = t.status ?? was?.status ?? 'pending';
      const owner = t.owner ?? was?.owner;
      all.set(t.id, { id: t.id, subject: t.subject ?? was?.subject ?? '', status, ...(owner ? { owner } : {}) });
    }
    this.tasks.set(sessionId, all);
    this.emitTasks(sessionId);
    this.emit(sessionId);
  }

  /** The agent ended a turn and said which subagents still run: any other one it had started is over, whether its Stop came or not. */
  noteRunning(sessionId: string, ids: string[]): void {
    const still = new Set(ids);
    for (const [id, type] of [...(this.started.get(sessionId) ?? [])]) {
      // teammates are not in that list as such: theirs is the team's own life
      if (!still.has(id) && !isTeammateId(id, type)) this.noteSubagent(sessionId, { phase: 'stop', id, type });
    }
  }

  /** The person interrupted: what members asked for is off the screen. */
  interrupt(sessionId: string): void {
    for (const h of this.heard.get(sessionId)?.values() ?? []) {
      if (h.state !== 'needs-approval' && h.state !== 'waiting') continue;
      h.state = 'idle';
      delete h.askedAt;
      delete h.tool;
      delete h.activity;
    }
    this.emit(sessionId);
  }

  private now(): number {
    return (this.deps.now ?? Date.now)();
  }

  private emitTasks(sessionId: string): void {
    const list = [...(this.tasks.get(sessionId)?.values() ?? [])].sort((a, b) => a.id.localeCompare(b.id, undefined, { numeric: true }));
    const key = JSON.stringify(list);
    if ((this.lastTasks.get(sessionId) ?? '[]') === key) return;
    this.lastTasks.set(sessionId, key);
    this.deps.onTasks?.(sessionId, list);
  }

  /** The members of a tab with what the hooks said about them, told when it differs from what was told last. */
  private emit(sessionId: string): void {
    const heard = this.heard.get(sessionId);
    const tasks = [...(this.tasks.get(sessionId)?.values() ?? [])];
    const members = (this.roster.get(sessionId) ?? []).map((m): TeamMember => {
      const h = m.id ? heard?.get(m.id) : undefined;
      const task = tasks.find((t) => t.owner === m.name && t.status === 'in_progress')?.subject;
      const { type: _type, ...said } = h ?? { type: '' };
      return { ...m, ...said, ...(task ? { task } : {}) };
    });
    const key = JSON.stringify(members);
    if ((this.last.get(sessionId) ?? '[]') === key) return;
    this.last.set(sessionId, key);
    this.deps.onChanged(sessionId, members);
  }

  /** The folder of Claude Code lists some subagents that a hook has already ended (or one never seen): the hooks win. */
  private subagentsOf(tabId: string, transcript: string | undefined, metas: SubagentMeta[], teammates: TeamMember[]): TeamMember[] {
    const stopped = this.stopped.get(tabId);
    const over = new Set(metas.filter((m) => m.finished).map((m) => m.id)); // finished, even if its Stop was never seen
    const known = new Set(metas.map((m) => m.id));
    if (stopped) for (const id of [...stopped]) if (over.has(id) || stopped.size > 200) stopped.delete(id); // the folder confirms it now
    // started by a hook, never stopped, and the folder knows nothing of it a minute on: it was cut short, no Stop came
    if (transcript && metas.length > 0) {
      for (const id of [...(this.started.get(tabId)?.keys() ?? [])]) {
        if (!known.has(id) && Date.now() - (this.startedAt.get(`${tabId}:${id}`) ?? Date.now()) > 60_000) this.started.get(tabId)?.delete(id);
      }
    }
    const fromFolder = (transcript ? (this.deps.readSubagents ?? readSubagents)(transcript) : []).filter((m) => !(m.id && stopped?.has(m.id)));
    const seen = new Set(fromFolder.map((m) => m.id));
    const team = new Set(metas.filter((m) => m.teammate).map((m) => m.id));
    const fromHooks = [...(this.started.get(tabId) ?? [])]
      .filter(([id, type]) => !seen.has(id) && !over.has(id) && !team.has(id) && !teammates.some((t) => t.name === type && isTeammateId(id, t.name)))
      .map(([id, type]): TeamMember => ({ id, name: type || 'agent', kind: type }));
    return [...fromFolder, ...fromHooks];
  }

  /** Teammates come from the team folder (gone with the team); the meta file of the same name gives each its id, for its transcript. */
  private teammatesOf(tabId: string, team: TeamMember[], metas: SubagentMeta[]): TeamMember[] {
    return team.map((m) => {
      const meta = metas.filter((x) => x.teammate && x.name === m.name).at(-1); // the last of the sorted ids: a teammate that was replaced under the same name
      // before its file is written, the id is the one its own hooks gave
      const id = meta?.id ?? [...(this.heard.get(tabId)?.keys() ?? [])].filter((x) => isTeammateId(x, m.name)).at(-1);
      return id ? { ...m, id } : m;
    });
  }

  poll(): void {
    const tabs = this.deps.tabs();
    const live = new Set(tabs.map((t) => t.id));
    // a tab that is gone (its agent ended, the tab closed): its rows go too, and what the hooks said about it is forgotten
    for (const [id, key] of [...this.last]) {
      if (live.has(id)) continue;
      this.last.delete(id);
      this.roster.delete(id);
      if (key !== '[]') this.deps.onChanged(id, []);
    }
    for (const id of live) this.seenLive.add(id);
    for (const id of [...this.seenLive]) {
      if (live.has(id)) continue;
      this.seenLive.delete(id);
      this.sessionOf.delete(id);
      this.forget(id);
    }
    if (tabs.length === 0) return;
    const teams = (this.deps.read ?? readTeams)();
    for (const t of tabs) {
      // a new Claude Code session in the tab (`/clear`, resume): what the hooks said about the old one is over
      const was = this.sessionOf.get(t.id);
      if (was !== undefined && was !== t.agentSessionId) this.forget(t.id);
      this.sessionOf.set(t.id, t.agentSessionId);
      const metas = t.transcript ? (this.deps.readMetas ?? readSubagentMetas)(t.transcript) : [];
      // a team whose config is not there for one poll (rewritten in place) keeps its members for that poll
      let team = teams.get(t.agentSessionId);
      const seen = this.teamSeen.get(t.agentSessionId);
      if (team) this.teamSeen.set(t.agentSessionId, { members: team, missed: 0 });
      else if (seen && seen.missed < 1) {
        seen.missed += 1;
        team = seen.members;
      } else this.teamSeen.delete(t.agentSessionId);
      const teammates = this.teammatesOf(t.id, team ?? [], metas);
      this.roster.set(t.id, [...teammates, ...this.subagentsOf(t.id, t.transcript, metas, teammates)]);
      this.emit(t.id);
    }
  }

  /** Lets go of everything the hooks said about a tab. */
  private forget(id: string): void {
    this.started.delete(id);
    this.stopped.delete(id);
    this.heard.delete(id);
    this.tasks.delete(id);
    this.emitTasks(id);
    this.lastTasks.delete(id);
  }
}
