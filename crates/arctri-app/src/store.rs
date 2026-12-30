//! What the window shows: the state every view reads, changed only here or through the methods here.
use crate::backend::{Backend, Incoming};
use crate::i18n::{t, tf};
use crate::layout::{self, Edge, FileMode, FileTab, Layout, OpenFile, TabRef};
use crate::platform::recent;
use crate::terminal::blocks::Block;
use crate::terminal::links;
use crate::terminal::session::{GridSize, Session};
use crate::terminal::view::{AgentAction, Metrics, TermEvent, TerminalView};
use crate::ui::transcript::TranscriptView;
use crate::ui::viewer::{FileEvent, FileView};
use crate::windows;
use arctri_core::session::FOLDER_MISSING;
use arctri_core::types::{SessionInfo, SessionKind, SessionState, ShellProfile};
use gpui::{
    prelude::*, AnyWindowHandle, Context, Entity, EventEmitter, PromptButton, PromptLevel,
    Subscription, Window,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};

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
    /// The session whose workspace the new tab joins, wherever in the disk its folder is.
    pub beside: Option<String>,
}

/// The workspace of `spaces:list` that holds a session.
fn space_of<'a>(spaces: &'a Value, session: &str) -> Option<&'a Value> {
    spaces.as_array()?.iter().find(|space| {
        space["sessionIds"]
            .as_array()
            .is_some_and(|ids| ids.iter().any(|id| id.as_str() == Some(session)))
    })
}

