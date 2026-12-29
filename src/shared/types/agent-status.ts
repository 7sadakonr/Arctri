import type { AgentId, SessionId } from './session';
import type { TeamTaskEvent } from './team';

/** `unknown` is the honest answer whenever no trustworthy structured signal exists. */
export type AgentState = 'unknown' | 'starting' | 'ready' | 'working' | 'waiting' | 'needs-approval' | 'finished' | 'exited';
export type StatusSource = 'claude-hook' | 'codex-notify' | 'antigravity-hook' | 'antigravity-title' | 'terminal-signal' | 'osc-7501' | 'mcp-report' | 'pty';
export type Confidence = 'high' | 'medium' | 'low';
/** Why a state is `unknown` (or unconfirmed): shown in the tooltip, never guessed around. */
export type StatusReason =
  | 'no-hooks-windows' | 'no-hooks-cli' | 'no-hooks-shell' | 'no-hooks-antigravity' | 'no-events' | 'interrupted' | 'turn-unconfirmed' | 'signal';

export interface AgentStatusEvent {
  /** The Arctri tab. */
  sessionId: SessionId;
  agentId: AgentId;
  /** The CLI's own session or thread id, when it reports one. */
  agentSessionId?: string;
  state: AgentState;
  timestamp: number;
  source: StatusSource;
  confidence: Confidence;
  /** Raw event names only: never prompt text or output. */
  detail?: { event: string; notificationType?: string; tool?: string; exitCode?: number };
  reason?: StatusReason;
  /** The model in use, as the agent's own session files say; absent until known. */
  model?: string;
  /**
   * Something a subagent or teammate did (it started or stopped, used a tool, asks the person, went idle): it concerns that member of
   * the agent's roster and never changes the state of the agent itself.
   */
  subagent?: { phase: 'start' | 'stop' | 'idle' | 'tool' | 'needs-approval' | 'waiting'; id: string; type: string; activity?: string; tool?: string };
  /** A change to the task list of the agent's team. */
  task?: TeamTaskEvent;
  /** Ids of the subagents the agent said are still running (its Stop lists them). */
  running?: string[];
  /** The member of the team the state comes from (it is the one asking). */
  member?: { id: string; name: string; askedAt: number };
  /** A free-text line the agent reported about itself (OSC 7501 `msg` / `agent_report_status`); shown as the row's subtitle. */
  message?: string;
  /** What the agent is doing now (a tool's description or file, or the subject of the prompt it thinks about): goes to the name of the tab, never kept in the status. */
  activity?: string;
  /** Conversation title reported by the agent (null clears it, e.g. after /clear); goes to the tab title, never kept in the status. */
  topic?: string | null;
  /** Where the agent keeps the transcript of its session (a path as the agent sees it); used to follow `/model`, never kept in the status. */
  transcriptPath?: string;
}

export interface AgentStatus extends AgentStatusEvent {
  /** When the state last changed. */
  since: number;
  /** When the current turn began: it stays through approvals and questions inside the turn, so a clock on it matches the agent's own. */
  turnSince?: number;
  /** The tab was not on screen when it got here, and nobody has looked at it since. */
  unread: boolean;
  /** The state has been decided with the team of the agent in view: its times are its own, not the last event's. */
  fromTeam?: boolean;
}

/** States that ask the user to come back to the tab. */
export const ATTENTION_STATES: readonly AgentState[] = ['needs-approval', 'waiting', 'finished'];
