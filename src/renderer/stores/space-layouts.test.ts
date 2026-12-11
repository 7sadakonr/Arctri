import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { Space } from '@shared/types/space';

vi.mock('@/lib/api', () => ({ api: {} }));

const { activeSpaceCwd } = await import('./space-layouts');
const { useSessions } = await import('./sessions');
const { useSpaces } = await import('./spaces');

const at = (path: string) => ({ env: 'local' as const, path: path as never });
const space = { id: 'p', kind: 'project', name: 'p', path: at('/w/p'), sessionIds: [] } as unknown as Space;

describe('the folder a new tab starts in', () => {
  beforeEach(() => {
    useSpaces.setState({ spaces: [space], activeSpaceId: 'p', sessionSpace: { t: 'p', other: 'q' } });
    useSessions.setState({ infos: {}, order: [], activeId: undefined });
  });
  const front = (id: string, path?: string) =>
    useSessions.setState({ activeId: id, infos: { [id]: { id, ...(path ? { cwd: at(path) } : {}) } as never } });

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
