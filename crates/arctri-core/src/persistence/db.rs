//! `src/main/persistence/db.ts`: opening and migrating `arctri.db` and `ui.db`.

use rusqlite::Connection;
use std::path::Path;

pub const APP_MIGRATIONS: [&str; 5] = [
    "CREATE TABLE history (
     id INTEGER PRIMARY KEY AUTOINCREMENT,
     env_key TEXT NOT NULL,
     command TEXT NOT NULL,
     cwd TEXT,
     exit_code INTEGER,
     at INTEGER NOT NULL
   );
   CREATE INDEX history_env_at ON history (env_key, at DESC);
   CREATE TABLE sessions (
     id TEXT PRIMARY KEY,
     position INTEGER NOT NULL,
     title TEXT NOT NULL,
     title_source TEXT NOT NULL,
     profile_id TEXT NOT NULL,
     kind TEXT NOT NULL,
     agent_id TEXT,
     cwd_env TEXT,
     cwd_distro TEXT,
     cwd_path TEXT,
     updated_at INTEGER NOT NULL
   );",
    "CREATE TABLE spaces (
     id TEXT PRIMARY KEY,
     repo_env TEXT NOT NULL,
     repo_distro TEXT,
     repo_path TEXT NOT NULL,
     name TEXT NOT NULL,
     branch TEXT NOT NULL,
     base_branch TEXT NOT NULL,
     path TEXT NOT NULL,
     parent_id TEXT,
     created_by TEXT NOT NULL,
     creator_session TEXT,
     agent_id TEXT,
     session_ids TEXT NOT NULL DEFAULT '[]',
     state TEXT NOT NULL,
     error TEXT,
     created_at INTEGER NOT NULL
   );
   CREATE INDEX spaces_repo ON spaces (repo_env, repo_distro, repo_path);",
    "ALTER TABLE spaces ADD COLUMN kind TEXT NOT NULL DEFAULT 'worktree';",
    "ALTER TABLE spaces ADD COLUMN slot INTEGER;",
    "ALTER TABLE spaces ADD COLUMN custom_name INTEGER;",
];

/// `ui.db`: what the window shows (layouts, closed workspaces).
pub const UI_MIGRATIONS: [&str; 2] = [
    "CREATE TABLE workspace_snapshots (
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
   );",
    "CREATE TABLE session_blocks (
     session_id TEXT PRIMARY KEY,
     json TEXT NOT NULL,
     updated_at INTEGER NOT NULL
   );",
];

const KEEP_BACKUPS: usize = 2;

/// Before a newer version changes an existing database, a consistent copy is kept next to it (`<file>.bak-v<old>`).
/// Failing to copy never stops the app from starting.
fn backup_before_migrating(db: &Connection, file: &Path, from: usize) -> Option<()> {
    let name = file.file_name()?.to_str()?;
    let target = file.with_file_name(format!("{name}.bak-v{from}"));
    let _ = std::fs::remove_file(&target);
    db.execute("VACUUM INTO ?1", [target.to_str()?]).ok()?;
    let prefix = format!("{name}.bak-v");
    let mut old: Vec<(u32, std::path::PathBuf)> = std::fs::read_dir(file.parent()?)
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|e| {
            let n = e.file_name().into_string().ok()?;
            Some((n.strip_prefix(&prefix)?.parse().ok()?, e.path()))
        })
        .collect();
    old.sort_by_key(|a| std::cmp::Reverse(a.0));
    for (_, path) in old.into_iter().skip(KEEP_BACKUPS) {
        let _ = std::fs::remove_file(path);
    }
    Some(())
}

fn attempt(file: &Path, migrations: &[&str]) -> rusqlite::Result<Connection> {
    let mut db = Connection::open(file)?;
    db.busy_timeout(std::time::Duration::from_secs(5))?;
    db.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))?;
    db.execute_batch("PRAGMA foreign_keys = ON")?;
    db.query_row("PRAGMA quick_check", [], |_| Ok(()))?;
    let current: usize = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if current > 0 && current < migrations.len() {
        backup_before_migrating(&db, file, current);
    }
    for (v, sql) in migrations.iter().enumerate().skip(current) {
        let tx = db.transaction()?;
        tx.execute_batch(sql)?;
        tx.execute_batch(&format!("PRAGMA user_version = {}", v + 1))?;
        tx.commit()?;
    }
    Ok(db)
}

/// Opens (and migrates) a database. A corrupt file is moved aside and recreated; the flag says so.
pub fn open(file: &Path, migrations: &[&str]) -> rusqlite::Result<(Connection, bool)> {
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    match attempt(file, migrations) {
        Ok(db) => Ok((db, false)),
        Err(e) => {
            use rusqlite::ErrorCode::{DatabaseCorrupt, NotADatabase};
            // only a broken file is moved away: a busy or unreadable one is not thrown out
            if !matches!(e.sqlite_error_code(), Some(DatabaseCorrupt | NotADatabase)) {
                return Err(e);
            }
            let aside = format!("{}.corrupt-{}", file.display(), crate::util::now_ms());
            let _ = std::fs::rename(file, aside);
            Ok((attempt(file, migrations)?, true))
        }
    }
}

pub fn memory(migrations: &[&str]) -> rusqlite::Result<Connection> {
    let db = Connection::open_in_memory()?;
    for sql in migrations {
        db.execute_batch(sql)?;
    }
    Ok(db)
}

#[cfg(test)]
mod tests {
    use super::*;

    const V: [&str; 4] = [
        "CREATE TABLE t (x TEXT);",
        "ALTER TABLE t ADD COLUMN y TEXT;",
        "ALTER TABLE t ADD COLUMN z TEXT;",
        "ALTER TABLE t ADD COLUMN w TEXT;",
    ];

    fn backups(dir: &Path) -> Vec<String> {
        let mut out: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| n.contains(".bak-"))
            .collect();
        out.sort();
        out
    }

    #[test]
    fn keeps_a_copy_before_migrating_and_only_the_two_newest() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("arctri.db");
        let (db, _) = open(&file, &V[..1]).unwrap();
        db.execute("INSERT INTO t (x) VALUES ('before')", [])
            .unwrap();
        drop(db);
        assert!(backups(dir.path()).is_empty());
        drop(open(&file, &V[..2]).unwrap());
        let copy = Connection::open(dir.path().join("arctri.db.bak-v1")).unwrap();
        let x: String = copy.query_row("SELECT x FROM t", [], |r| r.get(0)).unwrap();
        assert_eq!(x, "before");
        drop(copy); // Windows cannot delete a file that is open
        drop(open(&file, &V[..3]).unwrap());
        drop(open(&file, &V[..4]).unwrap());
        assert_eq!(
            backups(dir.path()),
            ["arctri.db.bak-v2", "arctri.db.bak-v3"]
        );
    }

    #[test]
    fn moves_a_corrupt_file_aside() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("arctri.db");
        std::fs::write(
            &file,
            "this is not a database, at all, not even close".repeat(100),
        )
        .unwrap();
        let (_, recovered) = open(&file, &APP_MIGRATIONS).unwrap();
        assert!(recovered);
        assert!(std::fs::read_dir(dir.path()).unwrap().any(|e| e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains(".corrupt-")));
    }
}
