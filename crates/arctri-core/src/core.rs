//! The running core: what `src/main/index.ts` wires together, and the channels of `src/main/ipc/register.ts`.

use crate::agents::launch::{is_safe_hook_path, shell_status_env, ShellStatusInput};
use crate::agents::manager::{AgentManager, LaunchContext, Settings};
use crate::agents::parse::{Source, State as AgentState};
use crate::agents::status::{Status, StatusDeps, StatusService};
use crate::agents::team::{SubagentEvent, TaskEvent, TeamMember, TeamTask};
use crate::agents::teams::{read_teams, Tab, TeamDeps, TeamWatcher};
use crate::agents::transcript::read_transcript_file;
use crate::attachments::Attachments;
use crate::completion::{self, CompletionDeps, CompletionEngine};
use crate::core_agents::home_of;
use crate::core_daemon::Background;
use crate::core_spaces::{SpaceLink, ToolLink};
use crate::desktop::{Desktop, SystemDesktop};
use crate::env_query::{DirEntry, EnvQuery};
use crate::file_watcher::FileWatcher;
use crate::git::sync::{Activity, GitSyncService, SyncDeps};
use crate::log::Logger;
use crate::osc::AgentReport;
use crate::persistence::prefs::PrefsStore;
use crate::persistence::{backup, db, history, sessions as saved, workspaces};
use crate::pty::{NativeBackend, PtyBackend};
use crate::screens::Screens;
use crate::session::{
    AgentLaunch, FinishedCommand, Options, SessionHooks, SessionManager, ShellStatusContext,
    SubmitError,
};
use crate::shell::launch::Env;
use crate::shell::registry::ProfileRegistry;
use crate::spaces::server::McpServer;
use crate::spaces::service::SpaceService;
use crate::store::Store;
use crate::types::*;
use crate::wsl::{Wsl, WslManager};
use crate::{CoreError, EventSink, Paths};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

/// The parts of the machine a test replaces.
pub struct Machine {
    pub desktop: Arc<dyn Desktop>,
    pub backend: Arc<dyn PtyBackend>,
    pub wsl: Arc<dyn Wsl>,
    /// The environment new shells inherit.
    pub env: crate::shell::launch::Env,
    /// The program and arguments that start the background process (this executable and `--arctri-daemon`);
    /// `None` keeps every terminal inside the app.
    pub daemon: Option<Vec<String>>,
}

/// This executable started again as the daemon. Not for the installer's or the release check's run: those must
/// not take the terminals of the app the person is using.
fn own_daemon_command() -> Option<Vec<String>> {
    let checking = std::env::args().any(|a| a == "--install-agent-skills")
        || std::env::var_os("ARCTRI_SMOKE_OUT").is_some();
    let exe = std::env::current_exe().ok()?;
    let flag = "--arctri-daemon".to_string();
    (!checking).then(|| vec![exe.to_string_lossy().into_owned(), flag])
}

impl Default for Machine {
    fn default() -> Self {
        Self {
            desktop: Arc::new(SystemDesktop),
            backend: Arc::new(NativeBackend),
            wsl: Arc::new(WslManager::default()),
            env: crate::shell::launch::process_env(),
            daemon: own_daemon_command(),
        }
    }
}

pub struct Core {
    pub paths: Paths,
    pub events: Arc<dyn EventSink>,
    pub logger: Arc<Logger>,
    pub store: Arc<Store>,
    pub wsl: Arc<dyn Wsl>,
    /// The environment new shells inherit (the person's home, for the agents' own files).
    pub(crate) env: crate::shell::launch::Env,
    pub(crate) skills_checked: AtomicBool,
    pub registry: Arc<ProfileRegistry>,
    pub sessions: Arc<SessionManager>,
    pub prefs: PrefsStore,
    /// `arctri.db`: history, saved tabs, Spaces.
    db: Mutex<rusqlite::Connection>,
    /// `ui.db`: layouts, closed workspaces, command blocks.
    ui_db: Mutex<rusqlite::Connection>,
    /// The list of workspaces came from disk. When it did not (the database is broken, held or new after a
    /// repair), a layout without a workspace here is not proof that the workspace is gone.
    spaces_read: bool,
    /// The shell tabs the previous run left.
    saved: Vec<saved::SavedSession>,
    /// Once the sessions are being ended, what the page still reports is no longer what the person left.
    frozen: AtomicBool,
    pub env_query: EnvQuery,
    pub agents: AgentManager,
    pub agent_status: Arc<StatusService>,
    pub git_sync: Arc<GitSyncService>,
    /// The teammates and subagents of the Claude Code sessions in tabs.
    pub teams: Arc<TeamWatcher>,
    pub file_watcher: FileWatcher,
    pub attachments: Attachments,
    pub screens: Screens,
    completion: CompletionEngine,
    pub spaces: Arc<SpaceService>,
    /// The server agents hand work over through (MCP and the `arctri` command).
    pub mcp: McpServer,
    /// The process that holds the terminals, when there is one.
    background: Background,
    pub(crate) last_notify: Mutex<HashMap<String, Instant>>,
    pub(crate) me: Weak<Core>,
    pub(crate) desktop: Arc<dyn Desktop>,
    /// The folder each tab was last connected to git from.
    attached: Mutex<BTreeMap<String, String>>,
}

