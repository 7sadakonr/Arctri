//! `src/main/pty/session-manager.ts`: the terminals and what is known about each of them.
//!
//! State is behind one lock. What has to be told to the outside world is queued while the lock is held and delivered
//! by one thread, so the order is kept and a listener may call back into the manager.

use crate::detect::detect_agent_run;
use crate::osc::{self, AgentReport, OscTokenizer, OSC_AGENT_STATUS};
use crate::pty::{cleanup, PtyBackend, PtyEvents, PtyProcess, SpawnOptions};
use crate::shell::git_branch::git_branch_of;
use crate::shell::launch::{self, Env, LaunchContext, LaunchPlan};
use crate::shell::submit::submit_steps;
use crate::shell_state::{ShellStateMachine, Transition};
use crate::text::{append_recent, clean_agent_topic, strip_ansi, tail_lines};
use crate::types::*;
use crate::util::{head_utf16, hex, now_ms, random_bytes, uuid};
use indexmap::IndexMap;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

/// Start of the error `create` returns for a folder that is gone; the page recognises it by this text.
pub const FOLDER_MISSING: &str = "The folder no longer exists";

#[derive(Debug, Clone, PartialEq)]
pub struct FinishedCommand {
    pub session_id: String,
    pub profile_id: String,
    pub command: String,
    pub cwd: Option<EnvPath>,
    pub exit_code: Option<i64>,
    pub started_at: i64,
    pub ended_at: i64,
}

pub struct AgentLaunch {
    pub plan: LaunchPlan,
    pub agent_id: AgentId,
    pub title: String,
    pub env: EnvRef,
    pub summary: Option<String>,
    pub unsafe_launch: bool,
    pub capabilities: Option<Value>,
}

pub struct ShellStatusContext<'a> {
    pub id: &'a str,
    pub nonce: &'a str,
    pub env: &'a EnvRef,
    pub shell: ShellKind,
    pub space_id: Option<&'a str>,
}

/// What the manager needs from the rest of the core, and what it tells it.
pub trait SessionHooks: Send + Sync {
    fn profile(&self, id: &str) -> Option<ShellProfile>;
    fn to_posix(&self, _distro: &str, _win_path: &str) -> Option<String> {
        None
    }
    fn agent_launch(
        &self,
        _spec: &SessionSpec,
        _id: &str,
        _nonce: &str,
    ) -> Result<AgentLaunch, String> {
        Err("Agents are not available".into())
    }
    /// Extra environment for a shell tab, so agents typed into it can report their status.
    fn shell_status_env(&self, _context: ShellStatusContext) -> Option<Env> {
        None
    }
    fn extra_shell_env(&self) -> Env {
        Env::new()
    }
    fn space_env(&self, _space_id: &str) -> Env {
        Env::new()
    }
    fn wsl_branch(&self, _distro: &str, _path: &str) -> Option<String> {
        None
    }
    fn on_data(&self, id: &str, chunk: &str);
    fn on_info(&self, info: &SessionInfo);
    fn on_closed(&self, _id: &str) {}
    fn on_command(&self, _command: &FinishedCommand) {}
    /// An agent in a tab reported its own status with OSC 7501 (the tab's nonce checked).
    fn on_agent_report(&self, _id: &str, _agent: AgentId, _report: &AgentReport) {}
    /// Lifecycle and failures only; terminal data is never passed here.
    fn log(&self, _level: &str, _msg: &str, _detail: Value) {}
}

/// The process table, replaceable so tests never signal a real pid.
pub trait Processes: Send + Sync {
    fn snapshot_trees(&self, roots: &[u32]) -> HashMap<u32, Vec<cleanup::ProcRef>> {
        cleanup::snapshot_trees(roots)
    }
    fn kill_recorded(&self, procs: &[cleanup::ProcRef]) {
        cleanup::kill_recorded(procs)
    }
    fn kill_tree(&self, pid: u32) {
        cleanup::kill_tree(pid)
    }
}

pub struct SystemProcesses;
impl Processes for SystemProcesses {}

pub struct Options {
    /// The app's resources folder (integration scripts, `bin`).
    pub resources: std::path::PathBuf,
    /// The environment new shells inherit.
    pub inherited: Env,
    pub hello_timeout: Duration,
    /// How long the tab keeps a tool's label after the tool call ends.
    pub activity_hold: Duration,
    /// How often tabs without shell integration are looked at for running child programs; zero turns it off.
    pub busy_poll: Duration,
    /// How long `close` waits for the terminal to end before ending its process tree.
    pub kill_wait: Duration,
    pub processes: Arc<dyn Processes>,
}

impl Options {
    pub fn new(resources: std::path::PathBuf) -> Self {
        Self {
            resources,
            inherited: launch::process_env(),
            // PowerShell 7 can need 5+ seconds just to start, and a stopped distribution boots first.
            hello_timeout: Duration::from_secs(30),
            activity_hold: Duration::from_millis(1200),
            busy_poll: Duration::from_secs(10),
            kill_wait: Duration::from_secs(3),
            processes: Arc::new(SystemProcesses),
        }
    }
}