pub struct Tab {
    pub info: SessionInfo,
    pub view: Entity<TerminalView>,
    /// Output arrived while the tab was not on screen.
    pub unread: bool,
    /// What the terminal asks of the window that holds it.
    pub follow: Option<Subscription>,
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
    /// The grids of the workspaces that are not on screen (see `grids.rs`).
    pub(crate) shelf: HashMap<String, Layout>,
    /// The workspace whose grid is on screen.
    pub(crate) here: Option<String>,
    /// The folder of each workspace, as the core's `EnvPath`.
    pub(crate) folders: HashMap<String, Value>,
    /// Whether each workspace had its right-hand panel open.
    pub(crate) panels: HashMap<String, bool>,
    /// The open files, by tab key.
    pub files: HashMap<String, Entity<FileView>>,
    /// The open transcripts of teammates, by tab key.
    pub transcripts: HashMap<String, Entity<TranscriptView>>,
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
    pub(crate) window: AnyWindowHandle,
    /// Tabs closed here, so that a late report about one does not open it again.
    closed: VecDeque<String>,
    /// Sessions the core reported that have no tab yet.
    arriving: HashMap<String, SessionInfo>,
    /// A session to bring to the front once its tab is there.
    awaited: Option<String>,
    /// Saved tabs are being brought back: what the core reports meanwhile is theirs.
    pub restoring: bool,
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
            shelf: HashMap::new(),
            here: None,
            folders: HashMap::new(),
            panels: HashMap::new(),
            files: HashMap::new(),
            transcripts: HashMap::new(),
            active: None,
            overlay: None,
            error: None,
            aux: false,
            pinned: HashSet::new(),
            renaming: None,
            window: window.window_handle(),
            closed: VecDeque::new(),
            arriving: HashMap::new(),
            awaited: None,
            restoring: false,
            metrics: Metrics::measure(window, cx),
        }
    }

    pub fn active_tab(&self) -> Option<&Tab> {
        let id = self.active.as_deref()?;
        self.tabs.iter().find(|t| t.info.id == id)
    }

    /// Where a dialog for another folder starts: beside the one the tab on screen is in.
    pub fn folder_to_browse(&self) -> Option<std::path::PathBuf> {
        match self.active_tab()?.info.cwd.as_ref()? {
            arctri_core::types::EnvPath::Local { path } => {
                std::path::Path::new(path).parent().map(Into::into)
            }
            _ => None,
        }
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

    /// The files below `cwd` that hold edits not on disk yet, as paths from it written with `/`.
    pub fn unsaved_in(&self, cwd: &str, cx: &gpui::App) -> HashSet<String> {
        let in_folder = |session: &str| {
            self.tabs.iter().any(|t| {
                t.info.id == session && t.info.cwd.as_ref().is_some_and(|c| c.path() == cwd)
            })
        };
        self.grids()
            .flat_map(|grid| grid.tabs.values())
            .filter_map(|tab| match tab {
                TabRef::File(file)
                    if self
                        .files
                        .get(&file.key)
                        .is_some_and(|f| f.read(cx).is_dirty())
                        && in_folder(&file.session_id) =>
                {
                    Some(file.file_path().replace('\\', "/"))
                }
                _ => None,
            })
            .collect()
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

    /// A new terminal that carries on from the tab in front, as the + of a pane does: its shell (the default one
    /// for an agent tab) unless `profile` names another, its folder as it is now, and its workspace.
    pub fn open_here(
        &mut self,
        profile: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let front = self
            .layout
            .active_session()
            .and_then(|id| self.tabs.iter().find(|t| t.info.id == id))
            .map(|t| &t.info);
        let folder = self.here.as_ref().and_then(|s| self.folders.get(s));
        let launch = Launch {
            profile: profile.or_else(|| {
                front
                    .filter(|i| i.kind == SessionKind::Shell)
                    .map(|i| i.profile_id.clone())
            }),
            cwd: front
                .and_then(|i| i.cwd.as_ref())
                .and_then(|c| serde_json::to_value(c).ok())
                .or_else(|| folder.cloned()),
            beside: front.map(|i| i.id.clone()),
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
        // a terminal in the folder of the workspace on screen is that workspace's, also when another has the folder
        let here = self
            .here
            .clone()
            .filter(|s| launch.cwd.is_some() && self.folders.get(s) == launch.cwd.as_ref());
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
                if let Some(here) = &here {
                    spec["spaceId"] = json!(here);
                }
                // the workspace's own folder, for when the one followed from the tab in front is gone
                let mut home = None;
                if let Some(beside) = &launch.beside {
                    let spaces = backend
                        .call("spaces:list", Value::Null)
                        .await?
                        .map_err(|e| anyhow::anyhow!("{e:?}"))?;
                    if let Some(space) = space_of(&spaces, beside) {
                        spec["spaceId"] = space["id"].clone();
                        home = Some(space["path"].clone()).filter(|p| Some(p) != launch.cwd.as_ref());
                    }
                }
                let mut made = backend.call("session:create", spec.clone()).await?;
                if let (true, Some(home)) = (made.is_err(), home) {
                    spec["cwd"] = home;
                    made = backend.call("session:create", spec).await?;
                }
                let info = made.map_err(|e| anyhow::anyhow!("{e:?}"))?;
                anyhow::Ok(serde_json::from_value::<SessionInfo>(info)?)
            }
            .await;
            let id = opened.as_ref().ok().map(|info| info.id.clone());
            let _ = this.update_in(cx, |store, window, cx| {
                match opened {
                    Ok(info) => {
                        // a folder carried over from another tab was not opened as a project
                        if let Some(cwd) = launch.cwd.as_ref().filter(|_| launch.beside.is_none()) {
                            store.remember_project(cwd, cx);
                        }
                        store.add_tab(info, size, scrollback, window, cx)
                    }
                    Err(e) => {
                        let reason = e.to_string();
                        match launch.cwd.as_ref().and_then(|cwd| cwd["path"].as_str()) {
                            Some(path) if reason.contains(FOLDER_MISSING) => {
                                store.folder_is_gone(path, window, cx)
                            }
                            _ => store.error = Some(reason),
                        }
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

    /// Says that a folder was moved or deleted, and takes it off the recent projects.
    fn folder_is_gone(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let listed = self.prefs.recent_projects.iter().any(|p| p.path == path);
        if listed {
            let mut next = self.prefs.recent_projects.clone();
            next.retain(|p| p.path != path);
            self.set_prefs(json!({ "recentProjects": next }), cx);
        }
        let key = if listed {
            "session.folderMissingRemoved"
        } else {
            "session.folderMissing"
        };
        let text = tf(cx, key, &[("name", recent::project_name(path))]);
        crate::ui::notify::toast(text, None, window, cx);
    }

    pub(crate) fn remember_project(&mut self, cwd: &Value, cx: &mut Context<Self>) {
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

    /// The size and scrollback a new terminal starts with.
    pub(crate) fn new_grid(&self) -> (GridSize, usize) {
        (
            GridSize { cols: 80, rows: 24 },
            self.prefs.scrollback as usize,
        )
    }

    pub(crate) fn add_tab(
        &mut self,
        info: SessionInfo,
        size: GridSize,
        scrollback: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // the core may have reported the session before the call that made it answered
        if self.tabs.iter().any(|t| t.info.id == info.id) {
            return self.activate(&info.id.clone(), window, cx);
        }
        let id = info.id.clone();
        let space = info.space_id.clone().filter(|_| !self.aux);
        self.push_tab(info, size, scrollback, Vec::new(), window, cx);
        self.error = None;
        if let Some(space) = space {
            self.swap_to(&space, cx);
        }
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
        // the core may list a session among the running ones while the call that made it is still to be answered
        if self.tabs.iter().any(|t| t.info.id == info.id) {
            return;
        }
        let link = Some((info.id.clone(), self.backend.clone()));
        let (session, events) = Session::new(link, size, scrollback);
        let metrics = self.metrics;
        let view = cx.new(|cx| TerminalView::new(session, events, metrics, cx));
        let id = info.id.clone();
        let follow = Some(self.follow_terminal(&view, &id, window, cx));
        let backend = self.backend.clone();
        view.update(cx, |view, cx| {
            view.attach(info.clone(), backend, window, cx)
        });
        view.update(cx, |view, _| {
            if let Some(tracker) = &mut view.session.tracker {
                tracker.restore(history);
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
            follow,
        });
    }

    /// A session the core made by itself (a worktree, a merge, another agent): it gets a tab, beside the one it
    /// asked for and without taking the keyboard.
    fn adopt(&mut self, info: SessionInfo, window: &mut Window, cx: &mut Context<Self>) {
        let id = info.id.clone();
        if self.closed.contains(&id) || self.tabs.iter().any(|t| t.info.id == id) {
            return;
        }
        let front = self.layout.active_session().map(str::to_string);
        let placement = info.placement.clone();
        let (size, scrollback) = self.new_grid();
        // one of another workspace goes to its grid, and the workspace on screen stays
        let elsewhere = info
            .space_id
            .clone()
            .filter(|s| self.here.as_ref().is_some_and(|here| here != s));
        match &elsewhere {
            Some(space) => {
                self.push_tab(info, size, scrollback, Vec::new(), window, cx);
                self.grid_of(space)
                    .insert_tab(TabRef::session(&id), None, None, true);
            }
            None => self.add_tab(info, size, scrollback, window, cx),
        }
        if let Some(p) = placement {
            let edge = match p.edge {
                arctri_core::types::Edge::Right => Edge::Right,
                arctri_core::types::Edge::Bottom => Edge::Bottom,
            };
            let key = layout::session_key(&id);
            let beside = layout::session_key(&p.beside);
            let grid = match &elsewhere {
                Some(space) => self.grid_of(space),
                None => &mut self.layout,
            };
            grid.close_tab(&key);
            grid.insert_beside(TabRef::session(&id), &beside, edge);
        }
        self.sync(window, cx);
        if self.awaited.as_deref() == Some(id.as_str()) {
            self.awaited = None;
            self.activate(&id, window, cx);
        } else if let Some(front) = front {
            self.activate(&front, window, cx);
        }
    }

    /// Shows a session that may still be on its way here.
    pub fn show_when_it_arrives(
        &mut self,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tabs.iter().any(|t| t.info.id == id) {
            self.activate(&id, window, cx);
        } else {
            self.awaited = Some(id);
        }
    }

    /// The running agent of a workspace, now or when its tab arrives.
    pub fn show_agent_of(&mut self, space: &str, window: &mut Window, cx: &mut Context<Self>) {
        let asked = self.backend.call("spaces:list", Value::Null);
        let space = space.to_string();
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(spaces)) = asked.await else {
                return;
            };
            let ids: Vec<String> = spaces
                .as_array()
                .into_iter()
                .flatten()
                .filter(|s| s["id"] == space.as_str())
                .flat_map(|s| s["sessionIds"].as_array().into_iter().flatten())
                .filter_map(|id| id.as_str().map(str::to_string))
                .collect();
            let _ = this.update_in(cx, |store, window, cx| {
                let agent = store
                    .tabs
                    .iter()
                    .find(|t| ids.contains(&t.info.id) && t.info.has_agent());
                let id = agent.map(|t| t.info.id.clone());
                if let Some(id) = id.or_else(|| ids.last().cloned()) {
                    store.show_when_it_arrives(id, window, cx);
                }
            });
        })
        .detach();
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
        // a view out of sight may hold unsaved changes: only a tab in no grid at all loses its view
        self.files.retain(|key, _| {
            std::iter::once(&self.layout)
                .chain(self.shelf.values())
                .any(|grid| grid.tabs.contains_key(key))
        });
        self.follow_transcripts(cx);
        self.focus_front(window, cx);
        cx.notify();
    }

    /// A view for every transcript tab, and none for the closed ones.
    fn follow_transcripts(&mut self, cx: &mut Context<Self>) {
        self.transcripts.retain(|key, _| {
            std::iter::once(&self.layout)
                .chain(self.shelf.values())
                .any(|grid| grid.tabs.contains_key(key))
        });
        for tab in std::iter::once(&self.layout)
            .chain(self.shelf.values())
            .flat_map(|grid| grid.tabs.values())
        {
            if let TabRef::Transcript {
                key,
                session_id,
                agent_id,
                ..
            } = tab
            {
                let (backend, session, agent) =
                    (self.backend.clone(), session_id.clone(), agent_id.clone());
                self.transcripts.entry(key.clone()).or_insert_with(|| {
                    cx.new(|cx| TranscriptView::new(backend, session, agent, cx))
                });
            }
        }
    }

    fn focus_front(&self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = match self.layout.front() {
            Some(TabRef::Session { session_id, .. }) => self
                .tabs
                .iter()
                .find(|t| t.info.id == *session_id)
                .map(|t| t.view.read(cx).focus_handle.clone()),
            Some(tab) => {
                let file = self.files.get(tab.key());
                let transcript = self.transcripts.get(tab.key());
                file.map(|f| f.read(cx).focus_handle.clone())
                    .or_else(|| transcript.map(|t| t.read(cx).focus_handle.clone()))
            }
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
        let away = self.shelf.iter().find(|(_, g)| g.tabs.contains_key(&key));
        if let Some(space) = away.map(|(space, _)| space.clone()) {
            self.swap_to(&space, cx);
        }
        self.arrange(|l| l.reveal(&key), window, cx);
    }

    /// The tab `step` places from the one in front, within its group.
    pub fn step_tab(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        self.arrange(|l| l.step_tab(step), window, cx);
    }

    /// Opens a file of a session's folder, or a diff of it, in a tab.
    pub fn open_file(&mut self, file: OpenFile, window: &mut Window, cx: &mut Context<Self>) {
        let key = layout::file_key(&file.session_id, &file.rel);
        let session = layout::session_key(&file.session_id);
        if !self.layout.tabs.contains_key(&session) {
            self.activate(&file.session_id.clone(), window, cx);
        }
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
                for grid in store.grids_mut() {
                    grid.keep(&edited);
                }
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
        let keys = self.keys_of(id);
        let id = id.to_string();
        self.unless_unsaved(&keys, window, cx, move |store, window, cx| {
            store.drop_tab(&id, window, cx);
        });
    }

    /// [`Store::close_tab`] without its question, for a caller that has asked already.
    pub(crate) fn drop_tab(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.backend.send("session:close", json!({ "id": id }));
        self.forget_tab(id, window, cx);
    }

    /// Takes the tab of an ended session off the window.
    pub(crate) fn forget_tab(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.closed.push_back(id.to_string());
        if self.closed.len() > 64 {
            self.closed.pop_front();
        }
        self.tabs.retain(|t| t.info.id != id);
        self.pinned.remove(id);
        self.lift(id);
        self.sync(window, cx);
    }

    /// Whether a file opened from one of these terminals holds edits not on disk yet.
    pub(crate) fn holds_unsaved(&self, ids: &[String], cx: &gpui::App) -> bool {
        ids.iter()
            .flat_map(|id| self.keys_of(id))
            .any(|k| self.files.get(&k).is_some_and(|f| f.read(cx).is_dirty()))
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
                } else if channel == "screen:request" {
                    self.answer_screen(&payload, cx);
                }
                // the tabs show the status; the table they read is updated by the event below
                if channel == "agentStatus:changed" {
                    cx.notify();
                }
                cx.emit(CoreEvent { channel, payload });
            }
        }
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
        } else if !self.aux && matches!(info.state, SessionState::Starting | SessionState::Running)
        {
            // the newest report wins; only the first one starts the wait
            let id = info.id.clone();
            if self.arriving.insert(id.clone(), info).is_some() {
                return;
            }
            // a tab this window asked for gets its answer first
            cx.spawn(async move |this, cx| {
                // saved tabs take their sessions first
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(500))
                        .await;
                    match this.update(cx, |store, _| store.restoring) {
                        Ok(true) => continue,
                        Ok(false) => break,
                        Err(_) => return,
                    }
                }
                let _ = this.update(cx, |store, cx| {
                    let (window, entity) = (store.window, cx.entity());
                    cx.defer(move |cx| {
                        let _ = window.update(cx, |_, window, cx| {
                            // asked outside the store's update: it looks at every window's store
                            let Some(info) = entity.update(cx, |s, _| s.arriving.remove(&id))
                            else {
                                return;
                            };
                            if windows::owner(&info.id, cx).is_none() {
                                entity.update(cx, |s, cx| s.adopt(info, window, cx));
                            }
                        });
                    });
                });
            })
            .detach();
        } else {
            self.arriving.remove(&info.id);
        }
    }
}

