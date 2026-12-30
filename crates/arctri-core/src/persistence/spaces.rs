//! `src/main/spaces/space-repo.ts`: worktrees live on disk, so only metadata is stored.

use super::sessions::env_path;
use crate::types::*;
use rusqlite::{params, Connection, Result, Row};

fn distro(p: &EnvPath) -> Option<&str> {
    match p {
        EnvPath::Wsl { distro, .. } => Some(distro),
        _ => None,
    }
}

pub fn save(db: &Connection, s: &Space) -> Result<()> {
    db.execute(
        "INSERT OR REPLACE INTO spaces (custom_name, slot, kind, id, repo_env, repo_distro, repo_path, name, branch, base_branch, path, parent_id, created_by, creator_session, agent_id, session_ids, state, error, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        params![
            s.custom_name.then_some(1),
            s.slot,
            word(&s.kind),
            s.id,
            s.repo_root.kind_name(),
            distro(&s.repo_root),
            s.repo_root.path(),
            s.name,
            s.branch,
            s.base_branch,
            s.path.path(),
            s.parent_id,
            word(&s.created_by),
            s.creator_session_id,
            s.agent_id.map(|a| a.as_str()),
            serde_json::to_string(&s.session_ids).unwrap_or_else(|_| "[]".into()),
            word(&s.state),
            s.error,
            s.created_at
        ],
    )
    .map(drop)
}

/// The word a unit enum is written as.
fn word(v: &impl serde::Serialize) -> String {
    serde_json::to_value(v)
        .ok()
        .and_then(|v| v.as_str().map(String::from))
        .unwrap_or_default()
}

fn read<T: serde::de::DeserializeOwned>(text: Option<String>) -> Option<T> {
    serde_json::from_value(serde_json::Value::String(text?)).ok()
}

pub fn delete(db: &Connection, id: &str) -> Result<()> {
    db.execute("DELETE FROM spaces WHERE id = ?", [id])
        .map(drop)
}

fn row(r: &Row) -> Result<Option<Space>> {
    let env: Option<String> = r.get("repo_env")?;
    let distro: Option<String> = r.get("repo_distro")?;
    let at = |path: Option<String>| env_path(env.as_deref(), distro.clone(), path);
    let (Some(repo_root), Some(path)) = (at(r.get("repo_path")?), at(r.get("path")?)) else {
        return Ok(None);
    };
    Ok(Some(Space {
        id: r.get("id")?,
        kind: read(r.get("kind")?).unwrap_or(SpaceKind::Worktree),
        repo_root,
        name: r.get("name")?,
        branch: r.get("branch")?,
        base_branch: r.get("base_branch")?,
        path,
        parent_id: r.get("parent_id")?,
        created_by: read(r.get("created_by")?).unwrap_or(CreatedBy::User),
        creator_session_id: r.get("creator_session")?,
        agent_id: read(r.get("agent_id")?),
        session_ids: serde_json::from_str(&r.get::<_, String>("session_ids")?).unwrap_or_default(),
        state: read(r.get("state")?).unwrap_or(SpaceState::Failed),
        error: r.get("error")?,
        slot: r.get::<_, Option<u32>>("slot")?.filter(|&s| s != 0),
        custom_name: r.get::<_, Option<i64>>("custom_name")?.unwrap_or(0) != 0,
        created_at: r.get("created_at")?,
    }))
}

pub fn load(db: &Connection) -> Result<Vec<Space>> {
    let mut st = db.prepare("SELECT * FROM spaces ORDER BY created_at")?;
    let rows = st.query_map([], row)?;
    // one row that cannot be read must not lose the others
    Ok(rows.filter_map(|r| r.ok().flatten()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::persistence::db;

    #[test]
    fn saves_loads_and_deletes() {
        let db = db::memory(&db::APP_MIGRATIONS).unwrap();
        let repo = EnvPath::Wsl {
            distro: "U".into(),
            path: "/r".into(),
        };
        let space = Space {
            id: "a".into(),
            kind: SpaceKind::Worktree,
            repo_root: repo.clone(),
            name: "n".into(),
            branch: "b".into(),
            base_branch: "main".into(),
            path: EnvPath::Wsl {
                distro: "U".into(),
                path: "/w".into(),
            },
            parent_id: Some("p".into()),
            created_by: CreatedBy::Agent,
            creator_session_id: None,
            agent_id: Some(AgentId::Codex),
            session_ids: vec!["s".into()],
            state: SpaceState::Ready,
            error: None,
            slot: Some(2),
            custom_name: true,
            created_at: 5,
        };
        save(&db, &space).unwrap();
        assert_eq!(load(&db).unwrap(), std::slice::from_ref(&space));
        db.execute(
            "INSERT INTO spaces (id, repo_env, repo_path, name, branch, base_branch, path, created_by, session_ids, state, created_at)
             VALUES ('broken', 'local', '/r', 'n', 'b', '', '/r', 'user', x'00ff', 'ready', 'soon')",
            [],
        )
        .unwrap();
        assert_eq!(load(&db).unwrap(), std::slice::from_ref(&space));
        delete(&db, "broken").unwrap();
        delete(&db, "a").unwrap();
        assert!(load(&db).unwrap().is_empty());
    }
}
