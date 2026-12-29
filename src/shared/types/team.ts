/** What a teammate or subagent of an agent is doing, as its hooks said; absent when nothing was heard from it. */
export type MemberState = 'working' | 'idle' | 'needs-approval' | 'waiting';

export interface TeamMember {
  /** The id Claude Code gives it (it names its `agent-<id>.meta.json`); a teammate not heard from yet has none. */
  id?: string;
  /** A teammate's name, or what a subagent was asked to do. */
  name: string;
  /** What the member is for (`general-purpose`, `researcher`, ...), as Claude Code names it. */
  kind: string;
  state?: MemberState;
  /** The tool call it is making or last made, as a short label. */
  activity?: string;
  /** The tool it asks to use, while it waits for the person. */
  tool?: string;
  /** When it began to wait for the person (ms). */
  askedAt?: number;
  /** The subject of the team task it works on. */
  task?: string;
}

export interface TeamTask {
  id: string;
  subject: string;
  owner?: string;
  status: 'pending' | 'in_progress' | 'completed';
}

/** One change to the task list of a team, as a hook told it. */
export interface TeamTaskEvent {
  op: 'created' | 'update';
  id: string;
  subject?: string;
  owner?: string;
  status?: TeamTask['status'] | 'deleted';
}