/// What a terminal pane asks of the window.
impl Store {
    pub(crate) fn follow_terminal(
        &mut self,
        view: &Entity<TerminalView>,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        let id = id.to_string();
        cx.subscribe_in(
            view,
            window,
            move |store, view, event, window, cx| match event {
                TermEvent::OpenPath { written, base } => {
                    store.open_written(&id, written, base, window, cx)
                }
                TermEvent::OpenChange(rel) => {
                    let file = OpenFile {
                        session_id: id.clone(),
                        rel: rel.clone(),
                        mode: FileMode::Diff,
                        path: None,
                        rev: None,
                        preview: true,
                    };
                    store.open_file(file, window, cx);
                }
                TermEvent::Agent(action) => store.agent_action(&id, *action, window, cx),
                TermEvent::AgentTyped => store.warn_stale(id.clone(), window, cx),
                TermEvent::ConfirmPaste(text) => Store::confirm_paste(view, text, window, cx),
                TermEvent::Clipboard(text) => {
                    if store.prefs.osc52 {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.clone()));
                    }
                }
            },
        )
    }

    fn agent_action(
        &mut self,
        id: &str,
        action: AgentAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(info) = self
            .tabs
            .iter()
            .find(|t| t.info.id == id)
            .map(|t| t.info.clone())
        else {
            return;
        };
        let agent = info.agent_in_tab().map(|a| a.as_str().to_string());
        match (action, agent) {
            (AgentAction::Resume, Some(agent)) => {
                self.start_agent(agent, Some("last"), info.cwd, window, cx)
            }
            (AgentAction::Restart, Some(agent)) => {
                self.start_agent(agent, None, info.cwd, window, cx);
                self.close_tab(id, window, cx);
            }
            (AgentAction::Close, _) => self.close_tab(id, window, cx),
            (AgentAction::OpenShell, _) => {
                let cwd = info.cwd.map(|c| c.path().to_string());
                self.open_terminal(cwd, window, cx);
            }
            _ => {}
        }
    }

    fn confirm_paste(
        view: &Entity<TerminalView>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lines = text.lines().count().to_string();
        let answer = window.prompt(
            PromptLevel::Warning,
            &crate::i18n::tf(cx, "paste.confirm", &[("lines", &lines)]),
            None,
            &[
                PromptButton::ok(t(cx, "common.ok")),
                PromptButton::cancel(t(cx, "common.cancel")),
            ],
            cx,
        );
        let (view, text) = (view.clone(), text.to_string());
        cx.spawn(async move |_, cx| {
            if answer.await == Ok(0) {
                view.update(cx, |view, cx| view.paste_now(&text, cx));
            }
        })
        .detach();
    }

    /// A path clicked in a terminal: a file of the tab's folder opens in a tab, anything else that exists is shown
    /// in the file manager.
    fn open_written(
        &mut self,
        id: &str,
        written: &str,
        base: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = self
            .tabs
            .iter()
            .find(|t| t.info.id == id)
            .and_then(|t| t.info.cwd.as_ref())
            .map(|c| c.path().to_string());
        let Some(root) = root else {
            return;
        };
        let home = std::env::var("HOME").ok();
        let (written, at) = links::split_line(written);
        let Some(rel) = links::relative(written, base, &root, home.as_deref()) else {
            let full = std::path::PathBuf::from(written);
            if full.is_absolute() {
                cx.spawn(async move |_, cx| {
                    let there = full.clone();
                    let exists = cx
                        .background_executor()
                        .spawn(async move { there.exists() })
                        .await;
                    if exists {
                        cx.update(|cx| cx.reveal_path(&full));
                    }
                })
                .detach();
            }
            return;
        };
        let asked = self
            .backend
            .call("fs:stat", json!({ "sessionId": id, "rel": rel }));
        let session_id = id.to_string();
        cx.spawn_in(window, async move |this, cx| {
            if !matches!(asked.await, Ok(Ok(found)) if !found.is_null()) {
                return;
            }
            let _ = this.update_in(cx, |store, window, cx| {
                let file = OpenFile {
                    session_id,
                    rel,
                    mode: FileMode::File,
                    path: None,
                    rev: None,
                    preview: true,
                };
                let key = layout::file_key(&file.session_id, &file.rel);
                store.open_file(file, window, cx);
                if let (Some(at), Some(view)) = (at, store.files.get(&key)) {
                    view.update(cx, |view, cx| view.go_to(at, window, cx));
                }
            });
        })
        .detach();
    }

    /// The last `lines` rows of a terminal, for an agent that asks what another one shows.
    fn answer_screen(&self, payload: &Value, cx: &Context<Self>) {
        let held = self
            .tabs
            .iter()
            .any(|t| payload["sessionId"] == t.info.id.as_str());
        // every window hears the request: the one holding the tab answers, else the main one says it has none
        if !held && (self.aux || self.layout.root.is_some()) {
            return;
        }
        let lines = payload["lines"].as_u64().unwrap_or(40).clamp(1, 2000) as usize;
        let text = self
            .tabs
            .iter()
            .find(|t| payload["sessionId"] == t.info.id.as_str())
            .map(|t| t.view.read(cx).screen_text(lines));
        self.backend.send(
            "screen:reply",
            json!({ "requestId": payload["requestId"], "text": text }),
        );
    }
}

