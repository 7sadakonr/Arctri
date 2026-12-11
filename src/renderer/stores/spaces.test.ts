import { beforeEach, describe, expect, it } from 'vitest';
import type { SessionInfo } from '@shared/types/session';
import type { Space } from '@shared/types/space';
import { lastSpaceId, placeSession, SPACE_COLORS, spaceColors, spaceForCwd, spaceLabel, uniqueNames, useSpaces } from './spaces';

const sp = (id: string, path: string, over: Partial<Space> = {}) =>
  ({ id, kind: 'project', name: id, path: { env: 'local', path }, repoRoot: { env: 'local', path }, sessionIds: [], ...over }) as unknown as Space;
const cwd = (path: string) => ({ env: 'local', path }) as never;

describe('Space placement', () => {
  beforeEach(() => useSpaces.setState({ spaces: [], activeSpaceId: undefined, sessionSpace: {}, layouts: {} }));

  it('finds the deepest Space holding a folder, and never a sibling with a longer name', () => {
    const list = [sp('p', '/w/proj'), sp('w', '/w/proj.worktrees/a', { kind: 'worktree' }), sp('q', '/w/proj2')];
    expect(spaceForCwd(list, cwd('/w/proj/src'))?.id).toBe('p');
    expect(spaceForCwd(list, cwd('/w/proj.worktrees/a/src'))?.id).toBe('w');
    expect(spaceForCwd(list, cwd('/w/proj2'))?.id).toBe('q');
    expect(spaceForCwd(list, cwd('/elsewhere'))).toBeUndefined();
    expect(spaceForCwd(list, { env: 'wsl', distro: 'u', path: '/w/proj' } as never)).toBeUndefined();
  });

  it('places a tab by what was claimed, then by Space membership, then folder, then the Space in front', () => {
    useSpaces.setState({ spaces: [sp('p', '/w/p'), sp('q', '/w/q', { sessionIds: ['m'] })], activeSpaceId: 'p' });
    const tab = (id: string, path?: string) => ({ id, ...(path ? { cwd: cwd(path) } : {}) }) as SessionInfo;
    useSpaces.getState().assign('c', 'q');
    expect(placeSession(tab('c', '/w/p'))).toBe('q');
    expect(placeSession(tab('m'))).toBe('q');
    expect(placeSession(tab('f', '/w/q/x'))).toBe('q');
    expect(placeSession(tab('z', '/nowhere'))).toBe('p');
  });

  it('keeps each workspace\'s own panel settings and works without browser storage', () => {
    useSpaces.setState({ ui: {} });
    useSpaces.getState().setSpaceUi('a', { sidebarOpen: false });
    useSpaces.getState().setSpaceUi('a', { sidebarView: 'branches' });
    useSpaces.getState().setSpaceUi('b', { sidebarOpen: true });
    expect(useSpaces.getState().ui).toEqual({ a: { sidebarOpen: false, sidebarView: 'branches' }, b: { sidebarOpen: true } });
    // no localStorage in this environment: nothing throws and nothing is remembered
    expect(() => useSpaces.getState().setActive('a')).not.toThrow();
    expect(lastSpaceId()).toBeUndefined();
  });

  it('shows the folder the tab is in now, but keeps a name the person typed and the name of a worktree', () => {
    const project = sp('p', '/w/proj', { name: 'proj', branch: 'main' });
    const here = { cwd: cwd('/w/proj/src/app'), branch: 'feat' };
    expect(spaceLabel(project, here)).toEqual({ name: 'app', path: '/w/proj/src/app', branch: 'feat' });
    expect(spaceLabel(project, { cwd: cwd('/w/proj/') })).toEqual({ name: 'proj', path: '/w/proj/', branch: 'main' });
    expect(spaceLabel(project)).toEqual({ name: 'proj', path: '/w/proj', branch: 'main' });
    expect(spaceLabel({ ...project, customName: true, name: 'My app' }, here).name).toBe('My app');
    expect(spaceLabel({ ...project, customName: true, name: 'My app' }, here).path).toBe('/w/proj/src/app');
    expect(spaceLabel({ ...project, kind: 'worktree', name: 'feature-x' }, here).name).toBe('feature-x');
    expect(spaceLabel(project, { cwd: { env: 'windows', path: 'C:\\code\\proj\\src' } as never }).name).toBe('src');
  });

  it('remembers where each workspace is, and ignores the same place again', () => {
    useSpaces.setState({ where: {} });
    useSpaces.getState().setWhere('a', { cwd: cwd('/x'), branch: 'main' });
    const first = useSpaces.getState().where;
    useSpaces.getState().setWhere('a', { cwd: cwd('/x'), branch: 'main' });
    expect(useSpaces.getState().where).toBe(first);
    useSpaces.getState().setWhere('a', { cwd: cwd('/x/y'), branch: 'main' });
    expect(useSpaces.getState().where['a']!.cwd.path).toBe('/x/y');
  });

  it('numbers workspaces that would read the same, oldest first, and leaves the rest alone', () => {
    const a = sp('a', '/w/proj', { name: 'proj', createdAt: 1 });
    const b = sp('b', '/w/proj', { name: 'proj 2', createdAt: 2 });
    const c = sp('c', '/w/proj', { name: 'proj', createdAt: 3 });
    const d = sp('d', '/w/other', { name: 'other', createdAt: 4 });
    const names = uniqueNames([d, c, b, a], {});
    expect([a, b, c, d].map((x) => names.get(x.id))).toEqual(['proj', 'proj 2', 'proj 3', 'other']);
    // the folder a tab is in counts too: two workspaces whose tabs are in `src` read "src", "src 2"
    const w = { cwd: cwd('/w/proj/src') };
    const both = uniqueNames([sp('x', '/w/a', { name: 'a', createdAt: 1 }), sp('y', '/w/b', { name: 'b', createdAt: 2 })], { x: w, y: w });
    expect([...both.values()]).toEqual(['src', 'src 2']);
  });
});


describe('workspace colours', () => {
  const many = (n: number) => Array.from({ length: n }, (_, i) => sp(`s${i}`, `/w/folder-${i}`, { createdAt: i }));

  it('gives every workspace a colour of its own until the palette runs out', () => {
    const colors = spaceColors(many(SPACE_COLORS));
    expect(new Set(colors.values()).size).toBe(SPACE_COLORS);
    for (const c of colors.values()) expect(c >= 1 && c <= SPACE_COLORS).toBe(true);
    expect(spaceColors(many(SPACE_COLORS + 3)).size).toBe(SPACE_COLORS + 3);
  });

  it('keeps a folder\'s colour whatever the ids, the order of the list or newer workspaces', () => {
    const list = many(4);
    const before = spaceColors(list);
    const after = spaceColors([...many(6)].reverse());
    for (const s of list) expect(after.get(s.id)).toBe(before.get(s.id));
    expect(spaceColors([sp('new-id', '/w/folder-0', { createdAt: 0 })]).get('new-id')).toBe(before.get('s0'));
  });

  it('tells the same folder opened twice apart', () => {
    const colors = spaceColors([sp('a', '/w/x', { createdAt: 1 }), sp('b', '/w/x', { createdAt: 2 })]);
    expect(colors.get('a')).not.toBe(colors.get('b'));
  });
});
