import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { Space } from '@shared/types/space';

vi.mock('@/lib/api', () => ({ api: {} }));

const { activeSpaceCwd, switchSpace } = await import('./space-layouts');
const { useLayout } = await import('./layout');
const { emptyLayout, sessionKey } = await import('@/features/layout/model');
const { useSessions } = await import('./sessions');
const { useSpaces } = await import('./spaces');

const at = (path: string) => ({ env: 'local' as const, path: path as never });
const space = { id: 'p', kind: 'project', name: 'p', path: at('/w/p'), sessionIds: [] } as unknown as Space;

describe('the folder a new tab starts in', () => {
  beforeEach(() => {
    useSpaces.setState({ spaces: [space], activeSpaceId: 'p', sessionSpace: { t: 'p', other: 'q' } });
    useSessions.setState({ infos: {}, order: [], activeId: undefined });
  });
  // the session is known first, then put in front: a session that merely appears would be placed in a workspace by the layout sync
  const front = (id: string, path?: string) => {
    useSessions.setState({ infos: { [id]: { id, ...(path ? { cwd: at(path) } : {}) } as never } });
    useSessions.setState({ order: [id], activeId: id });
  };

  it('follows the tab in front after a cd, even out of the workspace folder', () => {
    front('t', '/w/p/cloned-repo');
    expect(activeSpaceCwd()).toEqual(at('/w/p/cloned-repo'));
    front('t', '/elsewhere');
    expect(activeSpaceCwd()).toEqual(at('/elsewhere'));
  });

  it('is the workspace folder when no tab is in front or it has no folder yet', () => {
    expect(activeSpaceCwd()).toEqual(at('/w/p'));
    front('t');
    expect(activeSpaceCwd()).toEqual(at('/w/p'));
  });

  it('ignores a tab of another workspace', () => {
    front('other', '/w/q');
    // bringing such a tab forward normally switches workspaces; this is the moment where the two disagree
    useSpaces.setState({ activeSpaceId: 'p' });
    expect(activeSpaceCwd()).toEqual(at('/w/p'));
  });
});

describe('a session whose tab is missing from its workspace', () => {
  const sess = (id: string) => ({ id, kind: 'agent', cwd: at('/w/p') }) as never;
  beforeEach(() => {
    useSpaces.setState({ spaces: [space], activeSpaceId: 'p', sessionSpace: { a: 'p', b: 'q' }, layouts: {} });
    useSessions.setState({ infos: { a: sess('a'), b: sess('b') }, order: ['a', 'b'], activeId: undefined });
    useLayout.setState({ ...emptyLayout() });
  });

  it('gets a tab when its workspace is brought to the front', () => {
    useSpaces.setState({ activeSpaceId: 'q' });
    switchSpace('p');
    expect(useLayout.getState().tabs[sessionKey('a')]).toBeDefined();
  });

  it('gets a tab and the focus when asked for by id in the workspace already in front', () => {
    switchSpace('p', 'a');
    expect(useLayout.getState().tabs[sessionKey('a')]).toBeDefined();
    expect(useSessions.getState().activeId).toBe('a');
  });

  it('does not pull in the tabs of another workspace, nor open a second tab for one it has', () => {
    switchSpace('p', 'a');
    switchSpace('p', 'a');
    const keys = Object.keys(useLayout.getState().tabs);
    expect(keys).toEqual([sessionKey('a')]);
  });
});
