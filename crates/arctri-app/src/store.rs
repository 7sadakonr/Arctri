//! What the window shows: the state every view reads, changed only here or through the methods here.
use crate::backend::{Backend, Incoming};
use crate::i18n::t;
use crate::layout::{self, FileMode, FileTab, Layout, OpenFile, TabRef};
use crate::platform::recent;
use crate::terminal::blocks::Block;
use crate::terminal::session::{GridSize, Session};
use crate::terminal::view::{Metrics, TerminalView};
use crate::ui::viewer::{FileEvent, FileView};
use crate::windows;
use arctri_core::types::{SessionInfo, ShellProfile};
use gpui::{prelude::*, Context, Entity, EventEmitter, PromptButton, PromptLevel, Window};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

/// `src/shared/prefs.ts`. The core validates and stores; this is the window's copy.
#[derive(Clone, Debug, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Prefs {
    pub language: String,
    pub theme: String,
    pub default_profile: Option<String>,
    pub font_size: u32,
    pub cursor_style: String,
    pub ui_scale: f32,
    pub sidebar_open: bool,
    pub sidebar_view: String,
    pub file_panel_width: f32,
    pub spaces_rail_open: bool,
    pub spaces_rail_width: f32,
    pub spaces_rail_agents: f32,
    pub viewer_width: f32,
    pub scrollback: u32,
    pub agent_normal_buffer: bool,
    pub claude_plugin_auto: bool,
    pub auto_merge_worktrees: bool,
    pub task_gates: HashMap<String, String>,
    pub background_daemon: bool,
    pub conpty_mode: String,
    pub osc52: bool,
    pub history_limit: u32,
    pub agent_paths: HashMap<String, String>,
    pub agent_notifications: bool,
    pub agent_sound_attention: bool,
    pub agent_sound_done: bool,
    pub agent_toast: bool,
    pub git_auto_fetch: bool,
    pub dismissed_hints: Vec<String>,
    pub updates: UpdatePrefs,
    pub recent_projects: Vec<RecentProject>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct UpdatePrefs {
    pub auto_check: bool,
    pub channel: Option<String>,
}

