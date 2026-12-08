import { existsSync, mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { execFileSync } from 'node:child_process';
import { describe, expect, it } from 'vitest';
import { commitFile, git } from '../git/sync-test-repos';
import { addWorktree, aheadCount, branchExists, listWorktrees, currentBranch, diffSummary, isDirty, mergeInto, removeWorktree, worktreeOfBranch, worktreePathFor } from './worktree';

const env = { kind: 'local' } as const;

function repo(): string {
  const root = mkdtempSync(join(tmpdir(), 'arctri-spaces-'));
  const dir = join(root, 'proj');
  execFileSync('git', ['init', '-q', '-b', 'main', dir]);
  // merge commits need an identity; CI runners (Windows) cannot guess one
  git(dir, 'config', 'user.name', 't');
  git(dir, 'config', 'user.email', 't@t');
  commitFile(dir, 'a.txt', '1\n');
  return dir;
}

describe('worktree ops', () => {
  it('puts the worktree next to the repo', () => {
    expect(worktreePathFor('/x/proj', 'calm-otter')).toBe('/x/proj.worktrees/calm-otter');
    expect(worktreePathFor('C:\\code\\proj\\', 'a')).toBe('C:\\code\\proj.worktrees\\a');
  });

  it('creates, merges and removes a Space', async () => {
    const dir = repo();
    const wt = worktreePathFor(dir, 's1');
    expect((await addWorktree(env, dir, wt, 'arctri/s1', 'main')).ok).toBe(true);
    expect(existsSync(wt)).toBe(true);
    expect(await currentBranch(env, wt)).toBe('arctri/s1');

    writeFileSync(join(wt, 'b.txt'), 'x\n');
    expect(await isDirty(env, wt)).toBe(true);
    expect((await mergeInto(env, wt, dir, 'arctri/s1', 'm')).ok).toBe(false);
    git(wt, 'add', '-A');
    git(wt, 'commit', '-q', '-m', 'work');
    expect(await aheadCount(env, dir, 'main', 'arctri/s1')).toBe(1);
    expect((await diffSummary(env, wt, 'main', 'arctri/s1')).files).toEqual([{ status: 'A', path: 'b.txt' }]);

    expect(await worktreeOfBranch(env, dir, 'main')).toMatch(/proj$/);
    const base = (await worktreeOfBranch(env, dir, 'main'))!;
    expect((await mergeInto(env, wt, base, 'arctri/s1', 'merge s1')).ok).toBe(true);
    expect(existsSync(join(dir, 'b.txt'))).toBe(true);

    expect((await removeWorktree(env, dir, wt, 'arctri/s1', false)).ok).toBe(true);
    expect(existsSync(wt)).toBe(false);
  });

  it('aborts a conflicting merge and leaves the base clean', async () => {
    const dir = repo();
    const wt = worktreePathFor(dir, 's2');
    await addWorktree(env, dir, wt, 'arctri/s2', 'main');
    commitFile(wt, 'a.txt', 'space\n');
    commitFile(dir, 'a.txt', 'base\n');
    const r = await mergeInto(env, wt, dir, 'arctri/s2', 'm');
    expect(r).toMatchObject({ ok: false, reason: 'conflict' });
    expect(await isDirty(env, dir)).toBe(false);
  });

  it('refuses to remove unmerged work unless forced', async () => {
    const dir = repo();
    const wt = worktreePathFor(dir, 's3');
    await addWorktree(env, dir, wt, 'arctri/s3', 'main');
    commitFile(wt, 'c.txt', 'c\n');
    expect((await removeWorktree(env, dir, wt, 'arctri/s3', false)).ok).toBe(false);
    expect((await removeWorktree(env, dir, wt, 'arctri/s3', true)).ok).toBe(true);
  });

  it('lists every checkout, the repository first, and checks out a branch that already exists', async () => {
    const dir = repo();
    git(dir, 'branch', 'feature/x');
    expect(await branchExists(env, dir, 'feature/x')).toBe(true);
    expect(await branchExists(env, dir, 'nope')).toBe(false);
    const wtPath = worktreePathFor(dir, 'feature-x');
    expect((await addWorktree(env, dir, wtPath, 'feature/x', 'main', true)).ok).toBe(true);
    const list = await listWorktrees(env, dir);
    expect(list).toHaveLength(2);
    expect(list[0]).toMatchObject({ isMain: true, branch: 'main' });
    expect(list[1]).toMatchObject({ isMain: false, branch: 'feature/x' });
    // the same branch cannot be checked out twice: git's own words come back
    const again = await addWorktree(env, dir, worktreePathFor(dir, 'again'), 'feature/x', 'main', true);
    expect(again.ok).toBe(false);
  });
});