#[cfg(all(test, unix))]
pub(crate) mod tests {
    use super::*;
    use arctri_core::core::Machine;
    use arctri_core::{Core, EventSink, Paths};
    use gpui::TestAppContext;
    use std::sync::Arc;

    struct Silent;

    impl EventSink for Silent {
        fn emit(&self, _: &str, _: Value) {}
        fn data(&self, _: &str, _: &str) {}
    }

    /// A core that keeps everything, the home folder included, in `dir`.
    pub(crate) fn backend(dir: &std::path::Path) -> Backend {
        let env = [("HOME", dir.to_string_lossy().into_owned())];
        let machine = Machine {
            daemon: None,
            env: env.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
            ..Machine::default()
        };
        let paths = Paths {
            user_data: dir.join("data"),
            resources: crate::paths::resources(),
        };
        Backend::around(Core::start(paths, Arc::new(Silent), machine))
    }

    fn info(id: &str) -> SessionInfo {
        serde_json::from_value(json!({
            "id": id, "title": "zsh", "titleSource": "auto", "profileId": "local:zsh", "env": { "kind": "local" },
            "shell": "zsh", "kind": "shell", "presentation": "blocks", "integration": "active", "phase": "editing",
            "pid": 1, "state": "running", "nonce": "n", "createdAt": 0
        }))
        .unwrap()
    }

