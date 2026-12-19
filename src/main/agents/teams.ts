import { readdirSync, readFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { z } from 'zod';

export interface TeamMember {
  /** The id Claude Code gives a subagent (it names its `agent-<id>.meta.json`); teammates have none. */
  id?: string;
  /** A teammate's name, or what a subagent was asked to do. */
  name: string;
  /** What the member is for (`general-purpose`, `researcher`, ...), as Claude Code names it. */
  kind: string;
}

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
  read?: () => Map<string, TeamMember[]>;
  readSubagents?: (transcript: string) => TeamMember[];
  /** Every meta file of a session, finished or not (to tell which started subagents are over, and to name teammates). */
  readMetas?: (transcript: string) => SubagentMeta[];
  intervalMs?: number;
}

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
    this.poll();
  }

  /** A hook told that a subagent of the agent in a tab started or stopped: the list is brought up to date at once. */
  noteSubagent(sessionId: string, s: { phase: 'start' | 'stop'; id: string; type: string }): void {
    if (s.phase === 'start') {
      const m = this.started.get(sessionId) ?? new Map<string, string>();
      m.set(s.id, s.type);
      this.started.set(sessionId, m);
      this.startedAt.set(`${sessionId}:${s.id}`, Date.now());
      this.stopped.get(sessionId)?.delete(s.id);
    } else {
      const st = this.stopped.get(sessionId) ?? new Set<string>();
      st.add(s.id);
      this.stopped.set(sessionId, st);
      this.started.get(sessionId)?.delete(s.id);
    }
    this.poll();
  }

  /** The folder of Claude Code lists some subagents that a hook has already ended (or one never seen): the hooks win. */
  private subagentsOf(tabId: string, transcript: string | undefined, metas: SubagentMeta[]): TeamMember[] {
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
    const fromHooks = [...(this.started.get(tabId) ?? [])]
      .filter(([id]) => !seen.has(id) && !over.has(id))
      .map(([id, type]): TeamMember => ({ id, name: type || 'agent', kind: type }));
    return [...fromFolder, ...fromHooks];
  }

  /** Teammates come from the team folder (gone with the team); the meta file of the same name gives each its id, for its transcript. */
  private teammatesOf(team: TeamMember[], metas: SubagentMeta[]): TeamMember[] {
    return team.map((m) => {
      const meta = metas.filter((x) => x.teammate && x.name === m.name).at(-1); // the last of the sorted ids: a teammate that was replaced under the same name
      return meta ? { ...m, id: meta.id } : m;
    });
  }

  poll(): void {
    const tabs = this.deps.tabs();
    const live = new Set(tabs.map((t) => t.id));
    // a tab that is gone (its agent ended, the tab closed): its rows go too, and what the hooks said about it is forgotten
    for (const [id, key] of [...this.last]) {
      if (live.has(id)) continue;
      this.last.delete(id);
      if (key !== '[]') this.deps.onChanged(id, []);
    }
    for (const id of live) this.seenLive.add(id);
    for (const id of [...this.seenLive]) {
      if (live.has(id)) continue;
      this.seenLive.delete(id);
      this.sessionOf.delete(id);
      this.started.delete(id);
      this.stopped.delete(id);
    }
    if (tabs.length === 0) return;
    const teams = (this.deps.read ?? readTeams)();
    for (const t of tabs) {
      // a new Claude Code session in the tab (`/clear`, resume): what the hooks said about the old one is over
      const was = this.sessionOf.get(t.id);
      if (was !== undefined && was !== t.agentSessionId) {
        this.started.delete(t.id);
        this.stopped.delete(t.id);
      }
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
      const members = [...this.teammatesOf(team ?? [], metas), ...this.subagentsOf(t.id, t.transcript, metas)];
      const key = JSON.stringify(members);
      if ((this.last.get(t.id) ?? '[]') === key) continue;
      this.last.set(t.id, key);
      this.deps.onChanged(t.id, members);
    }
  }
}
