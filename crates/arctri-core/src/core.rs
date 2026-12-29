//! The running core: what `src/main/index.ts` wires together, and the channels of `src/main/ipc/register.ts`.

use crate::attachments::Attachments;
use crate::desktop::{Desktop, SystemDesktop};
use crate::env_query::EnvQuery;
use crate::file_watcher::FileWatcher;
use crate::git::sync::{Activity, GitSyncService, SyncDeps};
use crate::log::Logger;
use crate::persistence::prefs::PrefsStore;
use crate::persistence::{backup, db, history, sessions as saved, workspaces};
use crate::pty::{NativeBackend, PtyBackend};
use crate::screens::Screens;
use crate::session::{FinishedCommand, Options, SessionHooks, SessionManager, SubmitError};
use crate::shell::registry::ProfileRegistry;
use crate::store::Store;
use crate::types::*;
use crate::wsl::{Wsl, WslManager};
use crate::{CoreError, EventSink, Paths};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

/// The parts of the machine a test replaces.
pub struct Machine {
    pub desktop: Arc<dyn Desktop>,
    pub backend: Arc<dyn PtyBackend>,
    pub wsl: Arc<dyn Wsl>,
    /// The environment new shells inherit.
    pub env: crate::shell::launch::Env,
}

impl Default for Machine {
    fn default() -> Self {
        Self {
            desktop: Arc::new(SystemDesktop),
            backend: Arc::new(NativeBackend),
            wsl: Arc::new(WslManager::default()),
            env: crate::shell::launch::process_env(),
        }
    }
}

pub struct Core {
    pub paths: Paths,
    pub events: Arc<dyn EventSink>,
    pub logger: Arc<Logger>,
    pub store: Arc<Store>,
    pub wsl: Arc<dyn Wsl>,
    pub registry: Arc<ProfileRegistry>,
    pub sessions: Arc<SessionManager>,
    pub prefs: PrefsStore,
    /// `arctri.db`: history, saved tabs, Spaces.
    db: Mutex<rusqlite::Connection>,
    /// `ui.db`: layouts, closed workspaces, command blocks.
    ui_db: Mutex<rusqlite::Connection>,
    /// The shell tabs the previous run left.
    saved: Vec<saved::SavedSession>,
    /// Once the sessions are being ended, what the page still reports is no longer what the person left.
    frozen: AtomicBool,
    pub env_query: EnvQuery,
    pub git_sync: Arc<GitSyncService>,
    pub file_watcher: FileWatcher,
    pub attachments: Attachments,
    pub screens: Screens,
    pub(crate) desktop: Arc<dyn Desktop>,
    /// The folder each tab was last connected to git from.
    attached: Mutex<BTreeMap<String, String>>,
}

fn open_db(logger: &Logger, file: std::path::PathBuf, migrations: &[&str]) -> rusqlite::Connection {
    match db::open(&file, migrations) {
        Ok((conn, recovered)) => {
            if recovered {
                logger.warn(
                    "database was corrupt and has been recreated",
                    json!({ "file": file }),
                );
            }
            conn
        }
        Err(e) => {
            // the app still works, it just keeps nothing this time
            logger.error(
                "database could not be opened",
                json!({ "file": file, "error": e.to_string() }),
            );
            db::memory(migrations).expect("an in-memory database")
        }
    }
}

struct Sync(Weak<Core>);

