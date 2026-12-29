import { execFileSync } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, expect, it, vi } from 'vitest';
import type { AgentState } from '@shared/types/agent-status';
import type { EnvPath } from '@shared/types/env';
import type { SessionInfo, SessionSpec } from '@shared/types/session';
import type { Space } from '@shared/types/space';
import { commitFile, git } from '../git/sync-test-repos';
import { SpaceService, dupName } from './space-service';

function setup(max = 8, auto = false, setupCommand?: string) {
  const root = mkdtempSync(join(tmpdir(), 'arctri-svc-'));
  const dir = join(root, 'proj');
  execFileSync('git', ['init', '-q', '-b', 'main', dir]);
  // merge commits need an identity; CI runners (Windows) cannot guess one
  git(dir, 'config', 'user.name', 't');
  git(dir, 'config', 'user.email', 't@t');
  commitFile(dir, 'a.txt', '1\n');
  const cwd: EnvPath = { env: 'local', path: dir as never };
  let n = 0;
  const written: Array<{ id: string; data: string }> = [];
  const status = new Map<string, AgentState>();
  const infos = new Map<string, SessionInfo>();
  let saved: Space[] = [];
  const created: SessionSpec[] = [];
  const alerts: string[] = [];
  const sentinel = { auto };
  const svc = new SpaceService({
    store: { save: (s) => void (saved = [...saved.filter((x) => x.id !== s.id), s]), delete: (id) => void (saved = saved.filter((x) => x.id !== id)), load: () => saved },
    settings: () => ({ maxAgentSpaces: max, ...(setupCommand ? { setupCommand } : {}) }),
    sessions: {
      create: async (spec) => {
        created.push(spec);
        const id = `s${++n}`;
        const info = { id, kind: spec.kind } as SessionInfo;
        infos.set(id, info);
        return info;
      },
      get: (id) => infos.get(id),
      write: (id, data) => void written.push({ id, data }),
      close: async (id) => void infos.delete(id)
    },
    screenOf: async (id, lines) => `screen:${id}:${lines}`,
    statusOf: (id) => status.get(id),
    profileFor: () => 'p',
    lastAgent: () => 'claude-code',
    emit: () => undefined,
    alert: (_id, title, body) => void alerts.push(`${title}: ${body}`),
    autoMerge: () => sentinel.auto,
    autoMergeWaitMs: 30
  });
  return { svc, cwd, dir, written, status, infos, created, alerts, sentinel };
}

