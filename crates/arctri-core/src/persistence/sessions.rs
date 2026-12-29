//! `src/main/persistence/session-repo.ts`: only metadata; processes never survive a restart.

use crate::types::{EnvPath, SessionInfo, SessionKind, TitleSource};
use crate::util::now_ms;
use rusqlite::{params, Connection, Result};
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedSession {
    pub id: String,
    pub position: i64,
    pub title: String,
    pub title_source: String,
    pub profile_id: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<EnvPath>,
}

pub fn save_all(db: &mut Connection, sessions: &[SessionInfo]) -> Result<()> {
    let tx = db.transaction()?;
    tx.execute("DELETE FROM sessions", [])?;
    {
        let mut ins = tx.prepare(
            "INSERT INTO sessions (id, position, title, title_source, profile_id, kind, agent_id, cwd_env, cwd_distro, cwd_path, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )?;
        for (i, s) in sessions.iter().enumerate() {
            let distro = match &s.cwd {
                Some(EnvPath::Wsl { distro, .. }) => Some(distro.as_str()),
                _ => None,
            };
            ins.execute(params![
                s.id,
                i as i64,
                s.title,
                if s.title_source == TitleSource::User {
                    "user"
                } else {
                    "auto"
                },
                s.profile_id,
                if s.kind == SessionKind::Agent {
                    "agent"
                } else {
                    "shell"
                },
                s.agent_id.map(|a| a.as_str()),
                s.cwd.as_ref().map(EnvPath::kind_name),
                distro,
                s.cwd.as_ref().map(EnvPath::path),
                now_ms()
            ])?;
        }
    }
    tx.commit()
}

pub(crate) fn env_path(
    env: Option<&str>,
    distro: Option<String>,
    path: Option<String>,
) -> Option<EnvPath> {
    let path = path?;
    match env? {
        "windows" => Some(EnvPath::Windows { path }),
        "wsl" => Some(EnvPath::Wsl {
            distro: distro.unwrap_or_default(),
            path,
        }),
        "local" => Some(EnvPath::Local { path }),
        _ => None,
    }
}

pub fn load(db: &Connection) -> Result<Vec<SavedSession>> {
    let mut st = db.prepare(
        "SELECT id, position, title, title_source, profile_id, kind, agent_id, cwd_env, cwd_distro, cwd_path
         FROM sessions ORDER BY position",
    )?;
    let rows = st.query_map([], |r| {
        Ok(SavedSession {
            id: r.get(0)?,
            position: r.get(1)?,
            title: r.get(2)?,
            title_source: r.get(3)?,
            profile_id: r.get(4)?,
            kind: r.get(5)?,
            agent_id: r.get(6)?,
            cwd: env_path(
                r.get::<_, Option<String>>(7)?.as_deref(),
                r.get(8)?,
                r.get(9)?,
            ),
        })
    })?;
    rows.collect()
}