impl SyncDeps for Sync {
    fn session(&self, id: &str) -> Option<(EnvRef, String)> {
        let info = self.0.upgrade()?.sessions.get(id)?;
        Some((info.env, info.cwd?.path().to_string()))
    }
    fn agent_activity(&self, id: &str) -> Activity {
        let Some(info) = self.0.upgrade().and_then(|c| c.sessions.get(id)) else {
            return Activity::Idle;
        };
        let ended = matches!(info.state, SessionState::Exited | SessionState::Failed);
        if ended || (info.kind != SessionKind::Agent && info.running_agent.is_none()) {
            Activity::Idle
        } else {
            Activity::Unknown
        }
    }
    fn emit(&self, channel: &str, payload: Value) {
        if let Some(core) = self.0.upgrade() {
            core.events.emit(channel, payload);
        }
    }
    fn refresh_branch(&self, id: &str) {
        if let Some(core) = self.0.upgrade() {
            core.sessions.refresh_branch(id);
        }
    }
    fn auto_fetch(&self) -> bool {
        self.0
            .upgrade()
            .is_some_and(|c| c.prefs.bool("gitAutoFetch"))
    }
    fn signature(&self, env: &EnvRef, cwd: &str) -> Option<String> {
        self.0.upgrade()?.env_query.git_signature(env, cwd)
    }
}

struct Hooks {
    core: Weak<Core>,
}

impl SessionHooks for Hooks {
    fn profile(&self, id: &str) -> Option<ShellProfile> {
        self.core.upgrade()?.registry.get(id)
    }
    fn to_posix(&self, distro: &str, win_path: &str) -> Option<String> {
        self.core.upgrade()?.wsl.to_posix(distro, win_path)
    }
    fn on_data(&self, id: &str, chunk: &str) {
        if let Some(core) = self.core.upgrade() {
            core.events.data(id, chunk);
        }
    }
    fn on_info(&self, info: &SessionInfo) {
        if let Some(core) = self.core.upgrade() {
            core.follow_repo(info);
            core.emit("session:changed", info);
        }
    }
    fn wsl_branch(&self, distro: &str, path: &str) -> Option<String> {
        let env = EnvRef::Wsl {
            distro: distro.into(),
        };
        self.core.upgrade()?.env_query.git_branch(&env, path)
    }
    fn on_closed(&self, id: &str) {
        if let Some(core) = self.core.upgrade() {
            // a tab closed by hand takes its history with it; the ones ended by quitting keep theirs
            if !core.frozen.load(Ordering::SeqCst) {
                core.report(workspaces::drop_blocks(&core.ui_db(), id));
            }
            core.file_watcher.clear(id);
            core.attached.lock().unwrap().remove(id);
            core.git_sync.detach(id);
            core.emit("session:closed", id);
        }
    }
    fn on_command(&self, c: &FinishedCommand) {
        let Some(core) = self.core.upgrade() else {
            return;
        };
        let Some(p) = core.registry.get(&c.profile_id) else {
            return;
        };
        let limit = core.prefs.int("historyLimit");
        let cwd = c.cwd.as_ref().map(EnvPath::path);
        let key = env_key_of(&p.env, p.shell);
        let db = core.db();
        core.report(history::record(
            &db,
            limit,
            &key,
            &c.command,
            cwd,
            c.exit_code,
            c.ended_at,
        ));
    }
    fn log(&self, level: &str, msg: &str, detail: Value) {
        if let Some(core) = self.core.upgrade() {
            core.logger.write(level, msg, detail);
        }
    }
}

pub(crate) fn args<T: DeserializeOwned>(payload: Value) -> Result<T, CoreError> {
    serde_json::from_value(payload).map_err(|e| CoreError::Failed(format!("invalid request: {e}")))
}

pub(crate) fn answer(value: impl serde::Serialize) -> Result<Value, CoreError> {
    serde_json::to_value(value).map_err(|e| CoreError::Failed(e.to_string()))
}

pub(crate) fn check(ok: bool, what: &str) -> Result<(), CoreError> {
    if ok {
        Ok(())
    } else {
        Err(CoreError::Failed(format!("invalid request: {what}")))
    }
}

#[derive(Deserialize)]
pub(crate) struct Id {
    pub id: String,
}

