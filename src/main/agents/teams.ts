import { readdirSync, readFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { z } from 'zod';

export interface TeamMember {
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

const subagentMeta = z.object({ agentType: z.string().optional(), description: z.string().optional(), finished: z.boolean().optional() }).passthrough();

/**
 * The subagents a Claude Code session is running (the "← 2 agents" of its own panel): it keeps one `agent-*.meta.json` per subagent
 * in `<session transcript without .jsonl>/subagents/`, with `finished: true` once it is done. Only running ones are listed.
 */
export function readSubagents(transcriptFile: string): TeamMember[] {
  const dir = join(transcriptFile.replace(/\.jsonl$/, ''), 'subagents');
  let files: string[] = [];
  try {
    files = readdirSync(dir).filter((f) => f.endsWith('.meta.json')).sort();
  } catch {
    return [];
  }
  const out: TeamMember[] = [];
  for (const f of files) {
    try {
      const m = subagentMeta.safeParse(JSON.parse(readFileSync(join(dir, f), 'utf8')));
      if (!m.success || m.data.finished === true) continue;
      const kind = (m.data.agentType ?? '').slice(0, 60);
      out.push({ name: (m.data.description || kind || 'agent').slice(0, 80), kind });
    } catch {
      /* being written */
    }
  }
  return out;
}

export interface TeamWatcherDeps {
  /** The agent tabs that have reported the id of their Claude Code session. */
  tabs: () => Array<{ id: string; agentSessionId: string; /** The session's transcript file, where its subagents are recorded. */ transcript?: string }>;
  onChanged: (sessionId: string, members: TeamMember[]) => void;
  read?: () => Map<string, TeamMember[]>;
  readSubagents?: (transcript: string) => TeamMember[];
  intervalMs?: number;
}

/** Looks now and then for the teammates of the Claude Code sessions running in tabs, and says when a tab's team changes. */
export class TeamWatcher {
  private timer: ReturnType<typeof setInterval> | undefined;
  private last = new Map<string, string>();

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

  poll(): void {
    const tabs = this.deps.tabs();
    const live = new Set(tabs.map((t) => t.id));
    for (const id of [...this.last.keys()]) if (!live.has(id)) this.last.delete(id);
    if (tabs.length === 0) return;
    const teams = (this.deps.read ?? readTeams)();
    for (const t of tabs) {
      const members = [...(teams.get(t.agentSessionId) ?? []), ...(t.transcript ? (this.deps.readSubagents ?? readSubagents)(t.transcript) : [])];
      const key = JSON.stringify(members);
      if ((this.last.get(t.id) ?? '[]') === key) continue;
      this.last.set(t.id, key);
      this.deps.onChanged(t.id, members);
    }
  }
}
