import { describe, expect, it } from 'vitest';
import type { Space } from '@shared/types/space';
import { recentFolders, samePlace } from './recent-folders';

const recent = (path: string, extra: object = {}) => ({ env: 'local' as const, path, openedAt: 1, ...extra });
const space = (path: string, kind: Space['kind'] = 'project') => ({ kind, path: { env: 'local', path } }) as unknown as Space;

describe('recentFolders', () => {
  it('keeps the order, reads paths as ~/…, marks the ones that already are workspaces, and leaves out the home folder', () => {
    const list = recentFolders(
      [recent('/Users/me/code/app'), recent('/Users/me'), recent('/opt/tool'), recent('/Users/me/code/old')],
      [space('/Users/me/code/app'), space('/opt/tool', 'worktree')],
      3
    );
    expect(list.map((r) => [r.name, r.path, r.open])).toEqual([
      ['app', '~/code/app', true],
      ['tool', '/opt/tool', false], // a worktree of that path is not the project itself
      ['old', '~/code/old', false]
    ]);
  });

  it('stops at the limit', () => {
    expect(recentFolders([recent('/a/1'), recent('/a/2'), recent('/a/3')], [], 2)).toHaveLength(2);
  });

  it('tells places apart by environment and distribution', () => {
    expect(samePlace({ env: 'local', path: '/x' } as never, { env: 'local', path: '/x' } as never)).toBe(true);
    expect(samePlace({ env: 'wsl', distro: 'a', path: '/x' } as never, { env: 'wsl', distro: 'b', path: '/x' } as never)).toBe(false);
    expect(samePlace({ env: 'windows', path: '/x' } as never, { env: 'local', path: '/x' } as never)).toBe(false);
  });
});
