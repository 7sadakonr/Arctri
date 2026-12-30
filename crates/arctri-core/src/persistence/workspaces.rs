//! `src/main/persistence/workspace-repo.ts`. Snapshots and blocks are opaque text: the page owns their shape.

use crate::types::EnvPath;
use rusqlite::{params, Connection, OptionalExtension, Result};
use serde::Serialize;
use std::collections::{BTreeMap, HashSet};

pub const MAX_CLOSED: i64 = 10;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClosedWorkspace {
    pub id: i64,
    pub name: String,
    pub path: EnvPath,
    #[serde(skip_serializing)]
    pub json: String,
    pub closed_at: i64,
}

fn upsert(db: &mut Connection, sql: &str, rows: &BTreeMap<String, String>, now: i64) -> Result<()> {
    let tx = db.transaction()?;
    {
        let mut up = tx.prepare(sql)?;
        for (key, json) in rows {
            up.execute(params![key, json, now])?;
        }
    }
    tx.commit()
}

fn all(db: &Connection, sql: &str) -> Result<BTreeMap<String, String>> {
    let mut st = db.prepare(sql)?;
    // a value that is not text reads as junk, which the window keeps as it is: one must not hide the rest
    let rows = st.query_map([], |r| {
        let value = r.get_ref(1)?.as_bytes().unwrap_or_default();
        Ok((r.get(0)?, String::from_utf8_lossy(value).into_owned()))
    })?;
    rows.collect()
}

pub fn save(db: &mut Connection, snapshots: &BTreeMap<String, String>, now: i64) -> Result<()> {
    let sql = "INSERT INTO workspace_snapshots (space_id, json, updated_at) VALUES (?, ?, ?)
       ON CONFLICT(space_id) DO UPDATE SET json = excluded.json, updated_at = excluded.updated_at";
    upsert(db, sql, snapshots, now)
}

pub fn load_all(db: &Connection) -> Result<BTreeMap<String, String>> {
    all(db, "SELECT space_id, json FROM workspace_snapshots")
}

/// The workspaces whose saved layout holds at least one tab.
pub fn with_tabs(db: &Connection) -> HashSet<String> {
    let has_tabs = |json: &str| {
        serde_json::from_str::<serde_json::Value>(json)
            .is_ok_and(|v| v["panes"].as_array().is_some_and(|p| !p.is_empty()))
    };
    load_all(db)
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, json)| has_tabs(json))
        .map(|(id, _)| id)
        .collect()
}

/// Forgets the snapshots of workspaces that no longer exist.
pub fn prune(db: &Connection, keep: &HashSet<String>) -> Result<()> {
    for id in load_all(db)?.keys().filter(|id| !keep.contains(*id)) {
        db.execute("DELETE FROM workspace_snapshots WHERE space_id = ?", [id])?;
    }
    Ok(())
}

/// A workspace the person closed: its last snapshot moves to the closed list (newest 10 kept).
pub fn close(
    db: &mut Connection,
    space_id: &str,
    name: &str,
    path: &EnvPath,
    now: i64,
) -> Result<()> {
    let tx = db.transaction()?;
    let json: Option<String> = tx
        .query_row(
            "SELECT json FROM workspace_snapshots WHERE space_id = ?",
            [space_id],
            |r| r.get(0),
        )
        .optional()?;
    tx.execute(
        "DELETE FROM workspace_snapshots WHERE space_id = ?",
        [space_id],
    )?;
    if let Some(json) = json {
        let path = serde_json::to_string(path).unwrap_or_default();
        tx.execute(
            "INSERT INTO closed_workspaces (name, path_json, json, closed_at) VALUES (?, ?, ?, ?)",
            params![name, path, json, now],
        )?;
        tx.execute(
            "DELETE FROM closed_workspaces WHERE id NOT IN (SELECT id FROM closed_workspaces ORDER BY closed_at DESC, id DESC LIMIT ?)",
            [MAX_CLOSED],
        )?;
    }
    tx.commit()
}