impl Core {
    pub fn start(paths: Paths, events: Arc<dyn EventSink>, machine: Machine) -> Arc<Self> {
        let logger = Arc::new(Logger::new(&paths.user_data));
        match backup::backup_once(&paths.user_data) {
            Ok(Some(at)) => logger.info("kept a copy of the data", json!({ "at": at })),
            Ok(None) => {}
            Err(e) => logger.error(
                "backing up the data failed",
                json!({ "error": e.to_string() }),
            ),
        }
        let store = Arc::new(Store::open(&paths.user_data));
        let prefs = PrefsStore::open(store.clone());
        let db = open_db(
            &logger,
            paths.user_data.join("arctri.db"),
            &db::APP_MIGRATIONS,
        );
        let ui_db = open_db(&logger, paths.user_data.join("ui.db"), &db::UI_MIGRATIONS);
        let mut startup = saved::load(&db).unwrap_or_default();
        startup.retain(|s| s.kind == "shell");
        let registry = ProfileRegistry::new(machine.wsl.clone(), store.clone());
        // Windows shells are known at once; WSL is probed in the background so it never delays the window.
        registry.start_background_refresh();
        let resources = paths.resources.clone();
        let mut options = Options::new(resources.clone());
        options.inherited = machine.env;
        Arc::new_cyclic(|weak| Core {
            sessions: SessionManager::new(
                Arc::new(Hooks { core: weak.clone() }),
                machine.backend,
                options,
            ),
            paths,
            events,
            logger,
            store,
            wsl: machine.wsl,
            registry,
            prefs,
            db: Mutex::new(db),
            ui_db: Mutex::new(ui_db),
            saved: startup,
            frozen: AtomicBool::new(false),
            env_query: EnvQuery::new(resources),
            git_sync: GitSyncService::new(Box::new(Sync(weak.clone())), true),
            file_watcher: FileWatcher::new({
                let weak = weak.clone();
                move |id, dirs| {
                    if let Some(core) = weak.upgrade() {
                        core.emit("fs:changed", json!({ "id": id, "dirs": dirs }));
                    }
                }
            }),
            attachments: Attachments::default(),
            screens: Screens::default(),
            desktop: machine.desktop,
            attached: Mutex::default(),
        })
    }

    /// Connects a tab to its git repository when its folder is new or changed, away from the caller: git is asked.
    fn follow_repo(self: &Arc<Self>, info: &SessionInfo) {
        let Some(cwd) = &info.cwd else { return };
        let here = format!("{}:{}", cwd.kind_name(), cwd.path());
        let mut attached = self.attached.lock().unwrap();
        if attached.get(&info.id) == Some(&here) {
            return;
        }
        attached.insert(info.id.clone(), here);
        drop(attached);
        let (core, id) = (Arc::downgrade(self), info.id.clone());
        std::thread::spawn(move || {
            if let Some(core) = core.upgrade() {
                core.git_sync.attach(&id);
            }
        });
    }

    pub(crate) fn db(&self) -> MutexGuard<'_, rusqlite::Connection> {
        self.db.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn ui_db(&self) -> MutexGuard<'_, rusqlite::Connection> {
        self.ui_db.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// For writes nobody waits on: a failure goes to the log.
    fn report<T>(&self, result: rusqlite::Result<T>) {
        if let Err(e) = result {
            self.logger
                .warn("database write failed", json!({ "error": e.to_string() }));
        }
    }

    pub(crate) fn emit(&self, channel: &str, payload: impl serde::Serialize) {
        match serde_json::to_value(payload) {
            Ok(v) => self.events.emit(channel, v),
            Err(e) => self.logger.error(
                "event not serialised",
                json!({ "channel": channel, "error": e.to_string() }),
            ),
        }
    }

    /// Serves one `ipcRenderer.invoke` or `ipcRenderer.send` (whose answer is ignored). `payload` is the single
    /// argument the preload passes, `null` when it passes none. May block: call it off the UI thread.
    pub fn invoke(&self, channel: &str, payload: Value) -> Result<Value, CoreError> {
        match channel.split_once(':').map(|c| c.0) {
            Some("session" | "profiles") => self.sessions_channel(channel, payload),
            _ if matches!(
                channel,
                "app:attachPaths" | "app:attachmentImage" | "app:isHandedOut"
            ) =>
            {
                self.attachment_channel(channel, payload)
            }
            Some("shell" | "app") => self.app_channel(channel, payload),
            Some("prefs" | "history" | "workspace") => self.data_channel(channel, payload),
            Some("fs") => self.files_channel(channel, payload),
            Some("git") => self.git_channel(channel, payload),
            Some("agent" | "screen") => self.attachment_channel(channel, payload),
            _ => Err(CoreError::Unknown),
        }
    }

