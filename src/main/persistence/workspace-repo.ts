import type { EnvPath } from '@shared/types/env';
import { openDb, type Db } from './db';

/** `ui.db`: what the window shows (layouts, closed workspaces). Kept apart from `arctri.db`, which the background process will own. */
export const UI_MIGRATIONS: string[] = [
  `CREATE TABLE workspace_snapshots (
     space_id TEXT PRIMARY KEY,
     json TEXT NOT NULL,
     updated_at INTEGER NOT NULL
   );
   CREATE TABLE closed_workspaces (
     id INTEGER PRIMARY KEY AUTOINCREMENT,
     name TEXT NOT NULL,
     path_json TEXT NOT NULL,
     json TEXT NOT NULL,
     closed_at INTEGER NOT NULL
   );`,
  `CREATE TABLE session_blocks (
     session_id TEXT PRIMARY KEY,
     json TEXT NOT NULL,
     updated_at INTEGER NOT NULL
   );`
];

export const MAX_CLOSED = 10;

export interface ClosedWorkspace {
  id: number;
  name: string;
  path: EnvPath;
  /** The snapshot, as the page wrote it (a JSON string the page parses). */
  json: string;
  closedAt: number;
}

export function openUiDb(file: string): { db: Db; recovered: boolean } {
  return openDb(file, UI_MIGRATIONS);
}

/** Snapshots are opaque text here: the page owns their shape. */
export class WorkspaceRepo {
  constructor(private readonly db: Db) {}

  save(snapshots: Record<string, string>, now = Date.now()): void {
    const up = this.db.prepare(
      `INSERT INTO workspace_snapshots (space_id, json, updated_at) VALUES (?, ?, ?)
       ON CONFLICT(space_id) DO UPDATE SET json = excluded.json, updated_at = excluded.updated_at`
    );
    this.db.transaction(() => {
      for (const [spaceId, json] of Object.entries(snapshots)) up.run(spaceId, json, now);
    })();
  }

  loadAll(): Record<string, string> {
    const rows = this.db.prepare('SELECT space_id, json FROM workspace_snapshots').all() as Array<{ space_id: string; json: string }>;
    return Object.fromEntries(rows.map((r) => [r.space_id, r.json]));
  }

  /** Forgets the snapshots of workspaces that no longer exist. */
  prune(keep: string[]): void {
    const all = this.db.prepare('SELECT space_id FROM workspace_snapshots').all() as Array<{ space_id: string }>;
    const del = this.db.prepare('DELETE FROM workspace_snapshots WHERE space_id = ?');
    this.db.transaction(() => {
      for (const r of all) if (!keep.includes(r.space_id)) del.run(r.space_id);
    })();
  }

  /** A workspace the person closed: its last snapshot moves to the closed list (newest 10 kept). */
  close(spaceId: string, meta: { name: string; path: EnvPath }, now = Date.now()): void {
    const row = this.db.prepare('SELECT json FROM workspace_snapshots WHERE space_id = ?').get(spaceId) as { json: string } | undefined;
    this.db.transaction(() => {
      this.db.prepare('DELETE FROM workspace_snapshots WHERE space_id = ?').run(spaceId);
      if (!row) return;
      this.db.prepare('INSERT INTO closed_workspaces (name, path_json, json, closed_at) VALUES (?, ?, ?, ?)').run(meta.name, JSON.stringify(meta.path), row.json, now);
      this.db.prepare('DELETE FROM closed_workspaces WHERE id NOT IN (SELECT id FROM closed_workspaces ORDER BY closed_at DESC, id DESC LIMIT ?)').run(MAX_CLOSED);
    })();
  }

  listClosed(): ClosedWorkspace[] {
    const rows = this.db.prepare('SELECT * FROM closed_workspaces ORDER BY closed_at DESC, id DESC').all() as Array<Record<string, unknown>>;
    return rows.map((r) => ({
      id: r['id'] as number,
      name: r['name'] as string,
      path: JSON.parse(r['path_json'] as string) as EnvPath,
      json: r['json'] as string,
      closedAt: r['closed_at'] as number
    }));
  }

  /** The command blocks of each terminal (page-owned JSON), so its history is there again after a restart. */
  saveBlocks(bySession: Record<string, string>, now = Date.now()): void {
    const up = this.db.prepare(
      `INSERT INTO session_blocks (session_id, json, updated_at) VALUES (?, ?, ?)
       ON CONFLICT(session_id) DO UPDATE SET json = excluded.json, updated_at = excluded.updated_at`
    );
    this.db.transaction(() => {
      for (const [id, json] of Object.entries(bySession)) up.run(id, json, now);
    })();
  }

  loadBlocks(): Record<string, string> {
    const rows = this.db.prepare('SELECT session_id, json FROM session_blocks').all() as Array<{ session_id: string; json: string }>;
    return Object.fromEntries(rows.map((r) => [r.session_id, r.json]));
  }

  dropBlocks(sessionId: string): void {
    this.db.prepare('DELETE FROM session_blocks WHERE session_id = ?').run(sessionId);
  }

  /** History of terminals nobody will come back to (not in any saved workspace) is not kept forever. */
  pruneBlocks(keep: ReadonlySet<string>): void {
    const ids = this.db.prepare('SELECT session_id FROM session_blocks').all() as Array<{ session_id: string }>;
    const del = this.db.prepare('DELETE FROM session_blocks WHERE session_id = ?');
    this.db.transaction(() => {
      for (const r of ids) if (!keep.has(r.session_id)) del.run(r.session_id);
    })();
  }

  /** Takes one off the list (the newest when no id is given). */
  take(id?: number): ClosedWorkspace | undefined {
    const found = id === undefined ? this.listClosed()[0] : this.listClosed().find((c) => c.id === id);
    if (found) this.db.prepare('DELETE FROM closed_workspaces WHERE id = ?').run(found.id);
    return found;
  }
}
