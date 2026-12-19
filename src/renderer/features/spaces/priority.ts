import type { AgentState, AgentStatus } from '@shared/types/agent-status';
import type { AgentId, SessionInfo } from '@shared/types/session';

/** Lower comes first: what needs the user before what is merely running. */
export function urgency(state: AgentState | undefined, unread: boolean): number {
  switch (state) {
    case 'needs-approval': return 0;
    case 'waiting': return 1;
    case 'finished': return unread ? 2 : 5;
    case 'working':
    case 'starting': return 3;
    case 'ready': return 4;
    case 'exited': return 7;
    default: return 6;
  }
}

export interface AgentRow {
  sessionId: string;
  spaceId: string | undefined;
  /** Position of the tab among its Space's tabs, from 1. */
  n: number;
  agent: string;
  agentId: AgentId;
  /** When the state last changed (ms). */
  since: number;
  state: AgentState | undefined;
  unread: boolean;
  /** The one line the agent said about itself (OSC 7501 / agent_report_status), while it is current. */
  message?: string;
  rank: number;
}

const AGENT_LABEL: Record<AgentId, string> = { 'claude-code': 'claude', codex: 'codex', antigravity: 'antigravity' };
const agentIdOf = (i: SessionInfo): AgentId => i.agentId ?? i.runningAgent?.agentId ?? 'claude-code';
const agentName = (i: SessionInfo): string => AGENT_LABEL[agentIdOf(i)];

/** Every agent running in any Space (an agent tab, or a shell where one was typed), most urgent first; ties keep tab order. */
export function agentRows(input: {
  order: string[];
  infos: Record<string, SessionInfo | undefined>;
  status: Record<string, AgentStatus | undefined>;
  spaceOf: (sessionId: string) => string | undefined;
}): AgentRow[] {
  const counters = new Map<string | undefined, number>();
  const rows: AgentRow[] = [];
  input.order.forEach((id, index) => {
    const info = input.infos[id];
    if (!info) return;
    const space = input.spaceOf(id);
    const n = (counters.get(space) ?? 0) + 1;
    counters.set(space, n);
    if (info.kind !== 'agent' && !info.runningAgent) return;
    if (info.state === 'exited' || info.state === 'failed') return;
    const st = input.status[id];
    const aid = agentIdOf(info);
    rows.push({ sessionId: id, spaceId: space, n, agent: agentName(info), agentId: aid, since: st?.since ?? info.createdAt, state: st?.state, unread: !!st?.unread, ...(st?.message ? { message: st.message } : {}), rank: urgency(st?.state, !!st?.unread) * 10_000 + index });
  });
  return rows.sort((a, b) => a.rank - b.rank);
}

/** The most urgent state among a Space's agents, for the dot in front of its name. */
export function spaceState(rows: AgentRow[], spaceId: string): AgentState | undefined {
  return rows.find((r) => r.spaceId === spaceId)?.state;
}

export type FiveState = 'working' | 'blocked' | 'done' | 'idle' | 'unknown';

/** The five words the left column uses: what the agent is doing, in terms a person scans at a glance. */
export function fiveState(state: AgentState | undefined, unread: boolean): FiveState {
  switch (state) {
    case 'working':
    case 'starting': return 'working';
    case 'waiting':
    case 'needs-approval': return 'blocked';
    case 'finished': return unread ? 'done' : 'idle';
    case 'ready': return 'idle';
    default: return 'unknown';
  }
}

const FIVE_ORDER: FiveState[] = ['blocked', 'done', 'working', 'idle', 'unknown'];

/** A workspace's state is the most urgent one among its agents; undefined when it has none. */
export function spaceFive(rows: AgentRow[], spaceId: string): FiveState | undefined {
  const own = rows.filter((r) => r.spaceId === spaceId).map((r) => fiveState(r.state, r.unread));
  return FIVE_ORDER.find((s) => own.includes(s));
}

export interface FolderGroup {
  /** The repository folder; a worktree belongs to the group of its repository. */
  key: string;
  label: string;
  rows: AgentRow[];
  /** The most urgent state among its agents. */
  five: FiveState;
}

const baseName = (p: string): string => p.split(/[\\/]/).filter(Boolean).pop() ?? p;

/**
 * The agents grouped by the folder they work in: a worktree joins the group of its repository. Rows keep their urgency order inside a
 * group; groups come in the order of their most urgent agent. An agent in no workspace gets a group of its own.
 */
export function agentFolders(rows: AgentRow[], spaces: Array<{ id: string; repoRoot: { path: string } }>): FolderGroup[] {
  const rootOf = new Map(spaces.map((s) => [s.id, s.repoRoot.path]));
  const groups = new Map<string, AgentRow[]>();
  for (const r of rows) {
    const key = (r.spaceId && rootOf.get(r.spaceId)) || '';
    groups.set(key, [...(groups.get(key) ?? []), r]);
  }
  return [...groups.entries()]
    .map(([key, list]) => ({ key, label: key ? baseName(key) : '—', rows: list, five: FIVE_ORDER.find((f) => list.some((r) => fiveState(r.state, r.unread) === f)) ?? 'unknown' }))
    .sort((a, b) => a.rows[0]!.rank - b.rows[0]!.rank);
}

/** How long an agent has been working, as it is read at a glance: `0:07`, `1:32`, `1:02:05`. */
export function formatElapsed(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const sec = String(total % 60).padStart(2, '0');
  return h > 0 ? `${h}:${String(m).padStart(2, '0')}:${sec}` : `${m}:${sec}`;
}