    fn sessions_channel(&self, channel: &str, payload: Value) -> Result<Value, CoreError> {
        match channel {
            "profiles:list" => {
                #[derive(Deserialize, Default)]
                #[serde(rename_all = "camelCase", default)]
                struct A {
                    refresh_wsl: bool,
                    wait_wsl: bool,
                }
                let a: Option<A> = args(payload)?;
                let a = a.unwrap_or_default();
                if a.wait_wsl {
                    self.registry.when_wsl_ready();
                }
                answer(self.registry.refresh(a.refresh_wsl))
            }
            "session:create" => {
                let spec: SessionSpec = args(payload)?;
                check((2..=1000).contains(&spec.cols), "cols")?;
                check((1..=1000).contains(&spec.rows), "rows")?;
                check(
                    spec.title.as_ref().is_none_or(|t| t.chars().count() <= 80),
                    "title",
                )?;
                answer(self.sessions.create(spec).map_err(CoreError::Failed)?)
            }
            "session:close" => {
                let a: Id = args(payload)?;
                self.sessions.close(&a.id);
                Ok(Value::Null)
            }
            "session:rename" => {
                #[derive(Deserialize)]
                struct A {
                    id: String,
                    title: String,
                }
                let a: A = args(payload)?;
                self.sessions.rename(&a.id, &a.title);
                Ok(Value::Null)
            }
            "session:resize" => {
                #[derive(Deserialize)]
                struct A {
                    id: String,
                    cols: u16,
                    rows: u16,
                }
                let a: A = args(payload)?;
                check(
                    (2..=1000).contains(&a.cols) && (1..=1000).contains(&a.rows),
                    "size",
                )?;
                self.sessions.resize(&a.id, a.cols, a.rows);
                Ok(Value::Null)
            }
            "session:submit" => {
                #[derive(Deserialize)]
                struct A {
                    id: String,
                    command: String,
                }
                let a: A = args(payload)?;
                check(a.command.len() <= 400_000, "command")?;
                Ok(match self.sessions.submit_command(&a.id, &a.command) {
                    Ok(()) => json!({ "ok": true }),
                    Err(SubmitError::NotAtPrompt) => {
                        json!({ "ok": false, "reason": "not-at-prompt" })
                    }
                    Err(SubmitError::NoIntegration) => {
                        json!({ "ok": false, "reason": "no-integration" })
                    }
                })
            }
            "session:write" => {
                #[derive(Deserialize)]
                struct A {
                    id: String,
                    data: String,
                }
                let a: A = args(payload)?;
                self.sessions.write(&a.id, &a.data);
                Ok(Value::Null)
            }
            "session:ack" => {
                #[derive(Deserialize)]
                struct A {
                    id: String,
                    length: u64,
                }
                let a: A = args(payload)?;
                self.sessions
                    .ack(&a.id, usize::try_from(a.length).unwrap_or(usize::MAX));
                Ok(Value::Null)
            }
            "session:list" => answer(self.sessions.list()),
            "session:saved" => answer(&self.saved),
            _ => Err(CoreError::Unknown),
        }
    }

    fn app_channel(&self, channel: &str, payload: Value) -> Result<Value, CoreError> {
        match channel {
            "shell:busyIds" => answer(self.sessions.busy_ids()),
            "shell:shutdown" => {
                self.shutdown();
                Ok(Value::Null)
            }
            "shell:focus" => {
                self.git_sync.set_focused(payload["focused"] != false);
                Ok(Value::Null)
            }
            "shell:pageLoaded" => Ok(Value::Null),
            "app:logTail" => answer(self.logger.tail(200)),
            _ => Err(CoreError::Unknown),
        }
    }

