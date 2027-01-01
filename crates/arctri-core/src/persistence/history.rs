//! `src/main/persistence/history-repo.ts`.

use rusqlite::{params, Connection, Result};
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub command: String,
    pub last_at: i64,
    pub count: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_cwd: Option<String>,
    /// Used in this working directory at least once.
    pub in_cwd: bool,
}

/// Commands that start with a space are not recorded (HISTCONTROL=ignorespace convention).
pub fn record(
    db: &Connection,
    limit: i64,
    env_key: &str,
    command: &str,
    cwd: Option<&str>,
    exit_code: Option<i64>,
    at: i64,
) -> Result<()> {
    if command.starts_with(char::is_whitespace) {
        return Ok(());
    }
    let command = command.trim_end();
    if command.is_empty() {
        return Ok(());
    }
    db.execute(
        "INSERT INTO history (env_key, command, cwd, exit_code, at) VALUES (?, ?, ?, ?, ?)",
        params![env_key, command, cwd, exit_code, at],
    )?;
    db.execute(
        "DELETE FROM history WHERE env_key = ?1 AND id NOT IN
           (SELECT id FROM history WHERE env_key = ?1 ORDER BY at DESC, id DESC LIMIT ?2)",
        params![env_key, limit],
    )?;
    Ok(())
}

/// Distinct commands with the given prefix (case-sensitive), newest first.
pub fn search(
    db: &Connection,
    env_key: &str,
    prefix: &str,
    limit: u32,
    cwd: Option<&str>,
) -> Result<Vec<HistoryEntry>> {
    let mut st = db.prepare_cached(
        "SELECT command, MAX(at) AS lastAt, COUNT(*) AS count,
                MAX(CASE WHEN cwd IS ?1 THEN 1 ELSE 0 END) AS inCwd,
                (SELECT cwd FROM history h2 WHERE h2.env_key = h.env_key AND h2.command = h.command
                 ORDER BY at DESC LIMIT 1) AS lastCwd
           FROM history h
          WHERE env_key = ?2 AND substr(command, 1, ?3) = ?4
          GROUP BY command
          ORDER BY lastAt DESC
          LIMIT ?5",
    )?;
    let length = prefix.chars().count() as i64;
    let rows = st.query_map(params![cwd, env_key, length, prefix, limit], |r| {
        Ok(HistoryEntry {
            command: r.get(0)?,
            last_at: r.get(1)?,
            count: r.get(2)?,
            in_cwd: r.get::<_, i64>(3)? != 0,
            last_cwd: r.get::<_, Option<String>>(4)?.filter(|c| !c.is_empty()),
        })
    })?;
    rows.collect()
}

pub fn clear(db: &Connection) -> Result<()> {
    db.execute("DELETE FROM history", []).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::persistence::db;

    #[test]
    fn records_searches_and_prunes() {
        let db = db::memory(&db::APP_MIGRATIONS).unwrap();
        let add = |env: &str, cmd: &str, at| record(&db, 5, env, cmd, None, None, at).unwrap();
        add("windows:pwsh", "git status", 1);
        add("windows:pwsh", "git status", 3);
        add("windows:pwsh", "git commit -m \"แก้บั๊ก\"", 2);
        add("wsl:Ubuntu:bash", "git log", 4);
        let found = |env: &str, prefix: &str| search(&db, env, prefix, 10, None).unwrap();
        let r = found("windows:pwsh", "git ");
        assert_eq!(
            r.iter().map(|e| e.command.as_str()).collect::<Vec<_>>(),
            ["git status", "git commit -m \"แก้บั๊ก\""]
        );
        assert_eq!(r[0].count, 2);
        assert_eq!(found("windows:pwsh", "git commit -m \"แก้").len(), 1);
        add("k", " secret", 1);
        add("k", "   ", 1);
        for i in 0..9 {
            add("k", &format!("cmd{i}"), i + 10);
        }
        let all: Vec<String> = found("k", "").into_iter().map(|e| e.command).collect();
        assert_eq!(all, ["cmd8", "cmd7", "cmd6", "cmd5", "cmd4"]);
        clear(&db).unwrap();
        assert!(found("k", "").is_empty());
    }
}
