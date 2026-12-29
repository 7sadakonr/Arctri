import { randomUUID } from 'node:crypto';
import { cpSync, existsSync, mkdirSync, realpathSync } from 'node:fs';
import { basename, dirname, join } from 'node:path';
import { isStiliWorktree } from '@shared/stili';
import type { AgentState } from '@shared/types/agent-status';
import type { EnvPath, EnvironmentRef } from '@shared/types/env';
import type { AgentId, SessionInfo, SessionSpec } from '@shared/types/session';
import { DEFAULT_MAX_AGENT_SPACES, type RepoSpaceSettings, type Space, type SpaceDiffSummary, type SpaceMergeResult } from '@shared/types/space';
import { errorText, runGit, validBranchName } from '../git/actions';
import { resolveRepo } from '../git/repo-identity';
import { branchFor, uniqueName } from './naming';
import * as wt from './worktree';

export const envRefOf = (p: EnvPath): EnvironmentRef => (p.env === 'wsl' ? { kind: 'wsl', distro: p.distro } : { kind: p.env });
const envPathOf = (env: EnvironmentRef, path: string): EnvPath =>
  env.kind === 'wsl' ? { env: 'wsl', distro: env.distro, path: path as never } : env.kind === 'windows' ? { env: 'windows', path: path as never } : { env: 'local', path: path as never };
/** The folder as the disk names it (a symlinked /var and /private/var are one place); WSL paths are left alone. */
const real = (p: EnvPath): string => {
  if (p.env === 'wsl') return p.path;
  // the nearest folder that exists is resolved (natively, so a Windows 8.3 name like RUNNER~1 becomes the long name git reports); what is below it (a path not made yet) is kept as written
  let rest = '';
  let cur: string = p.path;
  for (let i = 0; i < 64; i++) {
    try {
      return rest ? join(realpathSync.native(cur), rest) : realpathSync.native(cur);
    } catch {
      const up = dirname(cur);
      if (up === cur) break;
      rest = rest ? join(basename(cur), rest) : basename(cur);
      cur = up;
    }
  }
  return p.path;
};
export const repoKey = (p: EnvPath): string => `${p.env}:${p.env === 'wsl' ? p.distro : ''}:${p.path}`;

/** States in which the agent has stopped and can take a message. */
/** How long an agent must stay finished before its worktree is merged by itself. */
const AUTO_MERGE_WAIT_MS = 8000;

const IDLE: ReadonlySet<AgentState> = new Set(['ready', 'waiting', 'finished']);

export interface SpaceDeps {
  store: { save(s: Space): void; delete(id: string): void; load(): Space[] };
  settings: (repo: EnvPath) => RepoSpaceSettings;
  sessions: {
    create(spec: SessionSpec): Promise<SessionInfo>;
    get(id: string): SessionInfo | undefined;
    write(id: string, data: string): void;
    close(id: string): Promise<void>;
  };
  statusOf: (sessionId: string) => AgentState | undefined;
  profileFor: (env: EnvironmentRef, kind: 'agent' | 'shell') => string | undefined;
  lastAgent: () => AgentId;
  /** The page and the PTY hub learn about a session the main process opened on its own. */
  onSession?: (info: SessionInfo) => void;
  emit: (spaces: Space[]) => void;
  notify?: (message: string) => void;
  /** Tells the person something about a session's Space (shown as a notification on its tab). */
  alert?: (sessionId: string, title: string, body: string) => void;
  /** Whether a worktree an agent opened is merged and removed by itself when that agent finishes (a setting). Absent: no. */
  autoMerge?: () => boolean;
  /** How long an agent must stay finished before that (default 8 s). */
  autoMergeWaitMs?: number;
  /** What an agent's tab shows (the last `lines` lines of its screen); the page reads it, with the output kept by the main process as the fallback. */
  screenOf?: (sessionId: string, lines: number) => Promise<string | undefined>;
  /** Runs the GitHub CLI where the Space lives; absent when it cannot. */
  runGh?: (env: EnvironmentRef, cwd: string, args: string[]) => Promise<{ ok: true; out: string } | { ok: false; error: string }>;
}

export interface CreateArgs {
  /** A folder inside the repository (a tab's cwd). Ignored when `fromSpaceId` is given. */
  cwd?: EnvPath;
  /** The Space the new one branches from (the one selected in the rail). */
  fromSpaceId?: string;
  /** What opens in it: a plain shell (the rail's "new") or an agent that starts on `prompt` (an agent's `space_create`). */
  open?: 'shell' | 'agent';
  name?: string;
  prompt?: string;
  agentId?: AgentId;
  baseBranch?: string;
  /** The branch name the person chose: an existing branch is checked out as it is, a new one is made from the base. */
  branch?: string;
  /** Set when an agent asks: the session that is calling. */
  caller?: { sessionId: string };
}

export type WaitUntil = 'stopped' | 'blocked' | 'done';
export interface WaitResult {
  state: string;
  timedOut: boolean;
}
const WAIT_STATES: Record<WaitUntil, ReadonlySet<string>> = {
  stopped: new Set(['ready', 'waiting', 'needs-approval', 'finished']),
  blocked: new Set(['waiting', 'needs-approval']),
  done: new Set(['finished'])
};

export type Result<T> = { ok: true; value: T } | { ok: false; error: string };
const err = (error: string): { ok: false; error: string } => ({ ok: false, error });

/** stili commits, merges and removes its own worktrees; Arctri only opens them. */
const STILI_OWNED = 'This worktree belongs to stili. Merge or close its card on the stili board.';

