//! What `src/main/index.ts` wires between Spaces, the tool server and the rest, and the `spaces:*` channels.

use crate::agents::parse::{Source, State as AgentState};
use crate::agents::team::gate_folder;
use crate::core::{answer, args, check, Core};
use crate::osc::AgentReport;
use crate::persistence::spaces as repo;
use crate::spaces::service::{repo_key, CreateArgs, RepoSettings, SpaceDeps, SpaceService};
use crate::spaces::tools::ToolDeps;
use crate::spaces::worktree::MergeError;
use crate::types::*;
use crate::{proc, CoreError};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

pub(crate) struct SpaceLink {
    pub core: Weak<Core>,
    /// What the database held at start.
    pub saved: Mutex<Vec<Space>>,
}

impl SpaceDeps for SpaceLink {
    fn save(&self, space: &Space) {
        if let Some(core) = self.core.upgrade() {
            let result = repo::save(&core.db(), space);
            core.report(result);
        }
    }
    fn delete(&self, id: &str) {
        if let Some(core) = self.core.upgrade() {
            let result = repo::delete(&core.db(), id);
            core.report(result);
        }
    }
    fn load(&self) -> Vec<Space> {
        std::mem::take(&mut self.saved.lock().unwrap())
    }
    fn settings(&self, at: &EnvPath) -> RepoSettings {
        self.core
            .upgrade()
            .and_then(|c| c.store.get("spaceSettings"))
            .and_then(|all| serde_json::from_value(all.get(repo_key(at))?.clone()).ok())
            .unwrap_or_default()
    }
    fn create(&self, spec: SessionSpec) -> Result<SessionInfo, String> {
        let core = self.core.upgrade().ok_or("Arctri is quitting")?;
        core.sessions.create(spec)
    }
    fn session(&self, id: &str) -> Option<SessionInfo> {
        self.core.upgrade()?.sessions.get(id)
    }
    fn sessions(&self) -> Vec<SessionInfo> {
        self.core
            .upgrade()
            .map(|c| c.sessions.list())
            .unwrap_or_default()
    }
    fn write(&self, id: &str, data: &str) {
        if let Some(core) = self.core.upgrade() {
            core.sessions.write(id, data);
        }
    }
    fn close(&self, id: &str) {
        if let Some(core) = self.core.upgrade() {
            core.sessions.close(id);
        }
    }
    fn status_of(&self, id: &str) -> Option<AgentState> {
        self.core.upgrade()?.agent_status.state_of(id)
    }
    fn profile_for(&self, env: &EnvRef, agent: bool) -> Option<String> {
        let all = self.core.upgrade()?.registry.snapshot().profiles;
        let mut here = all.iter().filter(|p| p.env == *env);
        let first = here.clone().next();
        let found = if agent {
            first
        } else {
            here.find(|p| p.integration == Integration::Blocks)
                .or(first)
        };
        found.map(|p| p.id.clone())
    }
    fn emit(&self, spaces: &[Space]) {
        if let Some(core) = self.core.upgrade() {
            core.emit("spaces:changed", spaces);
        }
    }
    fn notify(&self, message: &str) {
        if let Some(core) = self.core.upgrade() {
            core.logger.info(message, Value::Null);
        }
    }
    fn alert(&self, session: &str, title: &str, body: &str) {
        if let Some(core) = self.core.upgrade() {
            core.emit(
                "agent:notify",
                json!({ "sessionId": session, "title": title, "body": body }),
            );
        }
    }
    fn auto_merge(&self) -> bool {
        self.core
            .upgrade()
            .is_some_and(|c| c.prefs.bool("autoMergeWorktrees"))
    }
    fn screen_of(&self, session: &str, lines: u32) -> Option<String> {
        let core = self.core.upgrade()?;
        let page = core.screens.request(
            session,
            lines,
            |v| core.emit("screen:request", v),
            Duration::from_secs(3),
        );
        page.or_else(|| core.sessions.recent_text(session, lines as usize))
    }
    /// Runs the GitHub CLI where the folder lives. It never prompts.
    fn run_gh(&self, env: &EnvRef, cwd: &str, args: &[&str]) -> Result<String, String> {
        let mut cmd = match env {
            EnvRef::Wsl { distro } => {
                let mut c = proc::command(&crate::wsl::exe_path());
                c.args(["-d", distro, "--cd", cwd, "--exec", "gh"]);
                c
            }
            _ => {
                let mut c = proc::command("gh");
                c.current_dir(cwd);
                c
            }
        };
        cmd.args(args)
            .env("GH_PROMPT_DISABLED", "1")
            .env("NO_COLOR", "1");
        let out = proc::run(cmd, None, Duration::from_secs(120));
        if out.ok() {
            Ok(out.text())
        } else if out.not_found {
            Err("The GitHub CLI (gh) is not installed.".into())
        } else {
            let text = out.error_text();
            let short: Vec<&str> = text.trim().lines().take(3).collect();
            Err(short.join(" ").chars().take(400).collect())
        }
    }
}