#[derive(Default)]
struct Latch {
    done: Mutex<bool>,
    changed: Condvar,
}

impl Latch {
    fn set(&self) {
        *self.done.lock().unwrap() = true;
        self.changed.notify_all();
    }
    fn wait(&self, limit: Duration) -> bool {
        let done = self.done.lock().unwrap();
        let (done, _) = self
            .changed
            .wait_timeout_while(done, limit, |d| !*d)
            .unwrap();
        *done
    }
}

struct Session {
    info: SessionInfo,
    pty: Option<Arc<dyn PtyProcess>>,
    tokenizer: OscTokenizer,
    sm: ShellStateMachine,
    anomalies: u32,
    /// The profile has shell integration, so a late `hello` is still welcome.
    expects_hello: bool,
    exited: Arc<Latch>,
    exited_flag: bool,
    closing: bool,
    /// A tab without block integration cannot say when a command runs; a program below its shell is the sign.
    has_children: bool,
    /// The pending return to the session's name once a tool call is over (see `set_activity`).
    activity_timer: Option<u64>,
    /// The name a title is built from: the profile's label.
    title_base: String,
    /// The folder the session was asked to start in (only for the log).
    start_cwd: Option<String>,
    /// The latest output of an agent tab, for an agent that reads another agent.
    recent: Option<String>,
}

enum Effect {
    Info(Box<SessionInfo>),
    Command(FinishedCommand),
    Report(String, AgentId, AgentReport),
    Closed(String),
    Barrier(mpsc::Sender<()>),
}

struct Inner {
    sessions: IndexMap<String, Session>,
    effects: mpsc::Sender<Effect>,
    next_timer: u64,
}

impl Inner {
    fn emit(&self, id: &str) {
        if let Some(s) = self.sessions.get(id) {
            let _ = self.effects.send(Effect::Info(Box::new(s.info.clone())));
        }
    }
}

pub struct SessionManager {
    hooks: Arc<dyn SessionHooks>,
    backend: Arc<dyn PtyBackend>,
    options: Options,
    inner: Mutex<Inner>,
    /// Closed when the manager is shut down: the busy poll ends.
    stop: Arc<Latch>,
    busy_started: std::sync::Once,
}

#[derive(Debug, PartialEq, Eq)]
pub enum SubmitError {
    NotAtPrompt,
    NoIntegration,
}

/// The folder an agent tab is in: where its process starts. For WSL that is the Linux folder asked for.
fn agent_folder(asked: Option<&EnvPath>, env: &EnvRef, spawned_in: &str) -> Option<EnvPath> {
    match env {
        EnvRef::Wsl { distro } => match asked {
            Some(p @ EnvPath::Wsl { distro: d, .. }) if d == distro => Some(p.clone()),
            _ => None,
        },
        _ => Some(EnvPath::of(env, spawned_in)),
    }
}

