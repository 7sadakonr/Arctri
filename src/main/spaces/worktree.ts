import { posix, win32 } from 'node:path';
import type { EnvironmentRef } from '@shared/types/env';
import type { SpaceDiffSummary, SpaceMergeResult } from '@shared/types/space';
import { errorText, runGit, validBranchName } from '../git/actions';

export type Op<T = void> = { ok: true; value: T } | { ok: false; error: string };
const fail = (error: string): { ok: false; error: string } => ({ ok: false, error });

const isWinPath = (p: string): boolean => /^[a-zA-Z]:[\\/]/.test(p) || p.startsWith('\\\\');
const lib = (p: string) => (isWinPath(p) ? win32 : posix);

/** `<parent>/<repo>.worktrees/<name>`: next to the repository, never inside it. */
export function worktreePathFor(repoRoot: string, name: string): string {
  const l = lib(repoRoot);
  const trimmed = repoRoot.replace(/[\\/]+$/, '');
  return l.join(l.dirname(trimmed), `${l.basename(trimmed)}.worktrees`, name);
}

export async function currentBranch(env: EnvironmentRef, cwd: string): Promise<string | undefined> {
  const r = await runGit(env, cwd, ['rev-parse', '--abbrev-ref', 'HEAD']);
  const b = r.stdout.trim();
  return r.code === 0 && b && b !== 'HEAD' ? b : undefined;
}

/** `git worktree add -b <branch> <path> <base>`, or without `-b` when the branch already exists (then it is checked out as it is). */
export async function addWorktree(env: EnvironmentRef, repoRoot: string, path: string, branch: string, base: string, existing = false): Promise<Op> {
  if (!validBranchName(branch) || !validBranchName(base)) return fail('invalid branch name');
  const r = await runGit(env, repoRoot, existing ? ['worktree', 'add', path, branch] : ['worktree', 'add', '-b', branch, path, base], { timeoutMs: 120_000 });
  return r.code === 0 ? { ok: true, value: undefined } : fail(errorText(r));
}

export async function isDirty(env: EnvironmentRef, cwd: string): Promise<boolean> {
  const r = await runGit(env, cwd, ['status', '--porcelain']);
  return r.code !== 0 || r.stdout.trim().length > 0;
}

/** Commits on the Space's branch that its base does not have. */
export async function aheadCount(env: EnvironmentRef, cwd: string, base: string, branch: string): Promise<number> {
  const r = await runGit(env, cwd, ['rev-list', '--count', `${base}..${branch}`]);
  return r.code === 0 ? Number(r.stdout.trim()) || 0 : 0;
}

/** Files that differ from where the branch left its base (three-dot), plus uncommitted ones. */
export async function diffSummary(env: EnvironmentRef, worktree: string, base: string, branch: string): Promise<SpaceDiffSummary> {
  const [ahead, dirty, names] = await Promise.all([
    aheadCount(env, worktree, base, branch),
    isDirty(env, worktree),
    runGit(env, worktree, ['diff', '--name-status', `${base}...${branch}`])
  ]);
  const files = names.stdout.split(/\r?\n/).filter(Boolean).map((l) => {
    const [status = '?', ...rest] = l.split('\t');
    return { status, path: rest.join('\t') };
  });
  return { base, ahead, dirty, files };
}

export async function diffText(env: EnvironmentRef, worktree: string, base: string, branch: string, maxBytes = 200_000): Promise<string> {
  const r = await runGit(env, worktree, ['diff', `${base}...${branch}`], { timeoutMs: 60_000 });
  return r.stdout.length > maxBytes ? `${r.stdout.slice(0, maxBytes)}\n[diff truncated]` : r.stdout;
}

/**
 * Merges the Space's branch into its base with `--no-ff`, run in the base's own worktree. It refuses (and leaves nothing
 * behind) when the Space or the base has uncommitted work, and aborts on conflicts.
 */
export async function mergeInto(env: EnvironmentRef, spaceWorktree: string, baseWorktree: string, branch: string, message: string): Promise<SpaceMergeResult> {
  if (await isDirty(env, spaceWorktree)) return { ok: false, reason: 'dirty-space', message: 'The Space has uncommitted changes. Commit them first.' };
  if (await isDirty(env, baseWorktree)) return { ok: false, reason: 'dirty-base', message: 'The base branch has uncommitted changes.' };
  const r = await runGit(env, baseWorktree, ['-c', 'user.useConfigOnly=false', 'merge', '--no-ff', '-m', message, branch], { timeoutMs: 120_000 });
  if (r.code === 0) return { ok: true };
  await runGit(env, baseWorktree, ['merge', '--abort']);
  const conflict = /conflict/i.test(r.stdout + r.stderr);
  return { ok: false, reason: conflict ? 'conflict' : 'git', message: conflict ? 'Merge conflict. The merge was aborted; ask the Space\'s agent to rebase.' : errorText(r) };
}