pub(crate) struct ToolLink {
    pub core: Weak<Core>,
    pub spaces: Arc<SpaceService>,
}

impl ToolDeps for ToolLink {
    fn service(&self) -> &SpaceService {
        &self.spaces
    }
    fn cwd_of(&self, session: &str) -> Option<EnvPath> {
        self.core.upgrade()?.sessions.get(session)?.cwd
    }
    fn status_of(&self, session: &str) -> Option<AgentState> {
        self.core.upgrade()?.agent_status.state_of(session)
    }
    fn report(&self, session: &str, report: AgentReport) -> bool {
        let Some(core) = self.core.upgrade() else {
            return false;
        };
        let agent = core.sessions.get(session).and_then(|i| {
            if i.kind == SessionKind::Agent {
                i.agent_id
            } else {
                i.running_agent.map(|r| r.agent_id)
            }
        });
        let Some(agent) = agent else { return false };
        core.agent_status
            .report(session, agent, &report, Source::McpReport);
        true
    }
    fn notify(&self, session: &str, title: &str, body: &str) -> bool {
        let Some(core) = self.core.upgrade() else {
            return false;
        };
        {
            let mut last = core.last_notify.lock().unwrap();
            if last
                .get(session)
                .is_some_and(|t| t.elapsed() < Duration::from_secs(5))
            {
                return false;
            }
            last.insert(session.into(), Instant::now());
        }
        core.emit(
            "agent:notify",
            json!({ "sessionId": session, "title": title, "body": body }),
        );
        true
    }
    fn task_gate(&self, _session: &str, dir: &str) -> String {
        let Some(core) = self.core.upgrade() else {
            return String::new();
        };
        let gates = core.prefs.map("taskGates");
        gate_folder(&gates, dir)
            .and_then(|folder| gates.get(folder).cloned())
            .unwrap_or_default()
    }
}

/// `{ ok: true, value }` or `{ ok: false, error }`, as the Electron service answers.
fn outcome<T: serde::Serialize>(r: Result<T, String>) -> Result<Value, CoreError> {
    Ok(match r {
        Ok(value) => {
            let mut out = json!({ "ok": true });
            let value = answer(value)?;
            if !value.is_null() {
                out["value"] = value;
            }
            out
        }
        Err(error) => json!({ "ok": false, "error": error }),
    })
}

fn merge_outcome(r: Result<(), MergeError>) -> Value {
    match r {
        Ok(()) => json!({ "ok": true }),
        Err(e) => json!({ "ok": false, "reason": e.reason, "message": e.message }),
    }
}

