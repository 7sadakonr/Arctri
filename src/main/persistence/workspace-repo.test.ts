import { describe, expect, it } from 'vitest';
import { MAX_CLOSED, openUiDb, WorkspaceRepo } from './workspace-repo';

const path = (p: string) => ({ env: 'local' as const, path: p as never });
const make = () => new WorkspaceRepo(openUiDb(':memory:').db);

describe('WorkspaceRepo', () => {
  it('keeps the latest snapshot of each workspace', () => {
    const r = make();
    r.save({ a: '{"n":1}', b: '{"n":2}' });
    r.save({ a: '{"n":3}' });
    expect(r.loadAll()).toEqual({ a: '{"n":3}', b: '{"n":2}' });
  });

  it('forgets workspaces that are gone', () => {
    const r = make();
    r.save({ a: '1', b: '2' });
    r.prune(['b']);
    expect(r.loadAll()).toEqual({ b: '2' });
  });

  it('moves a closed workspace to the closed list, newest first, and hands it back once', () => {
    const r = make();
    r.save({ a: 'A', b: 'B' });
    r.close('a', { name: 'alpha', path: path('/a') }, 1);
    r.close('b', { name: 'beta', path: path('/b') }, 2);
    expect(r.loadAll()).toEqual({});
    expect(r.listClosed().map((c) => c.name)).toEqual(['beta', 'alpha']);
    expect(r.take()?.name).toBe('beta');
    expect(r.take(r.listClosed()[0]!.id)?.json).toBe('A');
    expect(r.take()).toBeUndefined();
  });

  it('closing a workspace that was never saved adds nothing', () => {
    const r = make();
    r.close('x', { name: 'x', path: path('/x') });
    expect(r.listClosed()).toEqual([]);
  });

  it('keeps only the newest ten closed workspaces', () => {
    const r = make();
    for (let i = 0; i < MAX_CLOSED + 3; i++) {
      r.save({ [`s${i}`]: `j${i}` });
      r.close(`s${i}`, { name: `n${i}`, path: path(`/${i}`) }, i + 1);
    }
    const names = r.listClosed().map((c) => c.name);
    expect(names).toHaveLength(MAX_CLOSED);
    expect(names[0]).toBe(`n${MAX_CLOSED + 2}`);
    expect(names).not.toContain('n0');
  });

  it('keeps the command history of each terminal until the terminal is closed', () => {
    const r = make();
    r.saveBlocks({ s1: '[1]', s2: '[2]' });
    r.saveBlocks({ s1: '[1,3]' });
    expect(r.loadBlocks()).toEqual({ s1: '[1,3]', s2: '[2]' });
    r.dropBlocks('s2');
    expect(r.loadBlocks()).toEqual({ s1: '[1,3]' });
    r.pruneBlocks(new Set());
    expect(r.loadBlocks()).toEqual({});
  });
});
