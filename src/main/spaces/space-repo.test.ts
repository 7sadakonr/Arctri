import { describe, expect, it } from 'vitest';
import type { Space } from '@shared/types/space';
import { openDb } from '../persistence/db';
import { SpaceRepo } from './space-repo';

const space = (over: Partial<Space> = {}): Space => ({
  id: 'a', kind: 'project', repoRoot: { env: 'local', path: '/w/p' as never }, name: 'p', branch: 'main', baseBranch: '', path: { env: 'local', path: '/w/p' as never },
  createdBy: 'user', sessionIds: [], state: 'ready', createdAt: 1, ...over
});

describe('SpaceRepo', () => {
  it('keeps what makes a workspace what it is, including a name the person typed and its slot', () => {
    const { db } = openDb(':memory:');
    const repo = new SpaceRepo(db);
    repo.save(space());
    repo.save(space({ id: 'b', name: 'My app', customName: true, kind: 'worktree', slot: 2, parentId: 'a' }));
    const [a, b] = repo.load();
    expect(a).not.toHaveProperty('customName');
    expect(b).toMatchObject({ id: 'b', name: 'My app', customName: true, slot: 2, parentId: 'a', kind: 'worktree' });
  });
});