impl SessionManager {
    pub fn new(
        hooks: Arc<dyn SessionHooks>,
        backend: Arc<dyn PtyBackend>,
        options: Options,
    ) -> Arc<Self> {
        let (effects, queue) = mpsc::channel();
        let listener = hooks.clone();
        std::thread::spawn(move || {
            while let Ok(effect) = queue.recv() {
                match effect {
                    Effect::Info(i) => listener.on_info(&i),
                    Effect::Command(c) => listener.on_command(&c),
                    Effect::Report(id, agent, r) => listener.on_agent_report(&id, agent, &r),
                    Effect::Closed(id) => listener.on_closed(&id),
                    Effect::Barrier(tx) => drop(tx.send(())),
                }
            }
        });
        Arc::new(Self {
            hooks,
            backend,
            options,
            inner: Mutex::new(Inner {
                sessions: IndexMap::new(),
                effects,
                next_timer: 0,
            }),
            stop: Arc::default(),
            busy_started: std::sync::Once::new(),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Returns once everything queued so far has been delivered.
    pub fn flush(&self) {
        let (tx, rx) = mpsc::channel();
        let _ = self.lock().effects.send(Effect::Barrier(tx));
        let _ = rx.recv_timeout(Duration::from_secs(10));
    }

    pub fn list(&self) -> Vec<SessionInfo> {
        self.lock()
            .sessions
            .values()
            .map(|s| s.info.clone())
            .collect()
    }

    pub fn get(&self, id: &str) -> Option<SessionInfo> {
        self.lock().sessions.get(id).map(|s| s.info.clone())
    }

    /// Work is running in the tab: an agent, a command in a tab with blocks, or a program below the shell.
    fn busy(s: &Session) -> bool {
        if s.info.state != SessionState::Running {
            return false;
        }
        if s.info.kind == SessionKind::Agent {
            return true;
        }
        if s.info.integration == IntegrationStatus::Active {
            s.info.phase == ShellPhase::Executing
        } else {
            s.has_children
        }
    }

    pub fn is_busy(&self, id: &str) -> bool {
        self.lock().sessions.get(id).is_some_and(Self::busy)
    }

    pub fn busy_ids(&self) -> Vec<String> {
        self.lock()
            .sessions
            .iter()
            .filter(|(_, s)| Self::busy(s))
            .map(|(id, _)| id.clone())
            .collect()
    }

    fn watch_busy(self: &Arc<Self>) {
        let every = self.options.busy_poll;
        if every.is_zero() {
            return;
        }
        self.busy_started.call_once(|| {
            let weak = Arc::downgrade(self);
            let stop = self.stop.clone();
            std::thread::spawn(move || {
                while !stop.wait(every) {
                    let Some(me) = weak.upgrade() else { return };
                    me.poll_children();
                }
            });
        });
    }

    fn poll_children(&self) {
        let watched: Vec<(String, u32)> = self
            .lock()
            .sessions
            .iter()
            .filter(|(_, s)| {
                s.info.kind == SessionKind::Shell
                    && s.info.state == SessionState::Running
                    && s.info.integration != IntegrationStatus::Active
                    && !s.exited_flag
            })
            .filter_map(|(id, s)| Some((id.clone(), s.pty.as_ref()?.pid())))
            .filter(|(_, pid)| *pid != 0)
            .collect();
        if watched.is_empty() {
            return;
        }
        let roots: Vec<u32> = watched.iter().map(|w| w.1).collect();
        let trees = self.options.processes.snapshot_trees(&roots);
        let mut inner = self.lock();
        for (id, pid) in watched {
            if let Some(s) = inner.sessions.get_mut(&id) {
                s.has_children = trees.get(&pid).map_or(0, Vec::len) > 1;
            }
        }
    }

    /// Reads the branch of the tab's folder again (after a commit or a switch made outside the shell).
    pub fn refresh_branch(self: &Arc<Self>, id: &str) {
        let mut inner = self.lock();
        let cwd = inner.sessions.get(id).and_then(|s| s.info.cwd.clone());
        if let Some(cwd) = cwd {
            self.resolve_branch(&mut inner, id, cwd);
        }
    }

    fn resolve_branch(self: &Arc<Self>, inner: &mut Inner, id: &str, cwd: EnvPath) {
        match cwd {
            EnvPath::Wsl { distro, path } => {
                // asking the distribution takes a while: not under the lock
                let weak = Arc::downgrade(self);
                let id = id.to_string();
                std::thread::spawn(move || {
                    let Some(me) = weak.upgrade() else { return };
                    let branch = me.hooks.wsl_branch(&distro, &path);
                    Self::set_branch(&mut me.lock(), &id, &path, branch);
                });
            }
            other => {
                let branch = git_branch_of(other.path());
                Self::set_branch(inner, id, other.path(), branch);
            }
        }
    }

    fn set_branch(inner: &mut Inner, id: &str, path: &str, branch: Option<String>) {
        let Some(s) = inner.sessions.get_mut(id) else {
            return;
        };
        if s.info.cwd.as_ref().map(EnvPath::path) != Some(path) || s.info.git_branch == branch {
            return;
        }
        s.info.git_branch = branch;
        inner.emit(id);
    }

    /// What the agent is doing now, shown as the name of its tab; `None` when the tool call is over. Going back to the
    /// session's name is held for a moment, so the tab does not flicker between two tool calls that follow each other.
    pub fn set_activity(self: &Arc<Self>, id: &str, activity: Option<&str>) {
        let mut inner = self.lock();
        inner.next_timer += 1;
        let timer = inner.next_timer;
        let Some(s) = inner.sessions.get_mut(id) else {
            return;
        };
        let Some(activity) = activity else {
            if s.info.agent_activity.is_none() || s.activity_timer.is_some() {
                return;
            }
            s.activity_timer = Some(timer);
            let weak = Arc::downgrade(self);
            let (id, hold) = (id.to_string(), self.options.activity_hold);
            std::thread::spawn(move || {
                std::thread::sleep(hold);
                let Some(me) = weak.upgrade() else { return };
                let mut inner = me.lock();
                let Some(s) = inner.sessions.get_mut(&id) else {
                    return;
                };
                if s.activity_timer != Some(timer) {
                    return;
                }
                s.activity_timer = None;
                if s.info.agent_activity.take().is_some() {
                    inner.emit(&id);
                }
            });
            return;
        };
        s.activity_timer = None;
        if s.info.agent_activity.as_deref() == Some(activity) || !s.info.has_agent() {
            return;
        }
        s.info.agent_activity = Some(activity.to_string());
        inner.emit(id);
    }

    /// Sets or clears the conversation title reported by an agent.
    pub fn set_topic(&self, id: &str, topic: Option<&str>) {
        let mut inner = self.lock();
        let Some(s) = inner.sessions.get_mut(id) else {
            return;
        };
        let next = topic.filter(|t| !t.is_empty()).map(String::from);
        if !s.info.has_agent() || next == s.info.agent_topic {
            return;
        }
        s.info.agent_topic = next;
        inner.emit(id);
    }

    /// What an agent tab printed most recently as text, for when the page has no screen to read.
    pub fn recent_text(&self, id: &str, lines: usize) -> Option<String> {
        let inner = self.lock();
        let recent = inner.sessions.get(id)?.recent.as_ref()?;
        Some(tail_lines(&strip_ansi(recent), lines))
    }

    /// A folder that is gone makes the shell start and die at once with no reason, so the folder is looked at first.
    /// Only "not there" counts as gone: a folder that cannot be read is left to the shell, but logged.
    fn check_folder(&self, cwd: Option<&EnvPath>) -> Result<(), String> {
        // a WSL folder is read through a share that cannot be trusted to answer
        let Some(cwd) = cwd.filter(|c| !matches!(c, EnvPath::Wsl { .. })) else {
            return Ok(());
        };
        let path = cwd.path();
        let gone = match std::fs::metadata(path) {
            Ok(m) => !m.is_dir(),
            Err(e) => {
                use std::io::ErrorKind::{NotADirectory, NotFound};
                let gone = matches!(e.kind(), NotFound | NotADirectory);
                if !gone {
                    let detail = json!({ "path": path, "code": e.to_string() });
                    self.hooks.log("warn", "folder not accessible", detail);
                }
                gone
            }
        };
        if gone {
            self.hooks
                .log("warn", "folder missing", json!({ "path": path }));
            return Err(format!("{FOLDER_MISSING}: {path}"));
        }
        Ok(())
    }

    fn base_info(
        id: &str,
        nonce: &str,
        spec: &SessionSpec,
        env: EnvRef,
        shell: ShellKind,
        title: String,
    ) -> SessionInfo {
        SessionInfo {
            id: id.into(),
            title,
            title_source: if spec.title.as_deref().is_some_and(|t| !t.is_empty()) {
                TitleSource::User
            } else {
                TitleSource::Auto
            },
            profile_id: spec.profile_id.clone(),
            env,
            shell,
            kind: SessionKind::Shell,
            agent_id: None,
            space_id: spec.space_id.clone(),
            placement: spec.placement.clone(),
            presentation: Presentation::Classic,
            integration: IntegrationStatus::Unavailable,
            phase: ShellPhase::Unknown,
            cwd: None,
            git_branch: None,
            pid: 0,
            state: SessionState::Starting,
            exit: None,
            nonce: nonce.into(),
            launch_note: None,
            running_agent: None,
            agent_topic: None,
            agent_activity: None,
            launch_summary: None,
            unsafe_launch: None,
            agent_caps: None,
            created_at: now_ms(),
        }
    }

    pub fn create(self: &Arc<Self>, spec: SessionSpec) -> Result<SessionInfo, String> {
        self.check_folder(spec.cwd.as_ref())?;
        let id = uuid();
        let nonce = hex(&random_bytes::<12>());
        let mut integration_wanted = false;
        let (mut plan, info, title_base) = if spec.kind == SessionKind::Agent {
            let a = self.hooks.agent_launch(&spec, &id, &nonce)?;
            let mut info = Self::base_info(
                &id,
                &nonce,
                &spec,
                a.env.clone(),
                ShellKind::Other,
                a.title.clone(),
            );
            info.agent_id = Some(a.agent_id);
            info.kind = SessionKind::Agent;
            info.cwd = agent_folder(spec.cwd.as_ref(), &a.env, &a.plan.cwd);
            info.launch_summary = a.summary;
            info.unsafe_launch = a.unsafe_launch.then_some(true);
            info.agent_caps = a.capabilities;
            info.launch_note = a.plan.note.clone();
            (a.plan, info, a.title)
        } else {
            let profile = self
                .hooks
                .profile(&spec.profile_id)
                .ok_or_else(|| format!("Unknown profile: {}", spec.profile_id))?;
            let blocks = profile.integration == Integration::Blocks
                && spec.presentation.unwrap_or(Presentation::Blocks) == Presentation::Blocks;
            let to_posix = |d: &str, p: &str| self.hooks.to_posix(d, p);
            let mut plan = launch::build_shell_launch(
                &profile,
                &LaunchContext {
                    session_id: &id,
                    nonce: &nonce,
                    blocks,
                    cwd: spec.cwd.as_ref(),
                    resources: &self.options.resources,
                    inherited: &self.options.inherited,
                    to_posix: &to_posix,
                },
            )?;
            if profile.integration == Integration::Blocks {
                let extra = self.hooks.shell_status_env(ShellStatusContext {
                    id: &id,
                    nonce: &nonce,
                    env: &profile.env,
                    shell: profile.shell,
                    space_id: spec.space_id.as_deref(),
                });
                if let Some(extra) = extra {
                    add_env(&mut plan.env, extra, &profile.env);
                }
            }
            let title = spec.title.clone().unwrap_or_else(|| profile.label.clone());
            let mut info = Self::base_info(
                &id,
                &nonce,
                &spec,
                profile.env.clone(),
                profile.shell,
                title,
            );
            info.profile_id = profile.id.clone();
            if blocks {
                info.presentation = Presentation::Blocks;
            }
            integration_wanted = profile.integration == Integration::Blocks;
            if integration_wanted {
                info.integration = IntegrationStatus::Pending;
            }
            info.launch_note = plan.note.clone();
            (plan, info, profile.label)
        };

        // every session keeps the agents on the main screen when the user wants it
        add_env(&mut plan.env, self.hooks.extra_shell_env(), &info.env);
        if let Some(space) = &spec.space_id {
            add_env(&mut plan.env, self.hooks.space_env(space), &info.env);
        }

        let exited = Arc::new(Latch::default());
        {
            let mut inner = self.lock();
            let cwd = info.cwd.clone();
            inner.sessions.insert(
                id.clone(),
                Session {
                    info: info.clone(),
                    pty: None,
                    tokenizer: OscTokenizer::default(),
                    sm: ShellStateMachine::default(),
                    anomalies: 0,
                    expects_hello: integration_wanted,
                    exited,
                    exited_flag: false,
                    closing: false,
                    has_children: false,
                    activity_timer: None,
                    title_base,
                    start_cwd: spec.cwd.as_ref().map(|c| c.path().to_string()),
                    recent: None,
                },
            );
            // a shell reports its folder at every prompt; an agent never does, so its branch is looked up here
            if let Some(cwd) = cwd {
                self.resolve_branch(&mut inner, &id, cwd);
            }
        }
        self.watch_busy();

        let spawned = self.backend.spawn(
            SpawnOptions {
                file: plan.file,
                args: plan.args,
                cwd: plan.cwd,
                env: plan.env,
                cols: spec.cols,
                rows: spec.rows,
                tag: id.clone(),
            },
            self.events(&id),
        );
        let mut inner = self.lock();
        let Some(s) = inner.sessions.get_mut(&id) else {
            return Err("The session was closed while it was starting".into());
        };
        match spawned {
            Ok(pty) => {
                let pty: Arc<dyn PtyProcess> = pty.into();
                s.pty = Some(pty.clone());
                s.info.pid = pty.pid();
                if !s.exited_flag {
                    s.info.state = SessionState::Running;
                    if integration_wanted && s.info.integration == IntegrationStatus::Pending {
                        self.expect_hello(&id);
                    }
                }
            }
            Err(message) => {
                self.hooks.log(
                    "error",
                    "pty spawn failed",
                    json!({ "session": id, "shell": s.info.shell, "message": message }),
                );
                s.info.state = SessionState::Failed;
                s.info.exit = Some(ExitInfo {
                    code: None,
                    reason: Some(message),
                });
                s.exited_flag = true;
                s.exited.set();
            }
        }
        inner.emit(&id);
        inner
            .sessions
            .get(&id)
            .map(|s| s.info.clone())
            .ok_or_else(|| "session lost".into())
    }

    fn events(self: &Arc<Self>, id: &str) -> PtyEvents {
        let (data, exit): (Weak<Self>, Weak<Self>) = (Arc::downgrade(self), Arc::downgrade(self));
        let (data_id, exit_id) = (id.to_string(), id.to_string());
        PtyEvents {
            on_data: Box::new(move |chunk| {
                if let Some(me) = data.upgrade() {
                    me.handle_data(&data_id, &chunk);
                }
            }),
            on_exit: Box::new(move |code| {
                if let Some(me) = exit.upgrade() {
                    me.handle_exit(&exit_id, code);
                }
            }),
        }
    }

    /// Takes over a terminal that kept running without the app (the background process held it). `attach` follows
    /// it: what was on its screen comes through the events first, then the output after it.
    pub fn adopt(
        self: &Arc<Self>,
        stored: SessionInfo,
        attach: impl FnOnce(PtyEvents) -> Option<Box<dyn PtyProcess>>,
    ) -> Option<SessionInfo> {
        let id = stored.id.clone();
        let mut info = stored;
        if info.state == SessionState::Starting {
            info.state = SessionState::Running;
        }
        let mut sm = ShellStateMachine::default();
        if matches!(
            info.integration,
            IntegrationStatus::Active | IntegrationStatus::Degraded
        ) {
            let command = info.running_agent.as_ref().map(|r| r.command.as_str());
            sm.resume(info.phase, now_ms(), command.unwrap_or_default());
        }
        sm.blocks_capable = info.integration == IntegrationStatus::Active;
        self.lock().sessions.insert(
            id.clone(),
            Session {
                title_base: info.title.clone(),
                start_cwd: info.cwd.as_ref().map(|c| c.path().to_string()),
                info,
                pty: None,
                tokenizer: OscTokenizer::default(),
                sm,
                anomalies: 0,
                expects_hello: false,
                exited: Arc::default(),
                exited_flag: false,
                closing: false,
                has_children: false,
                activity_timer: None,
                recent: None,
            },
        );
        self.watch_busy();
        let pty = attach(self.events(&id));
        let mut inner = self.lock();
        let Some(pty) = pty else {
            inner.sessions.shift_remove(&id);
            return None;
        };
        let s = inner.sessions.get_mut(&id)?;
        if pty.pid() != 0 {
            s.info.pid = pty.pid();
        }
        s.pty = Some(pty.into());
        inner.emit(&id);
        inner.sessions.get(&id).map(|s| s.info.clone())
    }

    /// The app is going away and the terminals stay: nothing is ended, and nobody is told.
    pub fn detach_all(&self) {
        self.stop.set();
        self.flush();
    }

    fn expect_hello(self: &Arc<Self>, id: &str) {
        let weak = Arc::downgrade(self);
        let (id, limit) = (id.to_string(), self.options.hello_timeout);
        std::thread::spawn(move || {
            std::thread::sleep(limit);
            let Some(me) = weak.upgrade() else { return };
            let mut inner = me.lock();
            let Some(s) = inner.sessions.get_mut(&id) else {
                return;
            };
            if !s.exited_flag
                && !s.sm.hello_seen
                && s.info.integration == IntegrationStatus::Pending
            {
                s.info.integration = IntegrationStatus::Unavailable;
                inner.emit(&id);
            }
        });
    }

    fn handle_data(self: &Arc<Self>, id: &str, data: &str) {
        self.hooks.on_data(id, data);
        let mut inner = self.lock();
        let effects = inner.effects.clone();
        let Some(s) = inner.sessions.get_mut(id) else {
            return;
        };
        if s.info.has_agent() {
            append_recent(s.recent.get_or_insert_default(), data);
        }
        let mut changed = false;
        let mut new_cwd = None;
        for tok in s.tokenizer.push(data) {
            // OSC 0 / 2 is the window title: from an agent it names the subject of the session (a label only)
            if (tok.id == 0 || tok.id == 2) && s.info.has_agent() {
                let topic = clean_agent_topic(&tok.payload);
                if topic != s.info.agent_topic {
                    s.info.agent_topic = topic;
                    changed = true;
                }
                continue;
            }
            if tok.id == OSC_AGENT_STATUS {
                let agent = s.info.agent_in_tab();
                let report =
                    agent.and_then(|_| osc::parse_agent_report(&tok.payload, &s.info.nonce));
                if let (Some(agent), Some(report)) = (agent, report) {
                    let _ = effects.send(Effect::Report(id.to_string(), agent, report));
                }
                continue;
            }
            let Some(ev) = osc::parse_osc(tok.id, &tok.payload, &s.info.nonce) else {
                continue;
            };
            let transition = s.sm.apply(&ev, now_ms());
            changed |= apply_transition(s, transition, &ev, &effects, &mut new_cwd);
        }
        if s.sm.phase != s.info.phase {
            s.info.phase = s.sm.phase;
            changed = true;
        }
        if let Some(cwd) = new_cwd {
            self.resolve_branch(&mut inner, id, cwd);
        }
        if changed {
            inner.emit(id);
        }
    }

    fn handle_exit(&self, id: &str, code: i64) {
        let mut inner = self.lock();
        let effects = inner.effects.clone();
        let Some(s) = inner.sessions.get_mut(id) else {
            return;
        };
        if s.exited_flag {
            return;
        }
        // the end of a session: timers stop, a running block is finished
        s.exited_flag = true;
        if let Transition::BlockFinished {
            command, ended_at, ..
        } = s.sm.closed(now_ms())
        {
            if !command.text.is_empty() {
                let _ = effects.send(Effect::Command(FinishedCommand {
                    session_id: id.to_string(),
                    profile_id: s.info.profile_id.clone(),
                    command: command.text,
                    cwd: None,
                    exit_code: None,
                    started_at: command.started_at,
                    ended_at,
                }));
            }
        }
        s.info.running_agent = None;
        s.activity_timer = None;
        s.info.agent_activity = None;
        // an agent tab keeps the subject of its last work
        if s.info.kind == SessionKind::Shell {
            s.info.agent_topic = None;
        }
        s.info.phase = ShellPhase::Unknown;
        s.info.state = SessionState::Exited;
        s.info.exit = Some(ExitInfo {
            code: Some(code),
            reason: None,
        });
        // lifetime and folder tell a shell that died at once from one that was closed
        let mut detail = json!({
            "session": id, "shell": s.info.shell, "code": code,
            "lifetimeMs": now_ms() - s.info.created_at, "closing": s.closing
        });
        if let Some(cwd) = &s.start_cwd {
            detail["cwd"] = json!(cwd);
        }
        self.hooks.log("info", "pty exited", detail);
        let (closing, latch) = (s.closing, s.exited.clone());
        // A tab the user is closing is already gone from the window; reporting the exit would bring it back.
        if !closing {
            inner.emit(id);
        }
        latch.set();
    }

    fn pty_of(&self, id: &str) -> Option<Arc<dyn PtyProcess>> {
        let inner = self.lock();
        let s = inner.sessions.get(id)?;
        if s.exited_flag {
            return None;
        }
        s.pty.clone()
    }

    pub fn write(&self, id: &str, data: &str) {
        if let Some(pty) = self.pty_of(id) {
            pty.write(head_utf16(data, 1_000_000));
        }
    }

    pub fn submit_command(&self, id: &str, command: &str) -> Result<(), SubmitError> {
        let (pty, shell, exited) = {
            let inner = self.lock();
            let s = inner.sessions.get(id).ok_or(SubmitError::NoIntegration)?;
            let pty = s
                .pty
                .clone()
                .filter(|_| !s.exited_flag)
                .ok_or(SubmitError::NoIntegration)?;
            if s.info.integration != IntegrationStatus::Active {
                return Err(SubmitError::NoIntegration);
            }
            if !matches!(s.info.phase, ShellPhase::Prompt | ShellPhase::Editing) {
                return Err(SubmitError::NotAtPrompt);
            }
            (pty, s.info.shell, s.exited.clone())
        };
        let mut steps = submit_steps(shell, command).into_iter();
        if let Some((first, _)) = steps.next() {
            pty.write(&first);
        }
        let later: Vec<_> = steps.collect();
        if !later.is_empty() {
            std::thread::spawn(move || {
                for (data, delay) in later {
                    if exited.wait(delay) {
                        return;
                    }
                    pty.write(&data);
                }
            });
        }
        Ok(())
    }

    pub fn ack(&self, id: &str, length: usize) {
        // the terminal's own flow control: also wanted while the tab is closing
        let pty = self.lock().sessions.get(id).and_then(|s| s.pty.clone());
        if let Some(pty) = pty {
            pty.ack(length);
        }
    }

    /// The window was reloaded: output sent to the old page will never be acknowledged, so a terminal paused for it
    /// reads on. An acknowledgement of everything says the same to the background process.
    pub fn reset_flow(&self, id: &str) {
        self.ack(id, usize::MAX);
    }

    pub fn resize(&self, id: &str, cols: u16, rows: u16) {
        if let Some(pty) = self.pty_of(id) {
            pty.resize(cols, rows);
        }
    }

    pub fn rename(&self, id: &str, title: &str) {
        let mut inner = self.lock();
        let Some(s) = inner.sessions.get_mut(id) else {
            return;
        };
        let t = head_utf16(title.trim(), 80);
        if t.is_empty() {
            s.info.title_source = TitleSource::Auto;
        } else {
            s.info.title = t.to_string();
            s.info.title_source = TitleSource::User;
        }
        inner.emit(id);
    }

    pub fn close(&self, id: &str) {
        self.close_with(id, None);
    }

    fn close_with(&self, id: &str, recorded: Option<Vec<cleanup::ProcRef>>) {
        let (pty, exited, exited_flag) = {
            let mut inner = self.lock();
            let Some(s) = inner.sessions.get_mut(id) else {
                return;
            };
            s.closing = true;
            (s.pty.clone(), s.exited.clone(), s.exited_flag)
        };
        if let Some(pty) = pty.filter(|_| !exited_flag) {
            let pid = pty.pid();
            let procs = &self.options.processes;
            // Children can only be found while the root is alive, so record them first.
            let tree = recorded.unwrap_or_else(|| {
                if pid == 0 {
                    Vec::new()
                } else {
                    procs
                        .snapshot_trees(&[pid])
                        .remove(&pid)
                        .unwrap_or_default()
                }
            });
            pty.kill();
            if !exited.wait(self.options.kill_wait) {
                self.hooks.log(
                    "warn",
                    "pty did not exit after kill; ending its process tree",
                    json!({ "session": id, "pid": pid }),
                );
                procs.kill_tree(pid);
                exited.wait(Duration::from_secs(1));
            }
            // Whatever survived the console closing is ended explicitly.
            procs.kill_recorded(&tree);
        }
        let mut inner = self.lock();
        if inner.sessions.shift_remove(id).is_some() {
            let _ = inner.effects.send(Effect::Closed(id.to_string()));
        }
    }

    pub fn close_all(self: &Arc<Self>, limit: Duration) {
        self.stop.set();
        let deadline = Instant::now() + limit;
        let live: Vec<(String, u32)> = self
            .lock()
            .sessions
            .iter()
            .map(|(id, s)| {
                let pid = s.pty.as_ref().filter(|_| !s.exited_flag).map(|p| p.pid());
                (id.clone(), pid.unwrap_or(0))
            })
            .collect();
        let roots: Vec<u32> = live.iter().map(|l| l.1).filter(|&p| p != 0).collect();
        // one look at the process table for all sessions
        let mut trees = self.options.processes.snapshot_trees(&roots);
        let (done, finished) = mpsc::channel();
        for (id, pid) in &live {
            let (me, done, id) = (self.clone(), done.clone(), id.clone());
            let tree = trees.remove(pid).unwrap_or_default();
            std::thread::spawn(move || {
                me.close_with(&id, Some(tree));
                let _ = done.send(());
            });
        }
        drop(done);
        for _ in &live {
            let left = deadline.saturating_duration_since(Instant::now());
            if finished.recv_timeout(left).is_err() {
                break;
            }
        }
        // What is still alive is ended now rather than being left behind when the process exits.
        let left: Vec<(String, u32)> = self
            .lock()
            .sessions
            .iter()
            .filter(|(_, s)| !s.exited_flag)
            .filter_map(|(id, s)| Some((id.clone(), s.pty.as_ref()?.pid())))
            .filter(|(_, pid)| *pid != 0)
            .collect();
        for (id, pid) in left {
            self.hooks.log(
                "warn",
                "closing did not finish in time; ending the process tree",
                json!({ "session": id, "pid": pid }),
            );
            self.options.processes.kill_tree(pid);
        }
        self.flush();
    }
}

fn add_env(env: &mut Env, extra: Env, target: &EnvRef) {
    if extra.is_empty() {
        return;
    }
    let names: Vec<String> = extra.keys().cloned().collect();
    env.extend(extra);
    if matches!(target, EnvRef::Wsl { .. }) {
        launch::forward_to_wsl(env, names.iter().map(String::as_str));
    }
}

fn apply_transition(
    s: &mut Session,
    transition: Transition,
    ev: &osc::ShellEvent,
    effects: &mpsc::Sender<Effect>,
    new_cwd: &mut Option<EnvPath>,
) -> bool {
    let mut changed = false;
    let hello = matches!(ev, osc::ShellEvent::Hello { .. });
    // A hello that arrives after the timeout is accepted too, so the tab recovers by itself.
    if hello
        && (s.info.integration == IntegrationStatus::Pending
            || (s.info.integration == IntegrationStatus::Unavailable && s.expects_hello))
    {
        s.info.integration = if s.sm.blocks_capable {
            IntegrationStatus::Active
        } else {
            IntegrationStatus::Unavailable
        };
        changed = true;
    }
    // A WSL tab chooses between zsh and bash when it starts: show the one that is running.
    if hello && s.info.kind == SessionKind::Shell && matches!(s.info.env, EnvRef::Wsl { .. }) {
        if let Some(real @ (ShellKind::Zsh | ShellKind::Bash)) = s.sm.hello_shell {
            if real != s.info.shell {
                s.info.shell = real;
                changed = true;
            }
        }
    }
    if let osc::ShellEvent::Cwd { .. } = ev {
        if let Some(raw) = s.sm.cwd.clone().filter(|c| !c.is_empty()) {
            if s.info.cwd.as_ref().map(EnvPath::path) != Some(raw.as_str()) {
                s.info.cwd = Some(EnvPath::of(&s.info.env, raw.clone()));
                if s.info.title_source == TitleSource::Auto && s.info.kind == SessionKind::Shell {
                    let trimmed = raw.trim_end_matches(['\\', '/']);
                    let leaf = trimmed
                        .rsplit(['\\', '/'])
                        .next()
                        .filter(|l| !l.is_empty())
                        .unwrap_or(&raw);
                    s.info.title = format!("{} · {leaf}", s.title_base);
                }
                *new_cwd = s.info.cwd.clone();
                changed = true;
            }
        }
    }
    match transition {
        Transition::BlockStarted(command) if s.info.kind == SessionKind::Shell => {
            let run = detect_agent_run(&command.text, command.expanded.as_deref(), s.info.shell);
            if let Some(run) = run {
                s.info.running_agent = Some(RunningAgent {
                    agent_id: run.agent_id,
                    started_at: command.started_at,
                    command: command.text,
                    via_alias: run.via_alias.map(|name| ViaAlias { name }),
                });
                changed = true;
            }
        }
        Transition::Anomaly(_) => {
            s.anomalies += 1;
            if s.anomalies >= 3 && s.info.integration == IntegrationStatus::Active {
                s.info.integration = IntegrationStatus::Degraded;
                changed = true;
            }
        }
        Transition::BlockFinished {
            command,
            exit_code,
            ended_at,
        } => {
            if s.info.running_agent.take().is_some() {
                s.info.agent_topic = None;
                s.activity_timer = None;
                s.info.agent_activity = None;
                changed = true;
            }
            if !command.text.is_empty() {
                let _ = effects.send(Effect::Command(FinishedCommand {
                    session_id: s.info.id.clone(),
                    profile_id: s.info.profile_id.clone(),
                    command: command.text,
                    cwd: s.info.cwd.clone(),
                    exit_code,
                    started_at: command.started_at,
                    ended_at,
                }));
            }
        }
        _ => {}
    }
    changed
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