impl Core {
    pub(crate) fn spaces_channel(&self, channel: &str, payload: Value) -> Result<Value, CoreError> {
        #[derive(Deserialize, Default)]
        #[serde(rename_all = "camelCase", default)]
        struct A {
            id: String,
            from_space_id: Option<String>,
            branch: Option<String>,
            path: Option<String>,
            cwd: Option<EnvPath>,
            name: String,
            session_id: String,
            space_id: String,
            force: bool,
            message: String,
            settings: Option<Map<String, Value>>,
        }
        let a: Option<A> = args(payload)?;
        let a = a.unwrap_or_default();
        let spaces = &self.spaces;
        let cwd = || {
            a.cwd
                .as_ref()
                .ok_or_else(|| CoreError::Failed("invalid request: cwd".into()))
        };
        match channel {
            "spaces:list" => answer(spaces.list()),
            "spaces:create" => outcome(spaces.create(CreateArgs {
                from_space_id: a.from_space_id,
                branch: a.branch.filter(|b| !b.is_empty()),
                shell: true,
                ..Default::default()
            })),
            "spaces:checkouts" => outcome(spaces.list_checkouts(&a.id)),
            "spaces:openCheckout" => outcome(spaces.open_checkout(&a.id, a.path.as_deref().unwrap_or(""))),
            "spaces:ensureProject" => outcome(spaces.ensure_project(cwd()?)),
            "spaces:addWorkspace" => outcome(spaces.add_workspace(cwd()?)),
            "spaces:openWorkspace" => outcome(spaces.open_workspace(cwd()?)),
            "spaces:duplicate" => outcome(spaces.duplicate(&a.id)),
            "spaces:rename" => {
                check(a.name.chars().count() <= 60, "name")?;
                outcome(spaces.rename(&a.id, &a.name))
            }
            "spaces:openPr" => outcome(spaces.open_pr(&a.id)),
            "spaces:closeProject" => outcome(spaces.close_space(&a.id)),
            "spaces:assign" => {
                spaces.assign_session(&a.session_id, &a.space_id);
                Ok(Value::Null)
            }
            "spaces:diff" => outcome(spaces.diff(&a.id)),
            "spaces:diffText" => outcome(spaces.diff_text(&a.id)),
            "spaces:risk" => outcome(
                spaces
                    .risk(&a.id)
                    .map(|(dirty, unmerged)| json!({ "dirty": dirty, "unmerged": unmerged })),
            ),
            "spaces:merge" => Ok(merge_outcome(spaces.merge(&a.id, None))),
            "spaces:requestMerge" => outcome(spaces.request_merge(&a.id).map(
                |(opened, queued, merged)| {
                    json!({ "opened": opened, "queued": queued, "merged": merged })
                },
            )),
            "spaces:remove" => outcome(spaces.remove(&a.id, a.force, None)),
            "spaces:send" => {
                check((1..=20_000).contains(&a.message.len()), "message")?;
                outcome(
                    spaces
                        .send(&a.id, &a.message)
                        .map(|queued| json!({ "queued": queued })),
                )
            }
            "spaces:settingsGet" => Ok(match spaces.get(&a.space_id) {
                Some(s) => {
                    let link = SpaceLink {
                        core: self.me.clone(),
                        saved: Mutex::default(),
                    };
                    json!({ "ok": true, "root": s.repo_root.path(), "settings": link.settings(&s.repo_root) })
                }
                None => json!({ "ok": false }),
            }),
            "spaces:settingsSet" => {
                let Some(space) = spaces.get(&a.space_id) else {
                    return Ok(json!({ "ok": false }));
                };
                let settings: RepoSettings = args(Value::Object(a.settings.unwrap_or_default()))?;
                let mut all: Map<String, Value> =
                    self.store.get_as("spaceSettings").unwrap_or_default();
                all.insert(repo_key(&space.repo_root), answer(settings)?);
                self.store
                    .set("spaceSettings", all)
                    .map_err(|e| CoreError::Failed(e.to_string()))?;
                Ok(json!({ "ok": true }))
            }
            _ => Err(CoreError::Unknown),
        }
    }
}