impl Default for UpdatePrefs {
    fn default() -> Self {
        Self {
            auto_check: true,
            channel: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentProject {
    pub env: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub distro: Option<String>,
    pub path: String,
    pub opened_at: f64,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            language: "auto".into(),
            theme: "dark".into(),
            default_profile: None,
            font_size: 14,
            cursor_style: "bar".into(),
            ui_scale: 1.1,
            sidebar_open: true,
            sidebar_view: "files".into(),
            file_panel_width: 280.0,
            spaces_rail_open: true,
            spaces_rail_width: 220.0,
            spaces_rail_agents: 40.0,
            viewer_width: 560.0,
            scrollback: 10_000,
            agent_normal_buffer: false,
            claude_plugin_auto: true,
            auto_merge_worktrees: true,
            task_gates: HashMap::new(),
            background_daemon: false,
            conpty_mode: "bundled".into(),
            osc52: false,
            history_limit: 10_000,
            agent_paths: HashMap::new(),
            agent_notifications: true,
            agent_sound_attention: true,
            agent_sound_done: true,
            agent_toast: true,
            git_auto_fetch: true,
            dismissed_hints: Vec::new(),
            updates: UpdatePrefs::default(),
            recent_projects: Vec::new(),
        }
    }
}

/// What a new tab starts with. Everything left out is the default.
#[derive(Default)]
pub struct Launch {
    pub profile: Option<String>,
    /// The folder, as the core's `EnvPath` (`{env, path, distro?}`).
    pub cwd: Option<Value>,
    /// A command line submitted once the shell is at its prompt.
    pub command: Option<String>,
    /// Start an agent instead of a shell: the core's `AgentSpec`.
    pub agent: Option<Value>,
}

pub struct Tab {
    pub info: SessionInfo,
    pub view: Entity<TerminalView>,
    /// Output arrived while the tab was not on screen.
    pub unread: bool,
}

/// Every event of the core, for the views that follow their own channels (`agentStatus:changed`, `fs:changed`, …).
pub struct CoreEvent {
    pub channel: String,
    pub payload: Value,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Overlay {
    Palette,
    Settings,
}

pub struct Store {
    pub backend: Backend,
    pub prefs: Prefs,
    pub profiles: Vec<ShellProfile>,
    default_profile_id: Option<String>,
    /// The terminal sessions of this window.
    pub tabs: Vec<Tab>,
    /// Where every tab is. Changed through the methods here, which keep the rest in step.
    pub layout: Layout,
    /// The open files, by tab key.
    pub files: HashMap<String, Entity<FileView>>,
    /// State of the agent in each session and whether it is unread, as the core last said.
    pub agents: HashMap<String, (String, bool)>,
    /// The session in front, which the side panel and the status bar follow.
    pub active: Option<String>,
    pub overlay: Option<Overlay>,
    /// What went wrong last, shown until the next tab opens.
    pub error: Option<String>,
    /// A window a tab was moved to: no workspaces column, and its tabs end with it.
    pub aux: bool,
    /// Sessions whose tab stays at the left and is not closed with the others.
    pub pinned: HashSet<String>,
    /// The session whose tab title is being typed.
    pub renaming: Option<String>,
    metrics: Metrics,
}

impl EventEmitter<CoreEvent> for Store {}

impl Store {
    pub fn new(
        backend: Backend,
        prefs: Prefs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let found = backend.call("profiles:list", json!({ "waitWsl": true }));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(found)) = found.await else {
                return;
            };
            let _ = this.update(cx, |store, cx| {
                store.profiles =
                    serde_json::from_value(found["profiles"].clone()).unwrap_or_default();
                store.default_profile_id = found["defaultProfileId"].as_str().map(str::to_string);
                cx.notify();
            });
        })
        .detach();
        Self {
            backend,
            prefs,
            profiles: Vec::new(),
            default_profile_id: None,
            tabs: Vec::new(),
            layout: Layout::default(),
            files: HashMap::new(),
            agents: HashMap::new(),
            active: None,
            overlay: None,
            error: None,
            aux: false,
            pinned: HashSet::new(),
            renaming: None,
            metrics: Metrics::measure(window, cx),
        }
    }

    pub fn active_tab(&self) -> Option<&Tab> {
        let id = self.active.as_deref()?;
        self.tabs.iter().find(|t| t.info.id == id)
    }

    pub fn default_profile(&self) -> Option<&ShellProfile> {
        let wanted = self
            .prefs
            .default_profile
            .as_deref()
            .filter(|id| !id.is_empty())
            .or(self.default_profile_id.as_deref());
        self.profiles
            .iter()
            .find(|p| Some(p.id.as_str()) == wanted)
            .or_else(|| self.profiles.first())
    }

    /// Opens a shell tab, in `cwd` or where the shell starts by itself.
    pub fn open_terminal(
        &mut self,
        cwd: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let env = if cfg!(windows) { "windows" } else { "local" };
        let cwd = cwd.map(|path| json!({ "env": env, "path": path }));
        let launch = Launch {
            cwd,
            ..Launch::default()
        };
        self.open(launch, window, cx);
    }

    /// Opens a shell tab. A folder that opened is put on top of the recent projects.
    pub fn open(&mut self, launch: Launch, window: &mut Window, cx: &mut Context<Self>) {
        let backend = self.backend.clone();
        let submitter = backend.clone();
        let profile = launch
            .profile
            .as_deref()
            .and_then(|id| self.profiles.iter().find(|p| p.id == id))
            .or_else(|| self.default_profile())
            .cloned();
        let size = GridSize { cols: 80, rows: 24 };
        let scrollback = self.prefs.scrollback as usize;
        cx.spawn_in(window, async move |this, cx| {
            let opened = async {
                // the first tab may be asked for before the shells are known
                let profile = match profile {
                    Some(p) => p.id,
                    None => {
                        let found = backend
                            .call("profiles:list", json!({ "waitWsl": true }))
                            .await?
                            .map_err(|e| anyhow::anyhow!("{e:?}"))?;
                        found["defaultProfileId"]
                            .as_str()
                            .or_else(|| found["profiles"][0]["id"].as_str())
                            .ok_or_else(|| anyhow::anyhow!("no shell was found"))?
                            .to_string()
                    }
                };
                let mut spec = json!({ "profileId": profile, "kind": "shell", "presentation": "blocks",
                                       "cols": size.cols, "rows": size.rows });
                if let Some(agent) = &launch.agent {
                    spec = json!({ "profileId": profile, "kind": "agent", "agent": agent,
                                   "cols": size.cols, "rows": size.rows });
                }
                if let Some(cwd) = &launch.cwd {
                    spec["cwd"] = cwd.clone();
                }
                let info = backend
                    .call("session:create", spec)
                    .await?
                    .map_err(|e| anyhow::anyhow!("{e:?}"))?;
                anyhow::Ok(serde_json::from_value::<SessionInfo>(info)?)
            }
            .await;
            let id = opened.as_ref().ok().map(|info| info.id.clone());
            let _ = this.update_in(cx, |store, window, cx| {
                match opened {
                    Ok(info) => {
                        if let Some(cwd) = &launch.cwd {
                            store.remember_project(cwd, cx);
                        }
                        store.add_tab(info, size, scrollback, window, cx)
                    }
                    Err(e) => {
                        store.error = Some(e.to_string());
                        store.arrange(Layout::prune_empty, window, cx);
                    }
                }
                cx.notify();
            });
            let (Some(id), Some(command)) = (id, launch.command) else {
                return;
            };
            // the shell takes a command only once its prompt is up
            for _ in 0..40 {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(250))
                    .await;
                let payload = json!({ "id": id, "command": command });
                match submitter.call("session:submit", payload).await {
                    Ok(Ok(answer)) if answer["ok"] != true => continue,
                    _ => break,
                }
            }
        })
        .detach();
    }

    fn remember_project(&mut self, cwd: &Value, cx: &mut Context<Self>) {
        let (Some(env), Some(path)) = (cwd["env"].as_str(), cwd["path"].as_str()) else {
            return;
        };
        if recent::is_home_folder(path) {
            return;
        }
        let entry = RecentProject {
            env: env.into(),
            distro: cwd["distro"].as_str().map(str::to_string),
            path: path.into(),
            opened_at: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0.0, |d| d.as_millis() as f64),
        };
        let next = recent::push(&self.prefs.recent_projects, entry);
        self.set_prefs(json!({ "recentProjects": next }), cx);
    }

    fn add_tab(
        &mut self,
        info: SessionInfo,
        size: GridSize,
        scrollback: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = info.id.clone();
        self.push_tab(info, size, scrollback, Vec::new(), window, cx);
        self.error = None;
        self.layout
            .insert_tab(TabRef::session(&id), None, None, true);
        self.sync(window, cx);
    }

    /// A terminal view for a session, with the command blocks it had before; not yet in the grid.
    pub(crate) fn push_tab(
        &mut self,
        info: SessionInfo,
        size: GridSize,
        scrollback: usize,
        history: Vec<Block>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let link = Some((info.id.clone(), self.backend.clone()));
        let (session, events) = Session::new(link, size, scrollback);
        let metrics = self.metrics;
        let view = cx.new(|cx| TerminalView::new(session, events, metrics, cx));
        let id = info.id.clone();
        let backend = self.backend.clone();
        view.update(cx, |view, cx| {
            view.attach(info.clone(), backend, window, cx)
        });
        view.update(cx, |view, _| {
            if let Some(tracker) = &mut view.session.tracker {
                tracker.made = history.len() as u64;
                tracker.blocks = history;
            }
        });
        // output that came early goes in after the marks can be followed
        if let Some(chunk) = windows::take_early(&id, cx) {
            view.update(cx, |view, _| view.output(&chunk));
        }
        self.tabs.push(Tab {
            info,
            view,
            unread: false,
        });
    }

    /// After the layout changed: the session in front, which terminals are drawn, and the keyboard.
    pub(crate) fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.layout.active_session().map(str::to_string);
        if let Some(id) = active
            .as_ref()
            .filter(|id| self.active.as_ref() != Some(id))
        {
            // the core keeps a finished agent unread until its tab is looked at
            self.backend
                .send("agentStatus:active", json!({ "sessionId": id }));
        }
        self.active = active;
        for tab in &mut self.tabs {
            let shown = self.layout.is_shown(&layout::session_key(&tab.info.id));
            tab.unread &= !shown;
            tab.view.update(cx, |view, cx| {
                if view.visible != shown {
                    view.visible = shown;
                    cx.notify();
                }
            });
        }
        self.files
            .retain(|key, _| self.layout.tabs.contains_key(key));
        self.focus_front(window, cx);
        cx.notify();
    }

    fn focus_front(&self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = match self.layout.front() {
            Some(TabRef::Session { session_id, .. }) => self
                .tabs
                .iter()
                .find(|t| t.info.id == *session_id)
                .map(|t| t.view.read(cx).focus_handle.clone()),
            Some(tab) => self
                .files
                .get(tab.key())
                .map(|f| f.read(cx).focus_handle.clone()),
            None => None,
        };
        if let Some(focus) = focus {
            window.focus(&focus, cx);
        }
    }

    /// Changes the layout and everything that follows from it.
    pub fn arrange(
        &mut self,
        change: impl FnOnce(&mut Layout),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        change(&mut self.layout);
        self.sync(window, cx);
    }

    /// Shows the terminal of a session and gives it the keyboard.
    pub fn activate(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let key = layout::session_key(id);
        self.arrange(|l| l.reveal(&key), window, cx);
    }

    /// The tab `step` places from the one in front, within its group.
    pub fn step_tab(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        self.arrange(|l| l.step_tab(step), window, cx);
    }

    /// Opens a file of a session's folder, or a diff of it, in a tab.
    pub fn open_file(&mut self, file: OpenFile, window: &mut Window, cx: &mut Context<Self>) {
        let key = layout::file_key(&file.session_id, &file.rel);
        self.layout.open_file(file);
        let Some(TabRef::File(tab)) = self.layout.tabs.get(&key).cloned() else {
            return;
        };
        match self.files.get(&key) {
            Some(view) => view.update(cx, |view, cx| view.show(tab, window, cx)),
            None => self.add_file_view(tab, window, cx),
        }
        self.sync(window, cx);
    }

    pub(crate) fn add_file_view(
        &mut self,
        tab: FileTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let store = cx.entity();
        let key = tab.key.clone();
        let view = cx.new(|cx| FileView::new(store, tab, window, cx));
        let edited = key.clone();
        let session = view.read(cx).tab.session_id.clone();
        cx.subscribe(&view, move |store, view, _: &FileEvent, cx| {
            if view.read(cx).is_dirty() {
                store.layout.keep(&edited);
            }
            store.report_unsaved(&session, cx);
            cx.notify();
        })
        .detach();
        self.files.insert(key, view);
    }

    /// Opens the plain file of `rel` in the session in front.
    pub fn open_path(&mut self, rel: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session_id) = self.active.clone() else {
            return;
        };
        let file = OpenFile {
            session_id,
            rel: rel.to_string(),
            mode: FileMode::File,
            path: None,
            rev: None,
            preview: false,
        };
        self.open_file(file, window, cx);
    }

    /// Runs `then`, after asking when one of these tabs holds unsaved changes.
    fn unless_unsaved(
        &mut self,
        keys: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let dirty = keys
            .iter()
            .any(|k| self.files.get(k).is_some_and(|f| f.read(cx).is_dirty()));
        if !dirty {
            return then(self, window, cx);
        }
        let answer = window.prompt(
            PromptLevel::Warning,
            &t(cx, "viewer.discard"),
            None,
            &[
                PromptButton::ok(t(cx, "common.ok")),
                PromptButton::cancel(t(cx, "common.cancel")),
            ],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update_in(cx, then);
            }
        })
        .detach();
    }

    /// Closes a tab of any kind.
    pub fn close_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        match self.layout.tabs.get(key) {
            Some(TabRef::Session { session_id, .. }) => {
                let id = session_id.clone();
                self.close_tab(&id, window, cx);
            }
            Some(_) => {
                let key = key.to_string();
                let keys = [key.clone()];
                self.unless_unsaved(&keys, window, cx, move |store, window, cx| {
                    store.arrange(|l| l.close_tab(&key), window, cx);
                });
            }
            None => {}
        }
    }

    /// Closes the tab in front of the focused group.
    pub fn close_front(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(key) = self.layout.front().map(|t| t.key().to_string()) {
            self.close_key(&key, window, cx);
        }
    }

    /// Ends a session, and closes the files and transcripts that belong to it.
    pub fn close_tab(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let keys = self.layout.keys_of_session(id);
        let id = id.to_string();
        self.unless_unsaved(&keys.clone(), window, cx, move |store, window, cx| {
            store.backend.send("session:close", json!({ "id": id }));
            store.tabs.retain(|t| t.info.id != id);
            store.agents.remove(&id);
            store.pinned.remove(&id);
            store.arrange(
                |l| {
                    for key in &keys {
                        l.close_tab(key);
                    }
                },
                window,
                cx,
            );
        });
    }

    pub fn show(&mut self, overlay: Option<Overlay>, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay = overlay;
        if overlay.is_none() {
            self.focus_front(window, cx);
        }
        cx.notify();
    }

    /// Changes preferences: `patch` holds only the keys to change. A refused value changes nothing.
    pub fn set_prefs(&mut self, patch: Value, cx: &mut Context<Self>) {
        let saved = self.backend.call("prefs:set", patch);
        cx.spawn(async move |this, cx| {
            let answer = saved.await;
            let _ = this.update(cx, |store, cx| {
                match answer {
                    Ok(Ok(value)) => match serde_json::from_value::<Prefs>(value) {
                        Ok(prefs) => {
                            windows::share_prefs(&prefs, cx);
                            store.prefs = prefs;
                        }
                        Err(e) => store.error = Some(e.to_string()),
                    },
                    Ok(Err(e)) => store.error = Some(format!("{e:?}")),
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn on(&mut self, message: Incoming, cx: &mut Context<Self>) {
        match message {
            // the router hands output only to the window that has the tab
            Incoming::Data { id, chunk } => {
                if let Some(tab) = self.tabs.iter_mut().find(|t| t.info.id == id) {
                    tab.view.update(cx, |view, _| view.output(&chunk));
                    if !tab.unread && !tab.view.read(cx).visible {
                        tab.unread = true;
                        cx.notify();
                    }
                }
            }
            Incoming::Event { channel, payload } => {
                if channel == "session:changed" {
                    self.changed(&payload, cx);
                } else if channel == "agentStatus:changed" {
                    self.agent_status(&payload, cx);
                }
                cx.emit(CoreEvent { channel, payload });
            }
        }
    }

    fn agent_status(&mut self, payload: &Value, cx: &mut Context<Self>) {
        let Some(id) = payload["id"].as_str() else {
            return;
        };
        match payload["status"]["state"].as_str() {
            Some(state) => {
                let unread = payload["status"]["unread"] == true;
                self.agents
                    .insert(id.to_string(), (state.to_string(), unread));
            }
            None => {
                self.agents.remove(id);
            }
        }
        cx.notify();
    }

    fn changed(&mut self, payload: &Value, cx: &mut Context<Self>) {
        let Ok(info) = serde_json::from_value::<SessionInfo>(payload.clone()) else {
            return;
        };
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.info.id == info.id) {
            if let Some(exit) = &info.exit {
                let code = exit.code.unwrap_or(0) as u32;
                tab.view.update(cx, |view, _| view.session.exited(code));
            }
            tab.view
                .update(cx, |view, cx| view.set_info(info.clone(), cx));
            tab.info = info;
            cx.notify();
        }
    }
}
