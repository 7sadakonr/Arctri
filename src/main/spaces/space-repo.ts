import type { EnvPath } from '@shared/types/env';
import type { AgentId } from '@shared/types/session';
import type { Space, SpaceState } from '@shared/types/space';
import type { Db } from '../persistence/db';

const toRow = (p: EnvPath) => ({ env: p.env, distro: p.env === 'wsl' ? p.distro : null, path: p.path as string });
const fromRow = (env: unknown, distro: unknown, path: unknown): EnvPath =>
  env === 'windows' ? { env: 'windows', path: path as never } : env === 'wsl' ? { env: 'wsl', distro: distro as string, path: path as never } : { env: 'local', path: path as never };

/** Spaces survive restarts; their worktrees live on disk, so only metadata is stored. */
export class SpaceRepo {
  constructor(private readonly db: Db) {}

  save(s: Space): void {
    const repo = toRow(s.repoRoot);
    const path = toRow(s.path);
    this.db
      .prepare(
        `INSERT OR REPLACE INTO spaces (custom_name, slot, kind, id, repo_env, repo_distro, repo_path, name, branch, base_branch, path, parent_id, created_by, creator_session, agent_id, session_ids, state, error, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`
      )
      .run(s.customName ? 1 : null, s.slot ?? null, s.kind, s.id, repo.env, repo.distro, repo.path, s.name, s.branch, s.baseBranch, path.path, s.parentId ?? null, s.createdBy, s.creatorSessionId ?? null, s.agentId ?? null, JSON.stringify(s.sessionIds), s.state, s.error ?? null, s.createdAt);
  }

  delete(id: string): void {
    this.db.prepare('DELETE FROM spaces WHERE id = ?').run(id);
  }

  setState(id: string, state: SpaceState, error?: string): void {
    this.db.prepare('UPDATE spaces SET state = ?, error = ? WHERE id = ?').run(state, error ?? null, id);
  }

  load(): Space[] {
    const rows = this.db.prepare('SELECT * FROM spaces ORDER BY created_at').all() as Array<Record<string, unknown>>;
    return rows.map((r) => ({
      id: r['id'] as string,
      kind: (r['kind'] as 'project' | 'worktree') ?? 'worktree',
      ...(r['slot'] ? { slot: r['slot'] as number } : {}),
      ...(r['custom_name'] ? { customName: true } : {}),
      repoRoot: fromRow(r['repo_env'], r['repo_distro'], r['repo_path']),
      name: r['name'] as string,
      branch: r['branch'] as string,
      baseBranch: r['base_branch'] as string,
      path: fromRow(r['repo_env'], r['repo_distro'], r['path']),
      ...(r['parent_id'] ? { parentId: r['parent_id'] as string } : {}),
      createdBy: r['created_by'] as 'user' | 'agent',
      ...(r['creator_session'] ? { creatorSessionId: r['creator_session'] as string } : {}),
      ...(r['agent_id'] ? { agentId: r['agent_id'] as AgentId } : {}),
      sessionIds: JSON.parse(r['session_ids'] as string) as string[],
      state: r['state'] as SpaceState,
      ...(r['error'] ? { error: r['error'] as string } : {}),
      createdAt: r['created_at'] as number
    }));
  }
}