    /// A terminal opened while the saved ones are coming back is also among the running sessions restore lists.
    #[gpui::test]
    fn a_session_gets_one_tab_however_often_it_is_reported(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let backend = backend(dir.path());
        // the core answers from its own threads, which the test scheduler refuses unless told
        cx.executor().allow_parking();
        cx.update(|cx| {
            gpui_component::init(cx);
            cx.set_global(crate::ui::theme::Palette::dark());
            crate::windows::init(futures::channel::mpsc::unbounded().1, cx);
        });
        let (_, cx) = cx.add_window_view(|_, _| gpui::Empty);
        let store =
            cx.update(|window, cx| cx.new(|cx| Store::new(backend, Prefs::default(), window, cx)));
        store.update_in(cx, |s, window, cx| {
            let (size, scrollback) = s.new_grid();
            s.add_tab(info("a"), size, scrollback, window, cx);
            s.push_tab(info("a"), size, scrollback, Vec::new(), window, cx);
            assert_eq!(s.tabs.len(), 1);
        });
    }

    /// Merging or deleting a worktree, and an agent closing one it started, end the session in the core.
    #[gpui::test]
    fn a_session_the_core_closed_leaves_no_tab(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let backend = backend(dir.path());
        cx.executor().allow_parking();
        cx.update(|cx| {
            gpui_component::init(cx);
            cx.set_global(crate::ui::theme::Palette::dark());
            crate::windows::init(futures::channel::mpsc::unbounded().1, cx);
        });
        let (_, cx) = cx.add_window_view(|_, _| gpui::Empty);
        let store =
            cx.update(|window, cx| cx.new(|cx| Store::new(backend, Prefs::default(), window, cx)));
        store.update_in(cx, |s, window, cx| {
            let (size, scrollback) = s.new_grid();
            s.add_tab(info("a"), size, scrollback, window, cx);
            s.add_tab(info("b"), size, scrollback, window, cx);
        });
        cx.update(|window, cx| {
            crate::windows::register(window.window_handle(), store.clone(), cx);
        });
        // as the app does: from outside any window
        cx.cx.update(|cx| {
            let closed = Incoming::Event {
                channel: "session:closed".into(),
                payload: "a".into(),
            };
            crate::windows::deliver(closed, cx);
        });
        cx.run_until_parked();
        store.read_with(cx, |s, _| {
            let left: Vec<_> = s.tabs.iter().map(|t| t.info.id.as_str()).collect();
            assert_eq!(left, ["b"]);
        });
    }
}