/// The database, and whether it is the one that was on disk.
fn open_db(
    logger: &Logger,
    file: std::path::PathBuf,
    migrations: &[&str],
) -> (rusqlite::Connection, bool) {
    match db::open(&file, migrations) {
        Ok((conn, recovered)) => {
            if recovered {
                logger.warn(
                    "database was corrupt and has been recreated",
                    json!({ "file": file }),
                );
            }
            (conn, !recovered)
        }
        Err(e) => {
            // the app still works, it just keeps nothing this time
            logger.error(
                "database could not be opened",
                json!({ "file": file, "error": e.to_string() }),
            );
            let conn = db::memory(migrations).expect("an in-memory database");
            (conn, false)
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
            return Activity::Idle;
        }
        match self.0.upgrade().and_then(|c| c.agent_status.state_of(id)) {
            None | Some(AgentState::Unknown) => Activity::Unknown,
            Some(AgentState::Working | AgentState::NeedsApproval | AgentState::Starting) => {
                Activity::Active
            }
            Some(_) => Activity::Idle,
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

struct StatusLink(Weak<Core>);

impl StatusDeps for StatusLink {
    fn accepts_events(&self, id: &str) -> bool {
        let info = self.0.upgrade().and_then(|c| c.sessions.get(id));
        info.is_some_and(|i| i.kind == SessionKind::Agent || i.running_agent.is_some())
    }
    fn transcript_file(&self, id: &str, path: &str) -> Option<std::path::PathBuf> {
        match self.0.upgrade()?.sessions.get(id)?.env {
            EnvRef::Wsl { distro } => Some(crate::files::unc_of(&distro, path).into()),
            EnvRef::Local => Some(path.into()),
            EnvRef::Windows => None,
        }
    }
    fn activity(&self, id: &str, activity: Option<&str>) {
        if let Some(core) = self.0.upgrade() {
            core.sessions.set_activity(id, activity);
        }
    }
    fn topic(&self, id: &str, topic: Option<&str>) {
        if let Some(core) = self.0.upgrade() {
            core.sessions.set_topic(id, topic);
        }
    }
    fn changed(&self, id: &str, status: Option<&Status>) {
        if let Some(core) = self.0.upgrade() {
            core.emit("agentStatus:changed", json!({ "id": id, "status": status }));
            core.git_sync.agent_changed(id);
            core.spaces.on_status(id);
        }
    }
    fn subagent(&self, id: &str, event: &SubagentEvent) {
        if let Some(core) = self.0.upgrade() {
            core.teams.note_subagent(id, event);
        }
    }
    fn task(&self, id: &str, task: &TaskEvent) {
        if let Some(core) = self.0.upgrade() {
            core.teams.note_task(id, task);
        }
    }
    fn running(&self, id: &str, ids: &[String]) {
        if let Some(core) = self.0.upgrade() {
            core.teams.note_running(id, ids);
        }
    }
    fn interrupted(&self, id: &str) {
        if let Some(core) = self.0.upgrade() {
            core.teams.interrupt(id);
        }
    }
}

struct Teams {
    core: Weak<Core>,
    /// `~/.claude/teams`
    root: Option<std::path::PathBuf>,
}

impl TeamDeps for Teams {
    fn tabs(&self) -> Vec<Tab> {
        let Some(core) = self.core.upgrade() else {
            return Vec::new();
        };
        core.agent_status
            .list()
            .into_iter()
            .filter_map(|s| {
                let e = s.event;
                if e.agent_id != AgentId::ClaudeCode || e.state == AgentState::Exited {
                    return None;
                }
                let transcript = core
                    .agent_status
                    .transcript_path_of(&e.session_id)
                    .and_then(|p| StatusLink(self.core.clone()).transcript_file(&e.session_id, &p));
                Some(Tab {
                    agent_session_id: e.agent_session_id?,
                    id: e.session_id,
                    transcript,
                })
            })
            .collect()
    }
    fn changed(&self, id: &str, members: &[TeamMember]) {
        if let Some(core) = self.core.upgrade() {
            core.agent_status.set_team(id, members);
            core.emit("agent:team", json!({ "sessionId": id, "members": members }));
        }
    }
    fn tasks(&self, id: &str, tasks: &[TeamTask]) {
        if let Some(core) = self.core.upgrade() {
            core.emit("agent:tasks", json!({ "sessionId": id, "tasks": tasks }));
        }
    }
    fn read(&self) -> std::collections::HashMap<String, Vec<TeamMember>> {
        self.root.as_deref().map(read_teams).unwrap_or_default()
    }
}

struct Hooks {
    core: Weak<Core>,
}

/// Where suggestions come from.
struct CompletionLink(Weak<Core>);

impl CompletionDeps for CompletionLink {
    fn history(
        &self,
        key: &str,
        prefix: &str,
        limit: u32,
        cwd: &str,
    ) -> Vec<history::HistoryEntry> {
        let Some(core) = self.0.upgrade() else {
            return Vec::new();
        };
        let found = history::search(&core.db(), key, prefix, limit, Some(cwd));
        found.unwrap_or_default()
    }
    fn list_dir(&self, env: &EnvRef, dir: &str) -> Vec<DirEntry> {
        self.0
            .upgrade()
            .and_then(|c| c.env_query.list_dir(env, dir))
            .unwrap_or_default()
    }
    fn read_small_text(&self, env: &EnvRef, file: &str, max: u64) -> Option<String> {
        self.0.upgrade()?.env_query.read_small_text(env, file, max)
    }
    fn git_branches(&self, env: &EnvRef, cwd: &str) -> Vec<String> {
        self.0
            .upgrade()
            .map(|c| c.env_query.git_branches(env, cwd))
            .unwrap_or_default()
    }
    fn list_executables(&self, env: &EnvRef) -> Vec<String> {
        self.0
            .upgrade()
            .map(|c| c.env_query.list_executables(env))
            .unwrap_or_default()
    }
    fn home_dir(&self, env: &EnvRef) -> String {
        self.0
            .upgrade()
            .map(|c| c.env_query.home_dir(env))
            .unwrap_or_default()
    }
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
            core.background.remember(info);
            core.follow_status(info);
            core.follow_repo(info);
            core.emit("session:changed", info);
        }
    }
    fn agent_launch(
        &self,
        spec: &SessionSpec,
        id: &str,
        nonce: &str,
    ) -> Result<AgentLaunch, String> {
        let core = self.core.upgrade().ok_or("Arctri is quitting")?;
        let profile = core
            .registry
            .get(&spec.profile_id)
            .ok_or_else(|| format!("Unknown profile: {}", spec.profile_id))?;
        let events_dir = core.agent_status.watch(id, nonce);
        let mcp = (core.mcp.port != 0).then(|| (core.mcp.url(), core.mcp.issue(id)));
        let context = LaunchContext {
            id,
            nonce,
            events_dir: &events_dir,
            settings_path: &core.agent_status.settings_path(id),
            mcp,
        };
        match core
            .agents
            .launch(spec, &profile, &context, &core.agent_settings())
        {
            Ok(l) => {
                core.agent_status.begin(id, l.launch.agent_id, l.no_hooks);
                Ok(l.launch)
            }
            Err(e) => {
                core.agent_status.forget(id);
                Err(e)
            }
        }
    }
    fn shell_status_env(&self, c: ShellStatusContext) -> Option<Env> {
        let core = self.core.upgrade()?;
        let events_dir = core.agent_status.watch(c.id, c.nonce);
        let resources = &core.paths.resources;
        let plugin = resources.join("plugin-marketplace").join("plugin");
        let settings = core.agent_status.settings_path(c.id);
        let mcp_file = settings.with_file_name(format!("mcp-{}.json", c.id));
        let mcp = (core.mcp.port != 0).then(|| (core.mcp.url(), core.mcp.issue(c.id)));
        let input = ShellStatusInput {
            env: c.env,
            shell: c.shell,
            nonce: c.nonce,
            events_dir: &events_dir,
            settings_path: &settings,
            agy_settings_path: &core.agent_status.agy_settings_path(c.id),
            keep_main_screen: core.prefs.bool("agentNormalBuffer"),
            script: &resources.join("agent-hooks").join("arctri-hook.sh"),
            mcp: mcp
                .as_ref()
                .map(|(url, token)| (url.as_str(), token.as_str(), mcp_file.as_path())),
            plugin_dir: (core.skills().load_with_tab() && plugin.is_dir())
                .then_some(plugin.as_path()),
        };
        let env = shell_status_env(&input, &|d, p| core.wsl.to_posix(d, p));
        // a path the hooks cannot carry turns status off for every agent: say so instead of staying quiet
        if env.is_none() && input.script.to_str().is_some_and(|p| !is_safe_hook_path(p)) {
            core.logger.warn(
                "agent status is off: the hook script's path cannot be used",
                json!({ "path": input.script }),
            );
        }
        if env.is_some() {
            core.agent_status.expect_hooks(c.id);
        } else {
            core.agent_status.forget(c.id);
            let reason = if *c.env == EnvRef::Windows {
                "no-hooks-windows"
            } else {
                "no-hooks-shell"
            };
            core.agent_status.no_hooks(c.id, reason);
        }
        env
    }
    fn space_env(&self, space_id: &str) -> Env {
        self.core
            .upgrade()
            .map(|c| c.spaces.env_for(space_id).into_iter().collect())
            .unwrap_or_default()
    }
    fn extra_shell_env(&self) -> Env {
        let normal = self
            .core
            .upgrade()
            .is_some_and(|c| c.prefs.bool("agentNormalBuffer"));
        let names = [
            "CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN",
            "ARCTRI_NO_ALT_SCREEN",
        ];
        names
            .iter()
            .filter(|_| normal)
            .map(|n| (n.to_string(), "1".to_string()))
            .collect()
    }
    fn on_agent_report(&self, id: &str, agent: AgentId, report: &AgentReport) {
        if let Some(core) = self.core.upgrade() {
            core.agent_status.report(id, agent, report, Source::Osc7501);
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
            core.agent_status.forget(id);
            core.background.forget(id);
            core.mcp.revoke(id);
            core.spaces.session_closed(id);
            core.last_notify.lock().unwrap().remove(id);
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
        let (db, db_read) = open_db(
            &logger,
            paths.user_data.join("arctri.db"),
            &db::APP_MIGRATIONS,
        );
        let (ui_db, _) = open_db(&logger, paths.user_data.join("ui.db"), &db::UI_MIGRATIONS);
        let mut startup = saved::load(&db).unwrap_or_default();
        startup.retain(|s| s.kind == "shell");
        let spaces_saved = crate::persistence::spaces::load(&db);
        if let Err(e) = &spaces_saved {
            logger.error(
                "the workspaces could not be read",
                json!({ "error": e.to_string() }),
            );
        }
        let spaces_read = db_read && spaces_saved.is_ok();
        let spaces_saved = spaces_saved.unwrap_or_default();
        let background = Background::connect(&machine, &prefs, &paths.user_data, &logger);
        let backend = background.backend().unwrap_or(machine.backend);
        let registry = ProfileRegistry::new(machine.wsl.clone(), store.clone());
        // Windows shells are known at once; WSL is probed in the background so it never delays the window.
        registry.start_background_refresh();
        let resources = paths.resources.clone();
        let mut options = Options::new(resources.clone());
        let agent_env = machine.env.clone();
        let core_env = machine.env.clone();
        let home = home_of(&machine.env);
        options.inherited = machine.env;
        let events_root = paths.user_data.join("agent-events");
        let core = Arc::new_cyclic(|weak: &Weak<Core>| {
            let spaces = SpaceService::new(
                Box::new(SpaceLink {
                    core: weak.clone(),
                    saved: Mutex::new(spaces_saved),
                }),
                Default::default(),
            );
            let (mcp, mcp_error) = McpServer::start(Arc::new(ToolLink {
                core: weak.clone(),
                spaces: spaces.clone(),
            }));
            if let Some(error) = mcp_error {
                logger.error(
                    "spaces MCP server failed to start",
                    json!({ "error": error }),
                );
            }
            Core {
                spaces,
                mcp,
                last_notify: Mutex::default(),
                me: weak.clone(),
                background,
                completion: CompletionEngine::new(
                    Arc::new(CompletionLink(weak.clone())),
                    Duration::from_millis(1500),
                ),
                sessions: SessionManager::new(
                    Arc::new(Hooks { core: weak.clone() }),
                    backend,
                    options,
                ),
                paths,
                events,
                logger,
                store,
                wsl: machine.wsl.clone(),
                env: core_env,
                skills_checked: AtomicBool::new(false),
                registry,
                prefs,
                db: Mutex::new(db),
                ui_db: Mutex::new(ui_db),
                spaces_read,
                saved: startup,
                frozen: AtomicBool::new(false),
                agents: AgentManager::new(machine.wsl.clone(), resources.clone(), agent_env),
                agent_status: StatusService::new(events_root, Box::new(StatusLink(weak.clone()))),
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
                teams: TeamWatcher::new(Box::new(Teams {
                    core: weak.clone(),
                    root: home.map(|h| h.join(".claude").join("teams")),
                })),
                desktop: machine.desktop,
                attached: Mutex::default(),
            }
        });
        core.background.take_over(&core);
        core.teams.start();
        core.restore_spaces();
        core
    }

    /// Brings back the agents of the Spaces agents opened, once the shells are known.
    fn restore_spaces(&self) {
        if self.spaces.list().is_empty() {
            return;
        }
        // read now: the window may save over them while the shells are looked up
        let saved = workspaces::with_tabs(&self.ui_db());
        let core = self.me.clone();
        std::thread::spawn(move || {
            let Some(core) = core.upgrade() else { return };
            core.registry.when_wsl_ready();
            core.registry.refresh(false);
            let live = core.sessions.list().into_iter().map(|i| i.id).collect();
            core.spaces.restore(&live, &saved);
        });
    }

    fn completion_channel(&self, payload: Value) -> Result<Value, CoreError> {
        let req: completion::Request = args(payload)?;
        check(
            req.line.len() <= 40_000 && req.cursor <= 10_000,
            "completion line",
        )?;
        let info = self.sessions.get(&req.session_id);
        answer(self.completion.query(&req, info))
    }

    fn agent_settings(&self) -> Settings {
        Settings {
            overrides: self.prefs.map("agentPaths"),
            keep_main_screen: self.prefs.bool("agentNormalBuffer"),
            // not a second time while the installed plugin is current
            load_plugin: self.skills().load_with_tab(),
        }
    }

    /// The status of a tab follows its process and the agent typed into it.
    fn follow_status(&self, info: &SessionInfo) {
        let status = &self.agent_status;
        match (info.kind, info.agent_id) {
            (SessionKind::Agent, Some(agent))
                if matches!(info.state, SessionState::Exited | SessionState::Failed) =>
            {
                let code = if info.state == SessionState::Failed {
                    Some(-1)
                } else {
                    info.exit.as_ref().and_then(|e| e.code)
                };
                status.exited(&info.id, agent, code);
            }
            (SessionKind::Shell, _) => match &info.running_agent {
                None => status.clear_soon(&info.id),
                Some(running) => {
                    status.cancel_clear(&info.id);
                    if !status.has(&info.id) {
                        let reason = status.no_hooks_reason(&info.id);
                        status.begin(&info.id, running.agent_id, reason);
                    }
                }
            },
            _ => {}
        }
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
    pub(crate) fn report<T>(&self, result: rusqlite::Result<T>) {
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
            _ if matches!(
                channel,
                "agents:codexNotifications"
                    | "agents:agentSkills"
                    | "agents:antigravityHooks"
                    | "app:diagnostics"
            ) =>
            {
                self.agents_extra_channel(channel, payload)
            }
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
            Some("agents" | "agentStatus") => self.agent_channel(channel, payload),
            Some("agentTranscript") => self.transcript_channel(channel, payload),
            Some("spaces") => self.spaces_channel(channel, payload),
            Some("completion") => self.completion_channel(payload),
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
            "session:list" => {
                let list = self.sessions.list();
                // the page may have been reloaded
                for info in &list {
                    self.sessions.reset_flow(&info.id);
                }
                answer(list)
            }
            "session:saved" => answer(&self.saved),
            _ => Err(CoreError::Unknown),
        }
    }

    fn app_channel(&self, channel: &str, payload: Value) -> Result<Value, CoreError> {
        match channel {
            // closing the window ends nothing while the background process holds the terminals; "Quit and stop
            // everything" asks with `all`
            "shell:busyIds" => answer(if self.background.holds() && payload["all"] != true {
                Vec::new()
            } else {
                self.sessions.busy_ids()
            }),
            "shell:shutdown" => {
                self.shutdown(payload["endTerminals"] == true);
                Ok(Value::Null)
            }
            "shell:focus" => {
                let focused = payload["focused"] != false;
                self.git_sync.set_focused(focused);
                self.agent_status.set_focused(focused);
                Ok(Value::Null)
            }
            "shell:pageLoaded" => {
                // a reloaded window starts with no rows
                self.teams.resend();
                self.auto_install_skills();
                Ok(Value::Null)
            }
            "app:logTail" => answer(self.logger.tail(200)),
            _ => Err(CoreError::Unknown),
        }
    }

    fn agent_channel(&self, channel: &str, payload: Value) -> Result<Value, CoreError> {
        #[derive(Deserialize, Default)]
        #[serde(rename_all = "camelCase", default)]
        struct A {
            session_id: Option<String>,
            kind: String,
            refresh: bool,
        }
        let a: Option<A> = args(payload)?;
        let a = a.unwrap_or_default();
        let id = a.session_id.as_deref();
        match channel {
            "agents:detect" => Ok(self.agents.detect(a.refresh, &self.agent_settings())),
            "agentStatus:list" => answer(self.agent_status.list()),
            "agentStatus:markRead" => {
                self.agent_status.mark_read(id.filter(|i| *i != "all"));
                Ok(Value::Null)
            }
            "agentStatus:active" => {
                self.agent_status.set_active(id);
                Ok(Value::Null)
            }
            "agentStatus:input" => {
                check(matches!(a.kind.as_str(), "interrupt" | "submit"), "kind")?;
                if let Some(id) = id {
                    self.agent_status.user_input(id, a.kind == "interrupt");
                }
                Ok(Value::Null)
            }
            "agentStatus:signal" => {
                // only a tab that runs an agent may raise a signal
                let info = id.and_then(|id| self.sessions.get(id));
                if let Some(info) = info {
                    let agent = if info.kind == SessionKind::Agent {
                        info.agent_id
                    } else {
                        info.running_agent.as_ref().map(|r| r.agent_id)
                    };
                    if let Some(agent) = agent {
                        self.agent_status.terminal_signal(&info.id, agent);
                    }
                }
                Ok(Value::Null)
            }
            _ => Err(CoreError::Unknown),
        }
    }

    fn transcript_channel(&self, channel: &str, payload: Value) -> Result<Value, CoreError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct A {
            session_id: String,
            agent_id: String,
            since: Option<f64>,
        }
        if channel != "agentTranscript:read" {
            return Err(CoreError::Unknown);
        }
        let a: A = args(payload)?;
        let file = self
            .agent_status
            .subagent_transcript_file(&a.session_id, &a.agent_id);
        answer(file.and_then(|f| read_transcript_file(&f, a.since)))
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
            "workspace:load" => {
                // layouts of Spaces that no longer exist are forgotten
                if self.spaces_read {
                    let keep = self.spaces.list().into_iter().map(|s| s.id).collect();
                    workspaces::prune(&self.ui_db(), &keep).map_err(failed)?;
                }
                answer(workspaces::load_all(&self.ui_db()).map_err(failed)?)
            }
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
    /// Saves the tabs and ends every session, once. With the background process the terminals stay where they
    /// are, unless `end_terminals`.
    pub fn shutdown(&self, end_terminals: bool) {
        if self.frozen.swap(true, Ordering::SeqCst) {
            return;
        }
        let list = self.sessions.list();
        let result = saved::save_all(&mut self.db(), &list);
        self.report(result);
        if self.background.holds() && !end_terminals {
            // the last changes reach the background process first
            self.sessions.detach_all();
            self.background.detach();
        } else {
            self.sessions.close_all(Duration::from_secs(5));
            self.background.shutdown();
        }
        self.mcp.stop();
    }
}

#[cfg(all(test, unix))]
#[path = "core_tests.rs"]
pub(crate) mod tests;
