/** The stili task board as Arctri shows it: a read-only, trimmed copy of what its local server reports. */
export type StiliCardStatus = 'backlog' | 'queued' | 'running' | 'done' | 'pr' | 'escalated' | 'stopped' | 'closed';

export interface StiliAgent {
  id: string;
  title: string;
  state: 'working' | 'waiting' | 'paused' | 'done';
  activity?: string;
  parent?: string;
}

export interface StiliStep {
  id: string;
  title: string;
  status: 'todo' | 'doing' | 'done' | 'failed';
  /** The step's git worktree, only when the folder exists. */
  worktree?: string;
}

export interface StiliCard {
  id: string;
  projectId: string;
  /** e.g. ARC-1 */
  key: string;
  title: string;
  status: StiliCardStatus;
  reason?: string;
  prUrl?: string;
  sessionId?: string;
  /** The card's git worktree, only when the folder exists. */
  worktree?: string;
  branch?: string;
  steps: StiliStep[];
  agents: StiliAgent[];
  /** Questions waiting for the person. */
  asks: number;
  /** A card stili made from a prompt typed in a terminal (`adopted`): that terminal's tab already stands for it. */
  terminal?: true;
  /** When the card began to run (ms); stili sends it from 1.0. */
  startedAt?: number;
  /** One line on what the run is doing now. */
  now?: string;
}

export interface StiliProject {
  id: string;
  name: string;
  path: string;
  /** Worker terminals stili has open in this project. */
  workers: number;
}

export interface StiliSnapshot {
  /** absent: no stili folder, or not supported here; off: the folder is there but the server does not answer; on: it answers. */
  state: 'absent' | 'off' | 'on';
  projects: StiliProject[];
  cards: StiliCard[];
}
