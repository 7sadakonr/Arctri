import type { EnvPath } from './env';
import type { AgentId } from './session';

export type SpaceId = string;
export type SpaceKind = 'project' | 'worktree';
export type SpaceState = 'creating' | 'ready' | 'merged' | 'discarded' | 'failed';

/** A project folder (`project`) or a git worktree + branch made from one (`worktree`). See GLOSSARY.md. */
export interface Space {
  id: SpaceId;
  kind: SpaceKind;
  /** The repository's top folder in the environment the repo lives in; Spaces of one repo share it. */
  repoRoot: EnvPath;
  name: string;
  /** Empty for a folder that is not a git repository. A project's branch is the one it had when it was added; tabs report the live one. */
  branch: string;
  baseBranch: string;
  /** Worktree folder. */
  path: EnvPath;
  parentId?: SpaceId;
  createdBy: 'user' | 'agent';
  /** The session of the agent that created it, when it was not in a Space itself. */
  creatorSessionId?: string;
  agentId?: AgentId;
  /** Sessions (tabs) that belong to this Space. */
  sessionIds: string[];
  state: SpaceState;
  error?: string;
  /** Worktree Spaces: a small number, free within the repository, that gives the Space its own port (see `spaceEnv`). */
  slot?: number;
  /** The name was typed by the person: the rail keeps it, instead of following the folder the tab is in. */
  customName?: boolean;
  createdAt: number;
}

export interface SpaceDiffSummary {
  base: string;
  ahead: number;
  dirty: boolean;
  files: Array<{ status: string; path: string }>;
}

export type SpaceMergeResult = { ok: true } | { ok: false; reason: 'dirty-space' | 'dirty-base' | 'conflict' | 'git'; message: string };

export interface RepoSpaceSettings {
  setupCommand?: string;
  copyGlobs?: string[];
  maxAgentSpaces?: number;
}

export const DEFAULT_MAX_AGENT_SPACES = 8;