export class SpaceService {
  private spaces = new Map<string, Space>();
  private queue = new Map<string, string[]>();
  private timers = new Map<string, ReturnType<typeof setTimeout>>();
  /** Agent tabs an agent opened with `space_create isolate:false`; they count towards the same ceiling as agent-made Spaces. */
  private agentTabs = new Set<string>();
  /** Agent tab → the session that spawned it. Only the spawner may send to it or close it; a spawned agent may not spawn. */
  private spawnedBy = new Map<string, string>();
  /** Agent tabs whose task was queued or just typed and that have not started working yet: they must not look finished. */
  private awaitingStart = new Set<string>();
  private waiters = new Set<{ sid: string; until: WaitUntil; resolve: (r: WaitResult) => void; timer: ReturnType<typeof setTimeout> }>();

  /** Spaces waiting out the pause before an automatic merge, and those whose automatic merge failed (not retried until the agent works again). */
  private autoMergeTimers = new Map<string, ReturnType<typeof setTimeout>>();
  private autoMergeTried = new Set<string>();

  constructor(private readonly deps: SpaceDeps) {
    for (const s of deps.store.load()) if (s.state !== 'discarded' && s.state !== 'merged') this.spaces.set(s.id, { ...s, sessionIds: [] });
  }

  list(repo?: EnvPath): Space[] {
    const all = [...this.spaces.values()];
    return repo ? all.filter((s) => repoKey(s.repoRoot) === repoKey(repo)) : all;
  }
  get(id: string): Space | undefined {
    return this.spaces.get(id);
  }
  spaceOfSession(sessionId: string): Space | undefined {
    return [...this.spaces.values()].find((s) => s.sessionIds.includes(sessionId));
  }

  private put(s: Space): void {
    this.spaces.set(s.id, s);
    this.deps.store.save(s);
    this.deps.emit(this.list());
  }

  /** Who may send to, merge and delete a Space: the agent that made it. The user always may. */
  canManage(target: Space, caller?: { sessionId: string }): boolean {
    if (!caller) return true;
    if (target.createdBy !== 'agent') return false;
    const own = this.spaceOfSession(caller.sessionId);
    return own ? target.parentId === own.id : target.creatorSessionId === caller.sessionId;
  }

  /** The smallest free number (from 1) among the Spaces of a repository. */
  private freeSlot(repo: EnvPath): number {
    const used = new Set(this.list(repo).map((x) => x.slot).filter((n): n is number => !!n));
    let n = 1;
    while (used.has(n)) n++;
    return n;
  }

  /** What an agent has open in a repository: Spaces it made and tabs it started. They share one ceiling. */
  private agentLoad(repo: EnvPath): number {
    const spaces = this.list(repo).filter((x) => x.createdBy === 'agent').length;
    const tabs = [...this.agentTabs].filter((sid) => {
      const owner = this.spaceOfSession(sid);
      return !!owner && repoKey(owner.repoRoot) === repoKey(repo) && !!this.deps.sessions.get(sid);
    }).length;
    return spaces + tabs;
  }

  /** The variables every tab of a Space gets: its name, and for a worktree a port of its own so two dev servers do not collide. */
  envFor(spaceId: string): Record<string, string> {
    const s = this.spaces.get(spaceId);
    if (!s) return {};
    const env: Record<string, string> = { ARCTRI_SPACE: s.name };
    if (s.kind === 'worktree' && s.slot) {
      env['ARCTRI_SPACE_SLOT'] = String(s.slot);
      env['PORT'] = String(3000 + s.slot * 10);
    }
    return env;
  }

  /** The Space a folder belongs to: the one whose folder contains it (the deepest: Arctri's worktrees sit beside their project, stili's inside it). */
  spaceForCwd(cwd: EnvPath): Space | undefined {
    const sep = (p: string) => (p.includes('\\') && !p.includes('/') ? '\\' : '/');
    let best: Space | undefined;
    let bestLen = -1;
    const at = real(cwd);
    for (const s of this.spaces.values()) {
      if (s.path.env !== cwd.env || (s.path.env === 'wsl' && cwd.env === 'wsl' && s.path.distro !== cwd.distro)) continue;
      const root = real(s.path).replace(/[\\/]+$/, '');
      if ((at === root || at.startsWith(root + sep(root))) && root.length > bestLen) {
        best = s;
        bestLen = root.length;
      }
    }
    return best;
  }

  /** The project for a folder: it is added the first time a tab shows up in it. Returns the Space the folder is already in when there is one. */
  async ensureProject(cwd: EnvPath): Promise<Result<Space>> {
    const known = this.spaceForCwd(cwd);
    if (known) return { ok: true, value: known };
    const env = envRefOf(cwd);
    const here = await resolveRepo(env, cwd.path);
    const root = here ? here.root : cwd.path;
    const rootPath = envPathOf(env, root);
    const again = this.spaceForCwd(rootPath);
    if (again) return { ok: true, value: again };
    const branch = here ? ((await wt.currentBranch(env, root)) ?? '') : '';
    const name = root.replace(/[\\/]+$/, '').split(/[\\/]/).pop() || root;
    const project: Space = {
      id: randomUUID(), kind: 'project', repoRoot: rootPath, name, branch, baseBranch: '', path: rootPath,
      createdBy: 'user', sessionIds: [], state: 'ready', createdAt: Date.now()
    };
    this.put(project);
    return { ok: true, value: project };
  }

  /** Always a new workspace at this folder, even when one is there already: the same project opened twice, each with tabs of its own. */
  async addWorkspace(cwd: EnvPath): Promise<Result<Space>> {
    const env = envRefOf(cwd);
    const here = await resolveRepo(env, cwd.path);
    const root = here ? here.root : cwd.path;
    const rootPath = envPathOf(env, root);
    const same = [...this.spaces.values()].filter((x) => x.kind === 'project' && real(x.path) === real(rootPath));
    const base = (same[0]?.name ?? root.replace(/[\\/]+$/, '').split(/[\\/]/).pop()) || root;
    const name = dupName(base, new Set(same.map((x) => x.name)));
    const branch = here ? ((await wt.currentBranch(env, root)) ?? '') : '';
    const project: Space = {
      id: randomUUID(), kind: 'project', repoRoot: same[0]?.repoRoot ?? rootPath, name, branch, baseBranch: '', path: rootPath,
      createdBy: 'user', sessionIds: [], state: 'ready', createdAt: Date.now()
    };
    this.put(project);
    return { ok: true, value: project };
  }