/** Commits everything not committed yet in a worktree (nothing to commit is fine). */
export async function commitAll(env: EnvironmentRef, cwd: string, message: string): Promise<Op> {
  if (!(await isDirty(env, cwd))) return { ok: true, value: undefined };
  const add = await runGit(env, cwd, ['add', '-A']);
  if (add.code !== 0) return fail(errorText(add));
  const r = await runGit(env, cwd, ['-c', 'user.useConfigOnly=false', 'commit', '-m', message], { timeoutMs: 120_000 });
  return r.code === 0 ? { ok: true, value: undefined } : fail(errorText(r));
}

/** Brings the latest of `base` into the Space's branch, inside the Space, so a conflict never touches the base. A conflict is aborted. */
export async function mergeBaseInto(env: EnvironmentRef, spaceWorktree: string, base: string): Promise<SpaceMergeResult> {
  const r = await runGit(env, spaceWorktree, ['-c', 'user.useConfigOnly=false', 'merge', '--no-edit', base], { timeoutMs: 120_000 });
  if (r.code === 0) return { ok: true };
  await runGit(env, spaceWorktree, ['merge', '--abort']);
  const conflict = /conflict/i.test(r.stdout + r.stderr);
  return { ok: false, reason: conflict ? 'conflict' : 'git', message: conflict ? 'Merge conflict while bringing in the base branch. The merge was aborted.' : errorText(r) };
}

/** Removes the worktree folder, then the branch. `force` discards uncommitted and unmerged work. */
export async function removeWorktree(env: EnvironmentRef, repoRoot: string, path: string, branch: string, force: boolean): Promise<Op> {
  const rm = await runGit(env, repoRoot, ['worktree', 'remove', ...(force ? ['--force'] : []), path], { timeoutMs: 60_000 });
  if (rm.code !== 0 && !/is not a working tree/i.test(rm.stderr)) return fail(errorText(rm));
  await runGit(env, repoRoot, ['worktree', 'prune']);
  const br = await runGit(env, repoRoot, ['branch', force ? '-D' : '-d', branch]);
  if (br.code !== 0 && !/not found/i.test(br.stderr)) return fail(errorText(br));
  return { ok: true, value: undefined };
}

export async function pruneWorktrees(env: EnvironmentRef, repoRoot: string): Promise<void> {
  await runGit(env, repoRoot, ['worktree', 'prune']);
}

/** The worktree where `branch` is checked out, if any (the base Space or the main checkout). */
export async function worktreeOfBranch(env: EnvironmentRef, repoRoot: string, branch: string): Promise<string | undefined> {
  const r = await runGit(env, repoRoot, ['worktree', 'list', '--porcelain']);
  if (r.code !== 0) return undefined;
  let path: string | undefined;
  for (const line of r.stdout.split(/\r?\n/)) {
    if (line.startsWith('worktree ')) path = line.slice(9);
    else if (line === `branch refs/heads/${branch}`) return path;
  }
  return undefined;
}

export async function branchExists(env: EnvironmentRef, repoRoot: string, branch: string): Promise<boolean> {
  if (!validBranchName(branch)) return false;
  return (await runGit(env, repoRoot, ['rev-parse', '--verify', '-q', `refs/heads/${branch}`])).code === 0;
}

export interface Checkout {
  path: string;
  /** Absent for a detached HEAD. */
  branch?: string;
  head: string;
  /** The repository's own checkout (the first one git lists). */
  isMain: boolean;
}

/** Every checkout of the repository: its own folder and each linked worktree, in git's order. */
export async function listWorktrees(env: EnvironmentRef, repoRoot: string): Promise<Checkout[]> {
  const r = await runGit(env, repoRoot, ['worktree', 'list', '--porcelain']);
  if (r.code !== 0) return [];
  const out: Checkout[] = [];
  let cur: Partial<Checkout> | undefined;
  const flush = () => {
    if (cur?.path) out.push({ path: cur.path, head: cur.head ?? '', isMain: out.length === 0, ...(cur.branch ? { branch: cur.branch } : {}) });
    cur = undefined;
  };
  for (const line of r.stdout.split(/\r?\n/)) {
    if (line.startsWith('worktree ')) {
      flush();
      cur = { path: line.slice(9) };
    } else if (cur && line.startsWith('HEAD ')) cur.head = line.slice(5);
    else if (cur && line.startsWith('branch refs/heads/')) cur.branch = line.slice('branch refs/heads/'.length);
  }
  flush();
  return out;
}
