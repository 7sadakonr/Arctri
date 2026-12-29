import type { EnvPath, EnvironmentRef, ShellKind } from './env';

export type SessionId = string;
export type Presentation = 'blocks' | 'classic';
export type ShellPhase = 'unknown' | 'prompt' | 'editing' | 'executing';
export type IntegrationStatus = 'pending' | 'active' | 'unavailable' | 'degraded';
export type AgentId = 'claude-code' | 'codex' | 'antigravity';

/** Start of the error `create` throws for a folder that is gone; the page recognises it by this text. */
export const FOLDER_MISSING = 'The folder no longer exists';

export interface SessionSpec {
  profileId: string;
  kind: 'shell' | 'agent';
  cwd?: EnvPath;
  agent?: { adapterId: AgentId; options: AgentLaunchOptions };
  presentation?: Presentation;
  title?: string;
  /** The Space the tab belongs to: the page puts the tab on that Space's grid from the first moment. */
  spaceId?: string;
  /** Where the tab is put in the grid: in a group of its own beside the tab of `beside` (the session that spawned it). */
  placement?: { beside: string; edge: 'right' | 'bottom' };
  cols: number;
  rows: number;
}

export interface AgentLaunchOptions {
  resume?: 'last' | 'picker';
  model?: string;
  permissionMode?: string;
  extraArgs?: string[];
}

/** Size a PTY is spawned at. The renderer's terminal starts at the same size, so nothing the shell draws before the first fit is laid out at another width. */
export const INITIAL_PTY_SIZE = { cols: 120, rows: 30 } as const;

export interface SessionInfo {
  id: SessionId;
  title: string;
  titleSource: 'user' | 'auto';
  profileId: string;
  env: EnvironmentRef;
  shell: ShellKind;
  kind: 'shell' | 'agent';
  agentId?: AgentId;
  spaceId?: string;
  placement?: { beside: string; edge: 'right' | 'bottom' };
  presentation: Presentation;
  integration: IntegrationStatus;
  phase: ShellPhase;
  cwd?: EnvPath;
  gitBranch?: string;
  pid: number;
  state: 'starting' | 'running' | 'exited' | 'failed';
  exit?: { code: number | null; reason?: string };
  /** Per-session secret that authenticates shell-integration sequences. */
  nonce: string;
  launchNote?: string;
  /** An agent CLI the user started inside this shell tab; set while that command runs. `viaAlias`: through a shell alias. */
  runningAgent?: { agentId: AgentId; startedAt: number; command: string; viaAlias?: { name?: string }; stili?: true };
  /** What the agent says it is working on (its own window title), cleaned. Only a label, never a status. */
  agentTopic?: string;
  /** What the agent is doing right now (a tool's description, a file); not saved. The tab shows it while the agent works. */
  agentActivity?: string;
  /** Agent sessions: what the CLI was started with, e.g. "--model opus". */
  launchSummary?: string;
  /** Agent sessions: the user supplied flags that turn permission checks off. */
  unsafeLaunch?: boolean;
  /** Agent sessions: capabilities known at launch (for the toolbar). */
  agentCaps?: import('./agent').AgentCapabilities;
  createdAt: number;
}