describe('SpaceService', () => {
  it('creates a Space with an agent tab and queues the first prompt until the agent is idle', async () => {
    const { svc, cwd, written, status } = setup();
    const r = await svc.create({ cwd, name: 'Fix login', prompt: 'do it' });
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.value).toMatchObject({ name: 'fix-login', branch: 'arctri/fix-login', baseBranch: 'main', createdBy: 'user', state: 'ready' });
    expect(written).toHaveLength(0);
    status.set('s1', 'ready');
    svc.onStatus('s1');
    expect(written[0]!.data).toContain('do it');
  });

  it('only lets the creating agent manage a Space', async () => {
    const { svc, cwd } = setup();
    const a = await svc.create({ cwd, name: 'a', caller: { sessionId: 'main-agent' } });
    const b = await svc.create({ cwd, name: 'b', caller: { sessionId: 'other-agent' } });
    if (!a.ok || !b.ok) throw new Error('create failed');
    expect(svc.canManage(a.value, { sessionId: 'main-agent' })).toBe(true);
    expect(svc.canManage(a.value, { sessionId: 'other-agent' })).toBe(false);
    expect((await svc.remove(b.value.id, true, { sessionId: 'main-agent' })).ok).toBe(false);
    expect((await svc.remove(a.value.id, true, { sessionId: 'main-agent' })).ok).toBe(true);
  });

  it('refuses nesting from an agent-made Space and enforces the ceiling', async () => {
    const { svc, cwd } = setup(1);
    const a = await svc.create({ cwd, name: 'a', caller: { sessionId: 'x' } });
    if (!a.ok) throw new Error('create failed');
    const agentTab = (a.value.sessionIds[0])!;
    const nested = await svc.create({ cwd: a.value.path, name: 'n', caller: { sessionId: agentTab } });
    expect(nested.ok).toBe(false);
    const over = await svc.create({ cwd, name: 'b', caller: { sessionId: 'x' } });
    expect(over).toMatchObject({ ok: false });
    expect((over as { error: string }).error).toMatch(/Limit reached/);
    expect((await svc.create({ cwd, name: 'u' })).ok).toBe(true); // the user is not limited
  });

  it('refuses to delete unmerged work without force, and merges a clean Space', async () => {
    const { svc, cwd, dir } = setup();
    const r = await svc.create({ cwd, name: 'work' });
    if (!r.ok) throw new Error('create failed');
    commitFile(r.value.path.path, 'new.txt', 'n\n');
    expect((await svc.remove(r.value.id, false)).ok).toBe(false);
    expect((await svc.merge(r.value.id)).ok).toBe(true);
    expect(svc.get(r.value.id)).toBeUndefined();
    expect(git(dir, 'log', '--oneline')).toContain('Merge arctri/work');
  });

  it('adds a project once per folder and puts a tab in a worktree under its Space', async () => {
    const { svc, cwd, dir } = setup();
    const p = await svc.ensureProject(cwd);
    if (!p.ok) throw new Error('no project');
    expect(p.value).toMatchObject({ kind: 'project', name: 'proj', branch: 'main' });
    expect((await svc.ensureProject({ env: 'local', path: join(dir, 'sub') as never }))).toMatchObject({ ok: true, value: { id: p.value.id } });
    const w = await svc.create({ fromSpaceId: p.value.id, open: 'shell' });
    if (!w.ok) throw new Error('create failed');
    expect(w.value).toMatchObject({ kind: 'worktree', parentId: p.value.id, baseBranch: 'main' });
    expect(svc.spaceForCwd(w.value.path)?.id).toBe(w.value.id);
    expect(svc.spaceForCwd(cwd)?.id).toBe(p.value.id);
  });

  it('opens a plain shell for "new" and an agent when asked by an agent', async () => {
    const { svc, cwd, infos } = setup();
    const p = await svc.ensureProject(cwd);
    if (!p.ok) throw new Error('no project');
    const shell = await svc.create({ fromSpaceId: p.value.id, open: 'shell' });
    if (!shell.ok) throw new Error('create failed');
    expect(infos.get(shell.value.sessionIds[0]!)?.kind).toBe('shell');
    const agent = await svc.create({ fromSpaceId: p.value.id, name: 'ag', caller: { sessionId: 'x' } });
    if (!agent.ok) throw new Error('create failed');
    expect(infos.get(agent.value.sessionIds[0]!)?.kind).toBe('agent');
  });

  it('renames only the label, assigns tabs, and keeps a project that still has Spaces', async () => {
    const { svc, cwd } = setup();
    const p = await svc.ensureProject(cwd);
    if (!p.ok) throw new Error('no project');
    const w = await svc.create({ fromSpaceId: p.value.id, open: 'shell' });
    if (!w.ok) throw new Error('create failed');
    const r = svc.rename(w.value.id, '  my task ');
    expect(r).toMatchObject({ ok: true, value: { name: 'my task', branch: w.value.branch, customName: true } });
    svc.assignSession('tab-9', w.value.id);
    expect(svc.spaceOfSession('tab-9')?.id).toBe(w.value.id);
    expect((await svc.closeProject(p.value.id)).ok).toBe(false);
    expect((await svc.remove(w.value.id, true)).ok).toBe(true);
    expect((await svc.closeProject(p.value.id)).ok).toBe(true);
    expect(svc.list()).toHaveLength(0);
  });

  it('gives each worktree the smallest free slot and its tabs a port of their own', async () => {
    const { svc, cwd } = setup();
    const p = await svc.ensureProject(cwd);
    if (!p.ok) throw new Error('no project');
    const a = await svc.create({ fromSpaceId: p.value.id, open: 'shell' });
    const b = await svc.create({ fromSpaceId: p.value.id, open: 'shell' });
    if (!a.ok || !b.ok) throw new Error('create failed');
    expect([a.value.slot, b.value.slot]).toEqual([1, 2]);
    expect(svc.envFor(b.value.id)).toEqual({ ARCTRI_SPACE: b.value.name, ARCTRI_SPACE_SLOT: '2', PORT: '3020' });
    expect(svc.envFor(p.value.id)).toEqual({ ARCTRI_SPACE: 'proj' });
    expect((await svc.remove(a.value.id, true)).ok).toBe(true);
    const c = await svc.create({ fromSpaceId: p.value.id, open: 'shell' });
    expect(c.ok && c.value.slot).toBe(1);
  });

  it('opens another agent beside the caller in the same Space, and counts it towards the ceiling', async () => {
    const { svc, cwd, infos } = setup(1);
    const p = await svc.ensureProject(cwd);
    if (!p.ok) throw new Error('no project');
    svc.assignSession('me', p.value.id);
    infos.set('me', { id: 'me', kind: 'agent', state: 'running' } as SessionInfo);
    const r = await svc.openAgentHere({ caller: { sessionId: 'me' }, cwd, prompt: 'review it' });
    expect(r.ok).toBe(true);
    if (r.ok) expect(svc.spaceOfSession(r.value.sessionId)?.id).toBe(p.value.id);
    const again = await svc.openAgentHere({ caller: { sessionId: 'me' }, cwd, prompt: 'more' });
    expect(again).toMatchObject({ ok: false });
    expect((again as { error: string }).error).toMatch(/Limit reached/);
  });

  it('asks the Space\'s own agent to merge when there is a conflict, or starts one when none is running', async () => {
    const { svc, cwd, dir, written, status, infos } = setup();
    const p = await svc.ensureProject(cwd);
    if (!p.ok) throw new Error('no project');
    const w = await svc.create({ fromSpaceId: p.value.id, open: 'shell' });
    if (!w.ok) throw new Error('create failed');
    // a conflict is what needs an agent: the worktree and main change the same line
    commitFile(w.value.path.path, 'a.txt', 'from the worktree\n');
    commitFile(dir, 'a.txt', 'from main\n');
    // no agent yet: one is started with the merge instructions
    const first = await svc.requestMerge(w.value.id);
    expect(first).toMatchObject({ ok: true, value: { opened: true } });
    const agentTab = svc.get(w.value.id)!.sessionIds.find((id) => infos.get(id)?.kind === 'agent')!;
    status.set(agentTab, 'ready');
    svc.onStatus(agentTab);
    expect(written.some((x) => x.id === agentTab && x.data.includes('space_merge'))).toBe(true);
    // an agent is there: it gets the instructions, no second one starts
    const before = svc.get(w.value.id)!.sessionIds.length;
    const second = await svc.requestMerge(w.value.id);
    expect(second).toMatchObject({ ok: true, value: { opened: false } });
    expect(svc.get(w.value.id)!.sessionIds.length).toBe(before);
  });

  it('merges and removes a worktree by itself on the Merge button, saving what was not committed', async () => {
    const { svc, cwd, dir } = setup();
    const p = await svc.ensureProject(cwd);
    if (!p.ok) throw new Error('no project');
    const w = await svc.create({ fromSpaceId: p.value.id, open: 'shell' });
    if (!w.ok) throw new Error('create failed');
    writeFileSync(join(w.value.path.path, 'new.txt'), 'hello\n');
    commitFile(dir, 'b.txt', 'main moved\n');
    expect(await svc.requestMerge(w.value.id)).toMatchObject({ ok: true, value: { merged: true, opened: false } });
    expect(svc.get(w.value.id)).toBeUndefined();
    expect(readFileSync(join(dir, 'new.txt'), 'utf8')).toBe('hello\n');
    expect(existsSync(w.value.path.path)).toBe(false);
    expect(git(dir, 'branch', '--list', w.value.branch).trim()).toBe('');
  });

  it('touches nothing when the base branch has uncommitted work', async () => {
    const { svc, cwd, dir } = setup();
    const p = await svc.ensureProject(cwd);
    if (!p.ok) throw new Error('no project');
    const w = await svc.create({ fromSpaceId: p.value.id, open: 'shell' });
    if (!w.ok) throw new Error('create failed');
    writeFileSync(join(w.value.path.path, 'new.txt'), 'hello\n');
    writeFileSync(join(dir, 'a.txt'), 'edited, not committed\n');
    const r = await svc.requestMerge(w.value.id);
    expect(r).toMatchObject({ ok: false });
    expect(svc.get(w.value.id)).toBeDefined();
    expect(git(w.value.path.path, 'status', '--porcelain')).toContain('new.txt'); // not committed on the way
  });

  describe('when its agent finishes', { timeout: 20_000 }, () => {
    const agentSpace = async (auto: boolean) => {
      const t = setup(8, auto);
      const a = await t.svc.create({ cwd: t.cwd, name: 'task', prompt: 'go', caller: { sessionId: 'boss' } });
      if (!a.ok) throw new Error('create failed');
      const tab = a.value.sessionIds[0]!;
      writeFileSync(join(a.value.path.path, 'done.txt'), 'x\n');
      return { ...t, a: a.value, tab };
    };
    /**
     * Call before the first onStatus. `settled()` returns once every auto-merge that was going to happen has finished:
     * the merge runs git asynchronously after the timer, so no fixed sleep is long enough on a busy machine.
     */
    const watchAutoMerge = (svc: SpaceService) => {
      const inner = svc as unknown as { autoMerge(id: string, sessionId: string): Promise<void>; autoMergeTimers: Map<string, unknown> };
      const spy = vi.spyOn(inner, 'autoMerge');
      const settled = async () => {
        // outlasts autoMergeWaitMs (30): timers fire in order, so one that was dropped from the map but never cleared has fired too
        await new Promise((r) => setTimeout(r, 100));
        await vi.waitFor(() => expect(inner.autoMergeTimers.size).toBe(0), { timeout: 10_000 });
        await Promise.all(spy.mock.results.map((r) => r.value));
      };
      return { spy, settled };
    };

    it('merges and removes the worktree an agent opened', async () => {
      const { svc, status, tab, a, dir } = await agentSpace(true);
      const { settled } = watchAutoMerge(svc);
      status.set(tab, 'working');
      svc.onStatus(tab);
      status.set(tab, 'finished');
      svc.onStatus(tab);
      await settled();
      expect(svc.get(a.id)).toBeUndefined();
      expect(readFileSync(join(dir, 'done.txt'), 'utf8')).toBe('x\n');
    });

    it('does nothing when the agent starts again, when the setting is off, or when there is nothing to merge', async () => {
      const again = await agentSpace(true);
      const restarted = watchAutoMerge(again.svc);
      again.status.set(again.tab, 'working');
      again.svc.onStatus(again.tab);
      again.status.set(again.tab, 'finished');
      again.svc.onStatus(again.tab);
      again.status.set(again.tab, 'working');
      again.svc.onStatus(again.tab);
      await restarted.settled();
      expect(restarted.spy).not.toHaveBeenCalled(); // the wait was cancelled, not merely turned down when it ran out
      expect(again.svc.get(again.a.id)).toBeDefined();

      const off = await agentSpace(false);
      const disabled = watchAutoMerge(off.svc);
      off.status.set(off.tab, 'working');
      off.svc.onStatus(off.tab);
      off.status.set(off.tab, 'finished');
      off.svc.onStatus(off.tab);
      await disabled.settled();
      expect(off.svc.get(off.a.id)).toBeDefined();

      const empty = setup(8, true);
      const e = await empty.svc.create({ cwd: empty.cwd, name: 'empty', prompt: 'go', caller: { sessionId: 'boss' } });
      if (!e.ok) throw new Error('create failed');
      const nothing = watchAutoMerge(empty.svc);
      empty.status.set(e.value.sessionIds[0]!, 'working');
      empty.svc.onStatus(e.value.sessionIds[0]!);
      empty.status.set(e.value.sessionIds[0]!, 'finished');
      empty.svc.onStatus(e.value.sessionIds[0]!);
      await nothing.settled();
      expect(nothing.spy).toHaveBeenCalledOnce(); // it did look, and found nothing to merge
      expect(empty.svc.get(e.value.id)).toBeDefined();
    });

    it('tells the person, once, when it cannot merge', async () => {
      const { svc, status, tab, a, dir, alerts } = await agentSpace(true);
      writeFileSync(join(dir, 'a.txt'), 'uncommitted on main\n');
      const { settled } = watchAutoMerge(svc);
      status.set(tab, 'working');
      svc.onStatus(tab);
      status.set(tab, 'finished');
      svc.onStatus(tab);
      await settled();
      expect(svc.get(a.id)).toBeDefined();
      expect(alerts).toHaveLength(1);
      status.set(tab, 'finished');
      svc.onStatus(tab);
      await settled();
      expect(alerts).toHaveLength(1); // not again until the agent works again
    });
  });

  it('lets the agent working in a Space merge its own work but not a sibling\'s', async () => {
    const { svc, cwd, infos } = setup();
    const p = await svc.ensureProject(cwd);
    if (!p.ok) throw new Error('no project');
    const a = await svc.create({ fromSpaceId: p.value.id, open: 'shell' });
    const b = await svc.create({ fromSpaceId: p.value.id, open: 'shell' });
    if (!a.ok || !b.ok) throw new Error('create failed');
    commitFile(a.value.path.path, 'a.txt', 'from a\n');
    const tab = a.value.sessionIds[0]!;
    infos.set(tab, { id: tab, kind: 'agent', state: 'running' } as SessionInfo);
    expect(await svc.merge(b.value.id, { sessionId: tab })).toMatchObject({ ok: false });
    const mine = await svc.merge(a.value.id, { sessionId: tab });
    expect(mine.ok).toBe(true);
    expect(svc.get(a.value.id)?.state).toBe('merged'); // removed a few seconds later, after the agent has its answer
  });

  describe('agents started beside the caller', () => {
    async function withCaller() {
      const t = setup();
      const p = await t.svc.ensureProject(t.cwd);
      if (!p.ok) throw new Error('no project');
      t.svc.assignSession('me', p.value.id);
      t.infos.set('me', { id: 'me', kind: 'agent', state: 'running', title: 'me' } as SessionInfo);
      return { ...t, project: p.value };
    }
    const spawn = async (t: Awaited<ReturnType<typeof withCaller>>, extra: { direction?: 'right' | 'down' } = {}) => {
      const r = await t.svc.openAgentHere({ caller: { sessionId: 'me' }, cwd: t.cwd, prompt: 'review it', ...extra });
      if (!r.ok) throw new Error(r.error);
      return r.value.sessionId;
    };

    it('asks for a pane beside the caller, to the right or below', async () => {
      const t = await withCaller();
      await spawn(t);
      await spawn(t, { direction: 'down' });
      expect(t.created.map((c) => c.placement)).toEqual([{ beside: 'me', edge: 'right' }, { beside: 'me', edge: 'bottom' }]);
    });

    it('does not let a started agent start agents', async () => {
      const t = await withCaller();
      const child = await spawn(t);
      const r = await t.svc.openAgentHere({ caller: { sessionId: child }, cwd: t.cwd, prompt: 'x' });
      expect(r).toMatchObject({ ok: false });
    });

    it('lists the agents of the workspace and who started them', async () => {
      const t = await withCaller();
      const child = await spawn(t);
      t.status.set(child, 'working');
      const list = t.svc.listAgents({ sessionId: 'me' });
      expect(list.find((x) => x.id === child)).toMatchObject({ mine: true, state: 'working', you: false });
      expect(list.find((x) => x.id === 'me')).toMatchObject({ you: true, mine: false });
    });

    it('lets only the starter send to or close an agent', async () => {
      const t = await withCaller();
      const child = await spawn(t);
      t.svc.assignSession('other', t.project.id);
      t.infos.set('other', { id: 'other', kind: 'agent', state: 'running', title: 'o' } as SessionInfo);
      expect(t.svc.sendToAgent({ sessionId: 'other' }, child, 'hi')).toMatchObject({ ok: false });
      expect((await t.svc.closeAgent({ sessionId: 'other' }, child)).ok).toBe(false);
      expect(t.svc.sendToAgent({ sessionId: 'me' }, child, 'more')).toMatchObject({ ok: true });
      // anyone in the workspace may read it, nobody outside
      expect(await t.svc.readAgent({ sessionId: 'other' }, child, 40)).toEqual({ ok: true, value: `screen:${child}:40` });
      expect(await t.svc.readAgent({ sessionId: 'stranger' }, child, 40)).toMatchObject({ ok: false });
      expect((await t.svc.closeAgent({ sessionId: 'me' }, child)).ok).toBe(true);
      expect(t.infos.has(child)).toBe(false);
    });

    it('a wait does not end while the task is still queued or not yet started, then ends when the agent stops', async () => {
      const t = await withCaller();
      const child = await spawn(t);
      let result: unknown;
      void t.svc.waitAgent({ sessionId: 'me' }, child, 'stopped', 5000).then((r) => (result = r));
      await Promise.resolve();
      t.status.set(child, 'ready'); // the agent is up: the task is typed in, but it has not begun
      t.svc.onStatus(child);
      await Promise.resolve();
      expect(result).toBeUndefined();
      t.status.set(child, 'working');
      t.svc.onStatus(child);
      expect(result).toBeUndefined();
      t.status.set(child, 'finished');
      t.svc.onStatus(child);
      await Promise.resolve();
      expect(result).toEqual({ ok: true, value: { state: 'finished', timedOut: false } });
    });

    it('a wait on an idle agent answers at once, and ends when the agent ends or the time is up', async () => {
      const t = await withCaller();
      t.infos.set('peer', { id: 'peer', kind: 'agent', state: 'running', title: 'p' } as SessionInfo);
      t.svc.assignSession('peer', t.project.id);
      t.status.set('peer', 'waiting');
      expect(await t.svc.waitAgent({ sessionId: 'me' }, 'peer', 'stopped', 5000)).toEqual({ ok: true, value: { state: 'waiting', timedOut: false } });
      t.status.set('peer', 'working');
      const gone = t.svc.waitAgent({ sessionId: 'me' }, 'peer', 'done', 5000);
      t.infos.delete('peer');
      t.svc.sessionClosed('peer');
      expect(await gone).toEqual({ ok: true, value: { state: 'exited', timedOut: false } });

      vi.useFakeTimers();
      try {
        t.infos.set('slow', { id: 'slow', kind: 'agent', state: 'running', title: 's' } as SessionInfo);
        t.svc.assignSession('slow', t.project.id);
        t.status.set('slow', 'working');
        const p = t.svc.waitAgent({ sessionId: 'me' }, 'slow', 'done', 2000);
        await vi.advanceTimersByTimeAsync(2100);
        expect(await p).toEqual({ ok: true, value: { state: 'working', timedOut: true } });
      } finally {
        vi.useRealTimers();
      }
    });
  });

  describe('worktrees by branch name, and opening checkouts that exist', () => {
    it('makes a new branch from the one chosen, or checks out one that exists, and refuses a bad name', async () => {
      const { svc, cwd, dir } = setup();
      const p = await svc.ensureProject(cwd);
      if (!p.ok) throw new Error('no project');
      const fresh = await svc.create({ fromSpaceId: p.value.id, open: 'shell', branch: 'feature/login' });
      expect(fresh).toMatchObject({ ok: true, value: { branch: 'feature/login', name: 'feature-login', baseBranch: 'main' } });
      git(dir, 'branch', 'old-work');
      const existing = await svc.create({ fromSpaceId: p.value.id, open: 'shell', branch: 'old-work' });
      expect(existing).toMatchObject({ ok: true, value: { branch: 'old-work' } });
      expect(await svc.create({ fromSpaceId: p.value.id, open: 'shell', branch: 'bad name' })).toMatchObject({ ok: false });
      expect(await svc.create({ fromSpaceId: p.value.id, open: 'shell', branch: 'feature/login' })).toMatchObject({ ok: false }); // already checked out
    });

    it('closing keeps the folder and the branch, and Open worktree brings the same checkout back', async () => {
      const { svc, cwd } = setup();
      const p = await svc.ensureProject(cwd);
      if (!p.ok) throw new Error('no project');
      const w = await svc.create({ fromSpaceId: p.value.id, open: 'shell', branch: 'keep-me' });
      if (!w.ok) throw new Error('create failed');
      commitFile(w.value.path.path, 'k.txt', 'k\n');
      expect((await svc.closeSpace(w.value.id)).ok).toBe(true);
      expect(svc.get(w.value.id)).toBeUndefined();

      const list = await svc.listCheckouts(p.value.id);
      if (!list.ok) throw new Error('list failed');
      expect(list.value.map((c) => [c.branch, c.isMain, c.open])).toEqual([['main', true, true], ['keep-me', false, false]]);
      const back = await svc.openCheckout(p.value.id, list.value[1]!.path);
      expect(back).toMatchObject({ ok: true, value: { kind: 'worktree', branch: 'keep-me', parentId: p.value.id } });
      // opening again does not make a second one
      if (back.ok) expect(await svc.openCheckout(p.value.id, list.value[1]!.path)).toMatchObject({ ok: true, value: { id: back.value.id } });
      expect(svc.list().filter((x) => x.branch === 'keep-me')).toHaveLength(1);
      expect(await svc.openCheckout(p.value.id, '/not/a/checkout')).toMatchObject({ ok: false });
    });
  });

  describe('worktrees that belong to stili', () => {
    async function opened(name?: string) {
      const t = setup(8, false, 'npm install');
      const p = await t.svc.ensureProject(t.cwd);
      if (!p.ok) throw new Error('no project');
      const folder = join(t.dir, '.stili', 'worktrees', 'abc');
      git(t.dir, 'worktree', 'add', '-q', '-b', 'stili/abc', folder);
      const w = await t.svc.openCheckout(p.value.id, folder, name);
      if (!w.ok) throw new Error(w.error);
      return { ...t, project: p.value, space: w.value, folder };
    }

    it('opens one under its project, with the name it was given', async () => {
      const { svc, cwd, space, project } = await opened('  ARC-1 Fix the login page ');
      expect(space).toMatchObject({ kind: 'worktree', name: 'ARC-1 Fix the login page', branch: 'stili/abc', parentId: project.id });
      // it lies inside the project's folder, and the deeper one wins
      expect(svc.spaceForCwd(space.path)?.id).toBe(space.id);
      expect(svc.spaceForCwd(cwd)?.id).toBe(project.id);
    });

    it('cuts a long name, numbers a taken one, and falls back to the folder name', async () => {
      expect((await opened('x'.repeat(100))).space.name).toBe('x'.repeat(60));
      expect((await opened('proj')).space.name).toBe('proj 2');
      expect((await opened()).space.name).toBe('abc');
    });

    it('refuses to merge, ask for a merge, open a PR or delete it, and leaves folder and branch', async () => {
      const { svc, dir, space, folder, written } = await opened();
      const message = 'This worktree belongs to stili. Merge or close its card on the stili board.';
      expect(await svc.merge(space.id)).toEqual({ ok: false, reason: 'git', message });
      expect(await svc.requestMerge(space.id)).toEqual({ ok: false, error: message });
      expect(await svc.openPr(space.id)).toEqual({ ok: false, error: message });
      expect(await svc.remove(space.id, true)).toEqual({ ok: false, error: message });
      expect(written).toHaveLength(0);
      expect(svc.get(space.id)).toBeDefined();
      expect(existsSync(folder)).toBe(true);
      expect(git(dir, 'branch', '--list', 'stili/abc')).toContain('stili/abc');
      // taking it off the rail is still possible
      expect((await svc.closeSpace(space.id)).ok).toBe(true);
      expect(existsSync(folder)).toBe(true);
    });

    it('does not type the setup command into it', async () => {
      vi.useFakeTimers({ toFake: ['setTimeout'] });
      try {
        const stili = await opened();
        await vi.advanceTimersByTimeAsync(5000);
        expect(stili.written).toHaveLength(0);
        // the same settings do type it into a worktree of Arctri's own
        const own = await stili.svc.create({ fromSpaceId: stili.project.id, open: 'shell' });
        expect(own.ok).toBe(true);
        await vi.advanceTimersByTimeAsync(5000);
        expect(stili.written.map((x) => x.data)).toEqual(['npm install\r']);
      } finally {
        vi.useRealTimers();
      }
    });
  });

  describe('the same folder as more than one workspace', () => {
    it('names the copies "x", "x 2", "x 3"', () => {
      expect(dupName('proj', new Set())).toBe('proj');
      expect(dupName('proj', new Set(['proj']))).toBe('proj 2');
      expect(dupName('proj', new Set(['proj', 'proj 2']))).toBe('proj 3');
    });

    it('adds a second workspace at a folder that already is one, and closing one leaves the other', async () => {
      const { svc, cwd } = setup();
      const a = await svc.ensureProject(cwd);
      const b = await svc.addWorkspace(cwd);
      const c = await svc.duplicate(a.ok ? a.value.id : '');
      if (!a.ok || !b.ok || !c.ok) throw new Error('no workspace');
      expect([a.value.name, b.value.name, c.value.name]).toEqual(['proj', 'proj 2', 'proj 3']);
      expect(new Set([a.value.id, b.value.id, c.value.id]).size).toBe(3);
      expect(b.value.path.path).toBe(a.value.path.path);
      expect((await svc.closeSpace(b.value.id)).ok).toBe(true);
      expect(svc.list().map((x) => x.name)).toEqual(['proj', 'proj 3']);
    });

    it('makes worktrees from either copy without clashing names or slots', async () => {
      const { svc, cwd } = setup();
      const a = await svc.ensureProject(cwd);
      const b = await svc.addWorkspace(cwd);
      if (!a.ok || !b.ok) throw new Error('no workspace');
      const w1 = await svc.create({ fromSpaceId: a.value.id, open: 'shell', branch: 'one' });
      const w2 = await svc.create({ fromSpaceId: b.value.id, open: 'shell', branch: 'two' });
      if (!w1.ok || !w2.ok) throw new Error('create failed');
      expect(w1.value.parentId).toBe(a.value.id);
      expect(w2.value.parentId).toBe(b.value.id);
      expect([w1.value.slot, w2.value.slot]).toEqual([1, 2]);
    });

    it('does not duplicate a worktree', async () => {
      const { svc, cwd } = setup();
      const a = await svc.ensureProject(cwd);
      if (!a.ok) throw new Error('no project');
      const w = await svc.create({ fromSpaceId: a.value.id, open: 'shell' });
      if (!w.ok) throw new Error('create failed');
      expect(await svc.duplicate(w.value.id)).toMatchObject({ ok: false });
    });
  });
});