  /** The same folder again, as another workspace. */
  duplicate(id: string): Promise<Result<Space>> {
    const s = this.spaces.get(id);
    if (!s || s.kind !== 'project') return Promise.resolve(err('Only a project can be duplicated.'));
    return this.addWorkspace(s.path);
  }

  /** The repository a folder belongs to, as Spaces group it (a Space's own worktree maps to the repository it came from). */
  async repoOf(cwd: EnvPath): Promise<EnvPath | undefined> {
    const here = await resolveRepo(envRefOf(cwd), cwd.path);
    if (!here) return undefined;
    const inSpace = [...this.spaces.values()].find((s) => s.path.path === here.root);
    return inSpace ? inSpace.repoRoot : envPathOf(envRefOf(cwd), here.root);
  }

  async create(a: CreateArgs): Promise<Result<Space>> {
    const from = a.fromSpaceId ? this.spaces.get(a.fromSpaceId) : undefined;
    if (a.fromSpaceId && !from) return err('No such Space.');
    const origin = from?.path ?? a.cwd;
    if (!origin) return err('Missing folder.');
    a = { ...a, cwd: origin };
    const cwd = origin;
    const env = envRefOf(cwd);
    const callerSpace = a.caller ? this.spaceOfSession(a.caller.sessionId) : undefined;
    const fromAgent = !!a.caller;
    if (callerSpace?.createdBy === 'agent') return err('A Space made by an agent cannot create Spaces of its own.');

    // a tab inside a Space's worktree belongs to that Space's repository
    const here = await resolveRepo(env, cwd.path);
    if (!here) return err('Not inside a git repository.');
    const parent = from ?? callerSpace ?? this.spaceForCwd(cwd);
    const repoRoot: EnvPath = parent ? parent.repoRoot : envPathOf(env, here.root);

    const max = this.deps.settings(repoRoot).maxAgentSpaces ?? DEFAULT_MAX_AGENT_SPACES;
    const live = { length: this.agentLoad(repoRoot) };
    if (fromAgent && live.length >= max) return err(`Limit reached: ${live.length} of ${max} agent Spaces are open in this repository. Merge or delete one first.`);

    const base = a.baseBranch ?? (parent?.kind === 'worktree' ? parent.branch : await wt.currentBranch(env, cwd.path));
    if (!base) return err('Cannot tell which branch to start from (detached HEAD). Pass a base branch.');

    const taken = new Set(this.list(repoRoot).map((s) => s.name));
    if (a.branch && !validBranchName(a.branch)) return err('That is not a valid branch name.');
    const name = uniqueName(a.name ?? a.branch?.replace(/\//g, '-'), taken);
    const folder = wt.worktreePathFor(repoRoot.path, name);
    const branch = a.branch ?? branchFor(name);
    const added = await wt.addWorktree(env, repoRoot.path, folder, branch, base, !!a.branch && (await wt.branchExists(env, repoRoot.path, a.branch)));
    if (!added.ok) return err(added.error);

    const space: Space = {
      id: randomUUID(), kind: 'worktree', repoRoot, name, slot: this.freeSlot(repoRoot), branch, baseBranch: base, path: envPathOf(env, folder),
      ...(parent ? { parentId: parent.id } : {}),
      createdBy: fromAgent ? 'agent' : 'user',
      ...(a.caller && !callerSpace ? { creatorSessionId: a.caller.sessionId } : {}),
      agentId: a.agentId ?? this.deps.lastAgent(),
      sessionIds: [], state: 'creating', createdAt: Date.now()
    };
    this.put(space);
    if (fromAgent) this.deps.notify?.(`An agent opened Space "${name}" (${live.length + 1}/${max})`);
    this.copyFiles(space);
    return this.launch(space, a.prompt, false, a.open ?? 'agent');
  }

  /** Brings a Space's tabs up: the setup command in a shell, and the agent (with the first prompt, or resuming). */
  private async launch(space: Space, prompt: string | undefined, resume: boolean, open: 'shell' | 'agent' = 'agent', setup = !resume): Promise<Result<Space>> {
    const env = envRefOf(space.path);
    if (open === 'shell') return this.launchShell(space);
    const agentProfile = this.deps.profileFor(env, 'agent');
    if (!agentProfile) {
      this.put({ ...space, state: 'failed', error: 'No profile for this environment.' });
      return err('No profile for this environment.');
    }
    try {
      const info = await this.deps.sessions.create({
        profileId: agentProfile, kind: 'agent', cwd: space.path, spaceId: space.id, title: space.name, cols: 120, rows: 30,
        agent: { adapterId: space.agentId ?? this.deps.lastAgent(), options: resume ? { resume: 'last' } : {} }
      });
      this.deps.onSession?.(info);
      space = { ...space, sessionIds: [...space.sessionIds, info.id], state: 'ready' };
      delete space.error;
      this.put(space);
      if (prompt?.trim()) this.sendToSession(info.id, prompt);
      if (setup) await this.runSetup(space);
      return { ok: true, value: this.spaces.get(space.id) ?? space };
    } catch (e) {
      const message = e instanceof Error ? e.message : String(e);
      this.put({ ...space, state: 'failed', error: message });
      return err(message);
    }
  }

  /** The rail's "new": a plain terminal in the worktree. The setup command, if any, is typed into it. */
  private async launchShell(space: Space): Promise<Result<Space>> {
    const profile = this.deps.profileFor(envRefOf(space.path), 'shell');
    if (!profile) {
      this.put({ ...space, state: 'failed', error: 'No profile for this environment.' });
      return err('No profile for this environment.');
    }
    try {
      const info = await this.deps.sessions.create({ profileId: profile, kind: 'shell', cwd: space.path, spaceId: space.id, title: space.name, cols: 120, rows: 30, presentation: 'blocks' });
      this.deps.onSession?.(info);
      const ready: Space = { ...space, sessionIds: [...space.sessionIds, info.id], state: 'ready' };
      this.put(ready);
      // no setup in a stili worktree: stili's agent may be working in that folder, and stili has a setup of its own
      const cmd = isStiliWorktree(ready.path.path) ? undefined : this.setupCommandFor(ready);
      if (cmd) setTimeout(() => this.deps.sessions.write(info.id, `${cmd}\r`), 1500);
      return { ok: true, value: ready };
    } catch (e) {
      const message = e instanceof Error ? e.message : String(e);
      this.put({ ...space, state: 'failed', error: message });
      return err(message);
    }
  }

  /** The setup command the user chose for the repository, if any. */
  private setupCommandFor(space: Space): string | undefined {
    return this.deps.settings(space.repoRoot).setupCommand?.trim() || undefined;
  }

  private copyFiles(space: Space): void {
    if (space.repoRoot.env === 'wsl') return; // the share is slow and the setup command can do it inside the distro
    const globs = this.deps.settings(space.repoRoot).copyGlobs ?? [];
    for (const g of globs) {
      if (g.includes('..') || /^([a-zA-Z]:)?[\\/]/.test(g) || /[*?[\]{}]/.test(g)) continue; // plain relative paths only
      const from = join(space.repoRoot.path, g);
      const to = join(space.path.path, g);
      try {
        if (existsSync(from) && !existsSync(to)) {
          mkdirSync(dirname(to), { recursive: true });
          cpSync(from, to, { recursive: true });
        }
      } catch {
        /* a file that cannot be copied is not worth failing the Space */
      }
    }
  }

  private async runSetup(space: Space): Promise<void> {
    const cmd = this.setupCommandFor(space);
    const profile = this.deps.profileFor(envRefOf(space.path), 'shell');
    if (!cmd || !profile) return;
    const info = await this.deps.sessions.create({ profileId: profile, kind: 'shell', cwd: space.path, spaceId: space.id, title: `${space.name} setup`, cols: 120, rows: 30 });
    this.deps.onSession?.(info);
    const cur = this.spaces.get(space.id);
    if (cur) this.put({ ...cur, sessionIds: [...cur.sessionIds, info.id] });
    // the shell needs a moment before it takes input
    setTimeout(() => this.deps.sessions.write(info.id, `${cmd}\r`), 1500);
  }

  /** Types a message into the Space's agent when it is waiting; otherwise keeps it until it is. */
  send(id: string, text: string): Result<{ queued: boolean }> {
    if (!this.spaces.has(id)) return err('No such Space.');
    const sid = this.agentSession(id);
    if (!sid) return err('There is no agent in this Space.');
    return { ok: true, value: this.sendToSession(sid, text) };
  }

  /** Queues a message for one agent tab and delivers it as soon as that agent has stopped. */
  private sendToSession(sid: string, text: string): { queued: boolean } {
    const q = this.queue.get(sid) ?? [];
    q.push(text);
    this.queue.set(sid, q);
    this.awaitingStart.add(sid);
    const delivered = this.flush(sid);
    if (!delivered && !this.timers.has(sid)) this.armFallback(sid);
    return { queued: !delivered };
  }

  /** A hook-less agent (Windows) never reports a state, so after a while the message goes in anyway. */
  private armFallback(sid: string): void {
    this.timers.set(sid, setTimeout(() => {
      this.timers.delete(sid);
      if (this.deps.statusOf(sid) === undefined) this.flush(sid, true);
    }, 6000));
  }

  /** The agent of a Space: an agent tab, or a shell where `claude` / `codex` was typed. */
  agentSession(spaceId: string): string | undefined {
    const s = this.spaces.get(spaceId);
    return s?.sessionIds.find((sid) => {
      const i = this.deps.sessions.get(sid);
      return !!i && (i.kind === 'agent' || !!i.runningAgent) && i.state !== 'exited' && i.state !== 'failed';
    });
  }

  /** Called on every agent status change; delivers a waiting message when its agent has stopped. */
  onStatus(sessionId: string): void {
    const state = this.deps.statusOf(sessionId);
    if (state === 'working' || state === 'starting') {
      this.awaitingStart.delete(sessionId);
      const own = this.spaceOfSession(sessionId);
      if (own) {
        clearTimeout(this.autoMergeTimers.get(own.id));
        this.autoMergeTimers.delete(own.id);
        this.autoMergeTried.delete(own.id);
      }
    } else if (state === 'finished' && !this.awaitingStart.has(sessionId)) this.scheduleAutoMerge(sessionId);
    if (this.queue.get(sessionId)?.length) this.flush(sessionId);
    this.checkWaiters(sessionId);
  }

  private flush(sid: string, force = false): boolean {
    const q = this.queue.get(sid);
    if (!q?.length) return false;
    const state = this.deps.statusOf(sid);
    if (!force && !(state && IDLE.has(state))) return false;
    const text = q.shift()!;
    this.deps.sessions.write(sid, `\x1b[200~${text.replace(/\x1b/g, '')}\x1b[201~`);
    setTimeout(() => this.deps.sessions.write(sid, '\r'), 150);
    if (!q.length) this.queue.delete(sid);
    // a prompt that never makes the agent work (it answered at once, or it reports no state) must not hold a waiter forever
    setTimeout(() => {
      this.awaitingStart.delete(sid);
      this.checkWaiters(sid);
    }, 30_000);
    return true;
  }

  /**
   * Starts another agent in a pane beside the caller (the same Space and folder, no copy of the files) with a task. It is the agent
   * counterpart of splitting a pane: the caller keeps the focus and can read it, wait for it, send to it and close it.
   */
  async openAgentHere(a: { caller: { sessionId: string }; cwd: EnvPath | undefined; prompt: string; agentId?: AgentId; direction?: 'right' | 'down' }): Promise<Result<{ space: Space; sessionId: string }>> {
    if (this.spawnedBy.has(a.caller.sessionId)) return err('An agent that was started by another agent cannot start agents of its own.');
    const own = this.spaceOfSession(a.caller.sessionId);
    const space = own ?? (a.cwd ? (await this.ensureProject(a.cwd).then((r) => (r.ok ? r.value : undefined))) : undefined);
    if (!space) return err('Cannot tell which project you are in.');
    const max = this.deps.settings(space.repoRoot).maxAgentSpaces ?? DEFAULT_MAX_AGENT_SPACES;
    const load = this.agentLoad(space.repoRoot);
    if (load >= max) return err(`Limit reached: ${load} of ${max} agent Spaces and agent tabs are open in this repository. Merge or delete one first.`);
    const profile = this.deps.profileFor(envRefOf(space.path), 'agent');
    if (!profile) return err('No profile for this environment.');
    try {
      const info = await this.deps.sessions.create({
        profileId: profile, kind: 'agent', cwd: space.path, spaceId: space.id, title: space.name, cols: 120, rows: 30,
        placement: { beside: a.caller.sessionId, edge: a.direction === 'down' ? 'bottom' : 'right' },
        agent: { adapterId: a.agentId ?? this.deps.lastAgent(), options: {} }
      });
      this.deps.onSession?.(info);
      this.agentTabs.add(info.id);
      this.spawnedBy.set(info.id, a.caller.sessionId);
      const cur = this.spaces.get(space.id) ?? space;
      this.put({ ...cur, sessionIds: [...cur.sessionIds, info.id] });
      this.sendToSession(info.id, a.prompt);
      this.deps.notify?.(`An agent started another agent in "${space.name}"`);
      return { ok: true, value: { space: this.spaces.get(space.id) ?? space, sessionId: info.id } };
    } catch (e) {
      return err(e instanceof Error ? e.message : String(e));
    }
  }

  private isAgentTab(sid: string): boolean {
    const i = this.deps.sessions.get(sid);
    return !!i && (i.kind === 'agent' || !!i.runningAgent);
  }

  /** The agents in the Space of the caller (its own tab included), with their state. */
  listAgents(caller: { sessionId: string }): Array<{ id: string; agent: string; state: string; title: string; mine: boolean; you: boolean }> {
    const space = this.spaceOfSession(caller.sessionId);
    if (!space) return [];
    return space.sessionIds.filter((sid) => this.isAgentTab(sid)).map((sid) => {
      const i = this.deps.sessions.get(sid)!;
      return {
        id: sid,
        agent: i.agentId ?? i.runningAgent?.agentId ?? 'claude-code',
        state: i.state === 'exited' || i.state === 'failed' ? 'exited' : (this.deps.statusOf(sid) ?? 'unknown'),
        title: i.title,
        mine: this.spawnedBy.get(sid) === caller.sessionId,
        you: sid === caller.sessionId
      };
    });
  }

  private sameSpace(a: string, b: string): boolean {
    const x = this.spaceOfSession(a);
    return !!x && x.id === this.spaceOfSession(b)?.id;
  }

  /** What an agent in the same Space shows on its screen. */
  async readAgent(caller: { sessionId: string }, sid: string, lines: number): Promise<Result<string>> {
    if (!this.isAgentTab(sid) || !this.sameSpace(caller.sessionId, sid)) return err('No such agent in this workspace.');
    const text = await this.deps.screenOf?.(sid, lines);
    return text === undefined ? err('The screen of that agent is not available.') : { ok: true, value: text };
  }

  /** Sends more work to an agent the caller started. */
  sendToAgent(caller: { sessionId: string }, sid: string, text: string): Result<{ queued: boolean }> {
    if (this.spawnedBy.get(sid) !== caller.sessionId) return err('Only the agent that started an agent can send to it.');
    return { ok: true, value: this.sendToSession(sid, text) };
  }

  /** Closes the pane of an agent the caller started. */
  async closeAgent(caller: { sessionId: string }, sid: string): Promise<Result<void>> {
    if (this.spawnedBy.get(sid) !== caller.sessionId) return err('Only the agent that started an agent can close it.');
    await this.deps.sessions.close(sid).catch(() => undefined);
    return { ok: true, value: undefined };
  }

  /** The state that ends a wait, or nothing while the agent is still busy. */
  private waitOutcome(sid: string, until: WaitUntil): string | undefined {
    const i = this.deps.sessions.get(sid);
    if (!i || i.state === 'exited' || i.state === 'failed') return 'exited';
    if (this.queue.get(sid)?.length || this.awaitingStart.has(sid)) return undefined;
    const state = this.deps.statusOf(sid);
    return state && WAIT_STATES[until].has(state) ? state : undefined;
  }

  /** Resolves when the agent stops (or is blocked, or is done), when it ends, or after the timeout. */
  waitAgent(caller: { sessionId: string }, sid: string, until: WaitUntil, timeoutMs: number): Promise<Result<WaitResult>> {
    if (!this.isAgentTab(sid) || !this.sameSpace(caller.sessionId, sid)) return Promise.resolve(err('No such agent in this workspace.'));
    const now = this.waitOutcome(sid, until);
    if (now) return Promise.resolve({ ok: true, value: { state: now, timedOut: false } });
    return new Promise((resolve) => {
      const w = {
        sid, until,
        resolve: (r: WaitResult) => resolve({ ok: true, value: r }),
        timer: setTimeout(() => {
          this.waiters.delete(w);
          resolve({ ok: true, value: { state: this.deps.statusOf(sid) ?? 'unknown', timedOut: true } });
        }, Math.max(1000, Math.min(timeoutMs, 600_000)))
      };
      this.waiters.add(w);
    });
  }

  private checkWaiters(sid: string): void {
    for (const w of [...this.waiters]) {
      if (w.sid !== sid) continue;
      const state = this.waitOutcome(sid, w.until);
      if (!state) continue;
      clearTimeout(w.timer);
      this.waiters.delete(w);
      w.resolve({ state, timedOut: false });
    }
  }

  /**
   * Merges a worktree without an agent: commits what is not committed, brings the base in (inside the worktree), merges into the base and
   * removes the worktree. Stops without touching anything when the base has uncommitted work; a conflict is aborted and reported.
   */
  async quickMerge(id: string): Promise<SpaceMergeResult> {
    const s = this.spaces.get(id);
    if (!s || s.kind !== 'worktree') return { ok: false, reason: 'git', message: 'No such Space.' };
    if (isStiliWorktree(s.path.path)) return { ok: false, reason: 'git', message: STILI_OWNED };
    const env = envRefOf(s.path);
    const base = await wt.worktreeOfBranch(env, s.repoRoot.path, s.baseBranch);
    if (!base) return { ok: false, reason: 'git', message: `Branch ${s.baseBranch} is not checked out anywhere, so it cannot be merged into.` };
    if (await wt.isDirty(env, base)) return { ok: false, reason: 'dirty-base', message: `${s.baseBranch} has changes that are not committed. Commit or stash them, then merge again.` };
    const saved = await wt.commitAll(env, s.path.path, `Save the work of ${s.name}`);
    if (!saved.ok) return { ok: false, reason: 'git', message: saved.error };
    const fresh = await wt.mergeBaseInto(env, s.path.path, s.baseBranch);
    if (!fresh.ok) return fresh;
    const merged = await wt.mergeInto(env, s.path.path, base, s.branch, `Merge ${s.branch}`);
    if (!merged.ok) return merged;
    const removed = await this.remove(id, true, undefined);
    if (!removed.ok) return { ok: false, reason: 'git', message: `Merged, but the worktree could not be removed: ${removed.error}` };
    return { ok: true };
  }

  /**
   * "Merge" on a row: done here at once. Only a conflict needs a mind, so then the Space's own agent is asked (it knows the work);
   * with no agent running, one is started.
   */
  async requestMerge(id: string): Promise<Result<{ opened: boolean; queued: boolean; merged: boolean }>> {
    const s = this.spaces.get(id);
    if (!s || s.kind !== 'worktree') return err('No such Space.');
    if (isStiliWorktree(s.path.path)) return err(STILI_OWNED);
    const quick = await this.quickMerge(id);
    if (quick.ok) return { ok: true, value: { opened: false, queued: false, merged: true } };
    if (quick.reason !== 'conflict') return err(quick.message);
    const prompt = mergePrompt(s);
    const sid = this.agentSession(id);
    if (sid) return { ok: true, value: { opened: false, queued: this.sendToSession(sid, prompt).queued, merged: false } };
    const r = await this.launch(s, prompt, false, 'agent', false);
    return r.ok ? { ok: true, value: { opened: true, queued: true, merged: false } } : r;
  }

  /** A worktree an agent opened, whose agent has stopped: merge it after a short wait, unless the agent starts again. */
  private scheduleAutoMerge(sessionId: string): void {
    const s = this.spaceOfSession(sessionId);
    if (!s || s.kind !== 'worktree' || s.state !== 'ready' || s.createdBy !== 'agent' || !this.deps.autoMerge?.()) return;
    if (isStiliWorktree(s.path.path)) return;
    if (this.autoMergeTried.has(s.id) || this.autoMergeTimers.has(s.id)) return;
    this.autoMergeTimers.set(s.id, setTimeout(() => {
      this.autoMergeTimers.delete(s.id);
      void this.autoMerge(s.id, sessionId).catch((e) => {
        const why = e instanceof Error ? e.message : String(e);
        this.deps.notify?.(`Auto-merge failed: ${why}`);
        this.deps.alert?.(sessionId, `${s.name}: not merged`, why);
      });
    }, this.deps.autoMergeWaitMs ?? AUTO_MERGE_WAIT_MS));
  }

  private async autoMerge(id: string, sessionId: string): Promise<void> {
    const s = this.spaces.get(id);
    if (!s || this.deps.statusOf(sessionId) !== 'finished' || !this.deps.autoMerge?.()) return;
    const env = envRefOf(s.path);
    // nothing done in it: leave it for the person (an empty worktree is not "finished work")
    if (!(await wt.isDirty(env, s.path.path)) && (await wt.aheadCount(env, s.path.path, s.baseBranch, s.branch)) === 0) return;
    const r = await this.quickMerge(id);
    if (!r.ok) {
      this.autoMergeTried.add(id);
      this.deps.notify?.(`${s.name}: could not merge by itself. ${r.message}`);
      this.deps.alert?.(sessionId, `${s.name}: not merged`, r.message);
      return;
    }
    this.deps.notify?.(`${s.name}: merged into ${s.baseBranch} and removed.`);
    if (s.creatorSessionId) this.sendToSession(s.creatorSessionId, `The Space "${s.name}" finished: its work was merged into ${s.baseBranch} and the Space was removed. Nothing more to merge.`);
  }

  /** Only the name shown in the rail changes: the branch and the folder keep theirs. */
  rename(id: string, name: string): Result<Space> {
    const s = this.spaces.get(id);
    const clean = name.trim().slice(0, 60);
    if (!s || !clean) return err('No such Space.');
    const next = { ...s, name: clean, customName: true };
    this.put(next);
    return { ok: true, value: next };
  }

  /** A tab opened by the page belongs to the Space the user was in. */
  assignSession(sessionId: string, spaceId: string): void {
    const s = this.spaces.get(spaceId);
    if (!s || s.sessionIds.includes(sessionId)) return;
    this.put({ ...s, sessionIds: [...s.sessionIds, sessionId] });
  }

  /** Takes a workspace off the rail and closes its tabs. The files (and a worktree's branch) stay; "Open worktree" brings it back. */
  async closeSpace(id: string): Promise<Result<void>> {
    const s = this.spaces.get(id);
    if (!s) return err('No such workspace.');
    if (this.list().some((x) => x.parentId === id)) return err('Close the worktrees opened from it first.');
    for (const sid of s.sessionIds) await this.deps.sessions.close(sid).catch(() => undefined);
    this.spaces.delete(id);
    this.deps.store.delete(id);
    this.deps.emit(this.list());
    return { ok: true, value: undefined };
  }

  closeProject(id: string): Promise<Result<void>> {
    return this.closeSpace(id);
  }

  /** The checkouts of the repository a workspace belongs to, and which of them already are workspaces. */
  async listCheckouts(spaceId: string): Promise<Result<Array<{ path: string; branch?: string; isMain: boolean; open: boolean; spaceId?: string }>>> {
    const s = this.spaces.get(spaceId);
    if (!s) return err('No such workspace.');
    const env = envRefOf(s.repoRoot);
    const known = this.list(s.repoRoot);
    const items = await wt.listWorktrees(env, s.repoRoot.path);
    return {
      ok: true,
      value: items.map((c) => {
        const mine = known.find((x) => real(x.path) === real(envPathOf(env, c.path)));
        return { path: c.path, isMain: c.isMain, open: !!mine, ...(c.branch ? { branch: c.branch } : {}), ...(mine ? { spaceId: mine.id } : {}) };
      })
    };
  }

  /** Makes a checkout that already exists a workspace (nothing is created in git); one that already is one is returned as it is. */
  async openCheckout(spaceId: string, path: string, name?: string): Promise<Result<Space>> {
    const s = this.spaces.get(spaceId);
    if (!s) return err('No such workspace.');
    const env = envRefOf(s.repoRoot);
    const items = await wt.listWorktrees(env, s.repoRoot.path);
    const c = items.find((x) => real(envPathOf(env, x.path)) === real(envPathOf(env, path)));
    if (!c) return err('That checkout is not part of this repository.');
    const there = envPathOf(env, c.path);
    const have = this.list(s.repoRoot).find((x) => real(x.path) === real(there));
    if (have) return { ok: true, value: have };
    if (c.isMain) return this.ensureProject(there);
    const project = this.list(s.repoRoot).find((x) => x.kind === 'project');
    const base = project ? ((await wt.currentBranch(env, project.path.path)) ?? project.branch) : (await wt.currentBranch(env, s.repoRoot.path)) ?? '';
    const taken = new Set(this.list(s.repoRoot).map((x) => x.name));
    const given = name?.trim().slice(0, 60);
    // a name the caller gives (a card's title) is shown as written; a folder name is made safe
    const label = given ? dupName(given, taken) : uniqueName(c.path.replace(/[\\/]+$/, '').split(/[\\/]/).pop(), taken);
    const space: Space = {
      id: randomUUID(), kind: 'worktree', repoRoot: s.repoRoot, name: label, slot: this.freeSlot(s.repoRoot), branch: c.branch ?? '', baseBranch: base, path: there,
      ...(project ? { parentId: project.id } : {}), createdBy: 'user', agentId: this.deps.lastAgent(), sessionIds: [], state: 'creating', createdAt: Date.now()
    };
    this.put(space);
    return this.launch(space, undefined, false, 'shell');
  }

  /** Pushes the Space's branch and opens a pull request with `gh`, returning its address. */
  async openPr(id: string): Promise<Result<string>> {
    const s = this.spaces.get(id);
    if (!s || s.kind !== 'worktree') return err('No such Space.');
    if (isStiliWorktree(s.path.path)) return err(STILI_OWNED);
    const env = envRefOf(s.path);
    const risk = await this.risk(id);
    if (risk.ok && risk.value.dirty) return err('The Space has uncommitted changes. Commit them first.');
    const push = await runGit(env, s.path.path, ['push', '-u', 'origin', s.branch], { timeoutMs: 180_000 });
    if (push.code !== 0) return err(errorText(push));
    const pr = await this.deps.runGh?.(env, s.path.path, ['pr', 'create', '--fill', '--base', s.baseBranch, '--head', s.branch]);
    if (!pr) return err('The GitHub CLI (gh) is not available.');
    return pr.ok ? { ok: true, value: pr.out.trim().split(/\r?\n/).pop() ?? '' } : err(pr.error);
  }

  async diff(id: string): Promise<Result<SpaceDiffSummary>> {
    const s = this.spaces.get(id);
    if (!s || s.kind !== 'worktree') return err('No such Space.');
    return { ok: true, value: await wt.diffSummary(envRefOf(s.path), s.path.path, s.baseBranch, s.branch) };
  }

  async diffText(id: string): Promise<Result<string>> {
    const s = this.spaces.get(id);
    if (!s || s.kind !== 'worktree') return err('No such Space.');
    return { ok: true, value: await wt.diffText(envRefOf(s.path), s.path.path, s.baseBranch, s.branch) };
  }

  async merge(id: string, caller?: { sessionId: string }, cleanup = true): Promise<SpaceMergeResult> {
    const s = this.spaces.get(id);
    if (!s || s.kind !== 'worktree') return { ok: false, reason: 'git', message: 'No such Space.' };
    if (isStiliWorktree(s.path.path)) return { ok: false, reason: 'git', message: STILI_OWNED };
    const itself = !!caller && this.spaceOfSession(caller.sessionId)?.id === s.id; // the agent working in a Space may merge its own work
    if (!itself && !this.canManage(s, caller)) return { ok: false, reason: 'git', message: 'Only the agent that created a Space can merge it.' };
    const env = envRefOf(s.path);
    const base = await wt.worktreeOfBranch(env, s.repoRoot.path, s.baseBranch);
    if (!base) return { ok: false, reason: 'git', message: `Branch ${s.baseBranch} is not checked out anywhere, so it cannot be merged into.` };
    const r = await wt.mergeInto(env, s.path.path, base, s.branch, `Merge ${s.branch}`);
    if (r.ok && cleanup) {
      if (itself) {
        // the agent is still waiting for this answer; its tab is closed a moment later
        this.put({ ...s, state: 'merged' });
        setTimeout(() => void this.remove(id, true, undefined).then((d) => { if (!d.ok) this.deps.notify?.(`${s.name}: merged, but not removed: ${d.error}`); }), 5000);
      } else await this.remove(id, true, undefined);
    }
    return r;
  }

  /** What would be lost by deleting the Space: asked before a user confirms. */
  async risk(id: string): Promise<Result<{ dirty: boolean; unmerged: number }>> {
    const s = this.spaces.get(id);
    if (!s || s.kind !== 'worktree') return err('No such Space.');
    const env = envRefOf(s.path);
    return { ok: true, value: { dirty: await wt.isDirty(env, s.path.path), unmerged: await wt.aheadCount(env, s.path.path, s.baseBranch, s.branch) } };
  }

  async remove(id: string, force: boolean, caller?: { sessionId: string }): Promise<Result<void>> {
    const s = this.spaces.get(id);
    if (!s || s.kind !== 'worktree') return err('No such Space.');
    if (isStiliWorktree(s.path.path)) return err(STILI_OWNED);
    if (!this.canManage(s, caller)) return err('Only the agent that created a Space can delete it.');
    if (this.list().some((x) => x.parentId === id)) return err('This Space has child Spaces. Delete those first.');
    const env = envRefOf(s.path);
    if (!force) {
      const r = await this.risk(id);
      if (r.ok && (r.value.dirty || r.value.unmerged > 0)) return err(`It has ${r.value.dirty ? 'uncommitted changes' : ''}${r.value.dirty && r.value.unmerged ? ' and ' : ''}${r.value.unmerged ? `${r.value.unmerged} unmerged commit(s)` : ''}. Pass force to discard them.`);
    }
    for (const sid of s.sessionIds) await this.deps.sessions.close(sid).catch(() => undefined);
    const done = await wt.removeWorktree(env, s.repoRoot.path, s.path.path, s.branch, true);
    if (!done.ok) return err(done.error);
    this.spaces.delete(id);
    for (const sid of s.sessionIds) this.queue.delete(sid);
    this.deps.store.delete(id);
    this.deps.emit(this.list());
    return { ok: true, value: undefined };
  }

  /** A tab of a Space was closed. */
  sessionClosed(sessionId: string): void {
    this.queue.delete(sessionId);
    this.agentTabs.delete(sessionId);
    this.spawnedBy.delete(sessionId);
    this.awaitingStart.delete(sessionId);
    this.checkWaiters(sessionId);
    const s = this.spaceOfSession(sessionId);
    if (s) this.put({ ...s, sessionIds: s.sessionIds.filter((x) => x !== sessionId) });
  }

  /** After a restart: forget Spaces whose folder is gone and bring the others' agents back, resuming their last conversation. */
  async restore(live: ReadonlySet<string> = new Set()): Promise<void> {
    for (const s of [...this.spaces.values()]) {
      if (!existsSync(s.path.path) && s.path.env !== 'wsl') {
        this.spaces.delete(s.id);
        this.deps.store.delete(s.id);
        continue;
      }
      // a user-made Space comes back as the tabs the page restores; one an agent opened gets its agent back, resuming the conversation
      // (an agent the background process kept running is already there: it is not started a second time)
      if (s.kind === 'worktree' && s.createdBy === 'agent' && (s.state === 'ready' || s.state === 'creating') && !s.sessionIds.some((id) => live.has(id))) await this.launch({ ...s, sessionIds: [] }, undefined, true);
    }
    this.deps.emit(this.list());
  }
}

/** What the agent of a Space is told when its row's Merge is pressed. */
export function mergePrompt(s: Space): string {
  return [
    `Merge this task's work into \`${s.baseBranch}\` and finish. Do exactly this:`,
    '1. Commit everything that is not committed yet, with a clear message.',
    `2. Run \`git merge ${s.baseBranch}\` here to bring in the latest ${s.baseBranch}. If there are conflicts, resolve them so both sides' intent is kept, then commit.`,
    '3. Run the project\'s tests or checks if it has any, and fix what you broke.',
    `4. Call the arctri MCP tool \`space_merge\` with no arguments. It merges this branch into ${s.baseBranch} and removes this Space.`,
    'If something is unclear or fails, stop and explain instead of guessing.'
  ].join('\n');
}

/** "Arctri", then "Arctri 2", "Arctri 3"... the first not taken. */
export function dupName(base: string, taken: ReadonlySet<string>): string {
  if (!taken.has(base)) return base;
  for (let n = 2; n < 1000; n++) if (!taken.has(`${base} ${n}`)) return `${base} ${n}`;
  return `${base} ${Date.now().toString(36)}`;
}