    fn data_channel(&self, channel: &str, payload: Value) -> Result<Value, CoreError> {
        let failed = |e: rusqlite::Error| CoreError::Failed(e.to_string());
        let now = crate::util::now_ms();
        match channel {
            "prefs:get" => Ok(self.prefs.get()),
            "prefs:set" => self.prefs.set(&payload).map_err(CoreError::Failed),
            "history:search" => {
                #[derive(Deserialize)]
                #[serde(rename_all = "camelCase")]
                struct A {
                    session_id: String,
                    prefix: String,
                    limit: u32,
                }
                let a: A = args(payload)?;
                check((1..=500).contains(&a.limit), "limit")?;
                check(a.prefix.len() <= 4000, "prefix")?;
                let Some(info) = self.sessions.get(&a.session_id) else {
                    return Ok(json!([]));
                };
                let key = env_key_of(&info.env, info.shell);
                let cwd = info.cwd.as_ref().map(EnvPath::path);
                answer(history::search(&self.db(), &key, &a.prefix, a.limit, cwd).map_err(failed)?)
            }
            "history:clear" => {
                history::clear(&self.db()).map_err(failed)?;
                Ok(Value::Null)
            }
            "workspace:save" | "workspace:saveBlocks" => {
                #[derive(Deserialize)]
                struct A {
                    #[serde(alias = "snapshots")]
                    blocks: BTreeMap<String, String>,
                }
                let a: A = args(payload)?;
                if !self.frozen.load(Ordering::SeqCst) {
                    let mut db = self.ui_db();
                    if channel == "workspace:save" {
                        check(a.blocks.values().all(|j| j.len() <= 4_000_000), "snapshot")?;
                        workspaces::save(&mut db, &a.blocks, now).map_err(failed)?;
                    } else {
                        check(a.blocks.values().all(|j| j.len() <= 32_000_000), "blocks")?;
                        workspaces::save_blocks(&mut db, &a.blocks, now).map_err(failed)?;
                    }
                }
                Ok(Value::Null)
            }
            "workspace:load" => answer(workspaces::load_all(&self.ui_db()).map_err(failed)?),
            "workspace:loadBlocks" => {
                answer(workspaces::load_blocks(&self.ui_db()).map_err(failed)?)
            }
            "workspace:close" => {
                #[derive(Deserialize)]
                #[serde(rename_all = "camelCase")]
                struct A {
                    space_id: String,
                    name: String,
                    path: EnvPath,
                }
                let a: A = args(payload)?;
                if !self.frozen.load(Ordering::SeqCst) {
                    workspaces::close(&mut self.ui_db(), &a.space_id, &a.name, &a.path, now)
                        .map_err(failed)?;
                }
                Ok(Value::Null)
            }
            "workspace:closed" => answer(workspaces::list_closed(&self.ui_db()).map_err(failed)?),
            "workspace:reopen" => {
                #[derive(Deserialize, Default)]
                struct A {
                    id: Option<i64>,
                }
                let a: Option<A> = args(payload)?;
                let found =
                    workspaces::take(&self.ui_db(), a.unwrap_or_default().id).map_err(failed)?;
                Ok(match found {
                    Some(c) => {
                        json!({ "id": c.id, "name": c.name, "path": c.path, "json": c.json })
                    }
                    None => Value::Null,
                })
            }
            _ => Err(CoreError::Unknown),
        }
    }

    /// The app is quitting: the tabs are saved, the sessions are ended and waited for.
    pub fn shutdown(&self) {
        if self.frozen.swap(true, Ordering::SeqCst) {
            return;
        }
        let list = self.sessions.list();
        let result = saved::save_all(&mut self.db(), &list);
        self.report(result);
        self.sessions.close_all(Duration::from_secs(5));
    }
}

#[cfg(all(test, unix))]
#[path = "core_tests.rs"]
mod tests;
