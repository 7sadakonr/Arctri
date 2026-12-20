import type { AgentState, AgentStatus } from '@shared/types/agent-status';
import type { AgentId, SessionInfo } from '@shared/types/session';
import { tabLabel } from '../attention/status-view';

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
  /** The name of the session (its tab): what the person called it, else what the agent is doing, else the tab's title. */
  title: string;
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
    rows.push({ sessionId: id, spaceId: space, n, agent: agentName(info), agentId: aid, title: (tabLabel(info) || '').trim() || agentName(info), since: st?.since ?? info.createdAt, state: st?.state, unread: !!st?.unread, ...(st?.message ? { message: st.message } : {}), rank: urgency(st?.state, !!st?.unread) * 10_000 + index });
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

/** How long an agent has been working, as it is read at a glance: `0:07`, `1:32`, `1:02:05`. */
export function formatElapsed(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const sec = String(total % 60).padStart(2, '0');
  return h > 0 ? `${h}:${String(m).padStart(2, '0')}:${sec}` : `${m}:${sec}`;
}

/**
 * Splits rows (already in the order to show) by Space, for a Space with several agents: the Spaces keep the order of the Spaces list
 * (so a state change moves a row inside its Space, never the Space), and the rows of a Space keep their own order.
 */
export function bySpace(rows: AgentRow[], spaceOrder: string[]): Array<{ spaceId: string | undefined; rows: AgentRow[] }> {
  const at = (id: string | undefined): number => {
    const i = id ? spaceOrder.indexOf(id) : -1;
    return i < 0 ? Number.MAX_SAFE_INTEGER : i;
  };
  const out: Array<{ spaceId: string | undefined; rows: AgentRow[] }> = [];
  for (const r of rows) {
    const g = out.find((x) => x.spaceId === r.spaceId);
    if (g) g.rows.push(r);
    else out.push({ spaceId: r.spaceId, rows: [r] });
  }
  return out.sort((a, b) => at(a.spaceId) - at(b.spaceId));
}