pub fn list_closed(db: &Connection) -> Result<Vec<ClosedWorkspace>> {
    let mut st = db.prepare(
        "SELECT id, name, path_json, json, closed_at FROM closed_workspaces ORDER BY closed_at DESC, id DESC",
    )?;
    let rows = st.query_map([], |r| {
        let path: String = r.get(2)?;
        Ok((r.get(0)?, r.get(1)?, path, r.get(3)?, r.get(4)?))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (id, name, path, json, closed_at) = row?;
        // a row whose folder cannot be read is left out rather than losing the whole list
        if let Ok(path) = serde_json::from_str(&path) {
            out.push(ClosedWorkspace {
                id,
                name,
                path,
                json,
                closed_at,
            });
        }
    }
    Ok(out)
}

/// Takes one off the list (the newest when no id is given).
pub fn take(db: &Connection, id: Option<i64>) -> Result<Option<ClosedWorkspace>> {
    let found = list_closed(db)?
        .into_iter()
        .find(|c| id.is_none_or(|id| c.id == id));
    if let Some(c) = &found {
        db.execute("DELETE FROM closed_workspaces WHERE id = ?", [c.id])?;
    }
    Ok(found)
}

/// The command blocks of each terminal, so its history is there again after a restart.
pub fn save_blocks(db: &mut Connection, blocks: &BTreeMap<String, String>, now: i64) -> Result<()> {
    let sql = "INSERT INTO session_blocks (session_id, json, updated_at) VALUES (?, ?, ?)
       ON CONFLICT(session_id) DO UPDATE SET json = excluded.json, updated_at = excluded.updated_at";
    upsert(db, sql, blocks, now)
}

pub fn load_blocks(db: &Connection) -> Result<BTreeMap<String, String>> {
    all(db, "SELECT session_id, json FROM session_blocks")
}

pub fn drop_blocks(db: &Connection, session_id: &str) -> Result<()> {
    db.execute(
        "DELETE FROM session_blocks WHERE session_id = ?",
        [session_id],
    )
    .map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::persistence::db;

    fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn closes_keeps_ten_and_reopens_the_newest() {
        let mut db = db::memory(&db::UI_MIGRATIONS).unwrap();
        let path = EnvPath::Local { path: "/p".into() };
        for i in 0..12 {
            let id = format!("s{i}");
            save(&mut db, &map(&[(&id, "{}")]), i).unwrap();
            close(&mut db, &id, &id, &path, i).unwrap();
        }
        close(&mut db, "never-saved", "x", &path, 99).unwrap();
        let list = list_closed(&db).unwrap();
        assert_eq!(list.len(), 10);
        assert_eq!(list[0].name, "s11");
        assert!(load_all(&db).unwrap().is_empty());
        assert_eq!(take(&db, None).unwrap().unwrap().name, "s11");
        let id = list[5].id;
        assert_eq!(take(&db, Some(id)).unwrap().unwrap().id, id);
        assert_eq!(list_closed(&db).unwrap().len(), 8);
    }

    #[test]
    fn a_row_that_is_not_text_does_not_hide_the_others() {
        let mut db = db::memory(&db::UI_MIGRATIONS).unwrap();
        save(&mut db, &map(&[("a", "1")]), 1).unwrap();
        db.execute(
            "INSERT INTO workspace_snapshots VALUES ('b', x'ff00', 1)",
            [],
        )
        .unwrap();
        let all = load_all(&db).unwrap();
        assert_eq!(all["a"], "1");
        // it is still listed, so that it is seen as unreadable and not written over
        assert!(all.contains_key("b"));
    }

    #[test]
    fn saves_prunes_and_drops() {
        let mut db = db::memory(&db::UI_MIGRATIONS).unwrap();
        save(&mut db, &map(&[("a", "1"), ("b", "2")]), 1).unwrap();
        save(&mut db, &map(&[("a", "3")]), 2).unwrap();
        prune(&db, &HashSet::from(["a".to_string()])).unwrap();
        assert_eq!(load_all(&db).unwrap(), map(&[("a", "3")]));
        save_blocks(&mut db, &map(&[("t", "[]")]), 1).unwrap();
        assert_eq!(load_blocks(&db).unwrap(), map(&[("t", "[]")]));
        drop_blocks(&db, "t").unwrap();
        assert!(load_blocks(&db).unwrap().is_empty());
    }

    #[test]
    fn only_layouts_that_hold_a_tab_are_listed() {
        let mut db = db::memory(&db::UI_MIGRATIONS).unwrap();
        let layouts = map(&[
            ("tabs", r#"{"panes":[{"id":"a"}]}"#),
            ("empty", r#"{"panes":[]}"#),
            ("broken", "{"),
        ]);
        save(&mut db, &layouts, 1).unwrap();
        assert_eq!(with_tabs(&db), HashSet::from(["tabs".to_string()]));
    }
}
