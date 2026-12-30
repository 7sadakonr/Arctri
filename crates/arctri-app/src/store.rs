//! What the window shows: the state every view reads, changed only here or through the methods here.
use crate::backend::{Backend, Incoming};
use crate::platform::recent;
use crate::terminal::session::{GridSize, Session};
use crate::terminal::view::{Metrics, TerminalView};
use arctri_core::types::{SessionInfo, ShellProfile};
use futures::channel::mpsc::UnboundedReceiver;
use futures::StreamExt;
use gpui::{prelude::*, Context, Entity, EventEmitter, Window};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;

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
    pub tabs: Vec<Tab>,
    pub active: Option<String>,
    pub overlay: Option<Overlay>,
    /// What went wrong last, shown until the next tab opens.
    pub error: Option<String>,
    /// Output that came before `session:create` answered.
    early: HashMap<String, String>,
    metrics: Metrics,
}

impl EventEmitter<CoreEvent> for Store {}

impl Store {
    pub fn new(
        backend: Backend,
        mut incoming: UnboundedReceiver<Incoming>,
        prefs: Prefs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.spawn(async move |this, cx| {
            while let Some(message) = incoming.next().await {
                if this.update(cx, |store, cx| store.on(message, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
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
            active: None,
            overlay: None,
            error: None,
            early: HashMap::new(),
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
                    Err(e) => store.error = Some(e.to_string()),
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
        let link = Some((info.id.clone(), self.backend.clone()));
        let (session, events) = Session::new(link, size, scrollback);
        let metrics = self.metrics;
        let view = cx.new(|cx| TerminalView::new(session, events, metrics, cx));
        let id = info.id.clone();
        let backend = self.backend.clone();
        view.update(cx, |view, cx| {
            view.attach(info.clone(), backend, window, cx)
        });
        // output that came early goes in after the marks can be followed
        if let Some(chunk) = self.early.remove(&id) {
            view.update(cx, |view, _| view.output(&chunk));
        }
        self.tabs.push(Tab {
            info,
            view,
            unread: false,
        });
        self.error = None;
        self.activate(&id, window, cx);
    }

    /// Shows a tab and gives it the keyboard.
    pub fn activate(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.active = Some(id.to_string());
        // the core keeps a finished agent unread until its tab is looked at
        self.backend
            .send("agentStatus:active", json!({ "sessionId": id }));
        for tab in &mut self.tabs {
            let shown = tab.info.id == id;
            tab.unread &= !shown;
            tab.view.update(cx, |view, cx| {
                view.visible = shown;
                cx.notify();
            });
            if shown {
                let focus = tab.view.read(cx).focus_handle.clone();
                window.focus(&focus, cx);
            }
        }
        cx.notify();
    }

    /// The tab `step` places from the one in front, going round.
    pub fn step_tab(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self
            .tabs
            .iter()
            .position(|t| Some(&t.info.id) == self.active.as_ref())
        else {
            return;
        };
        let next = (at as isize + step).rem_euclid(self.tabs.len() as isize) as usize;
        let id = self.tabs[next].info.id.clone();
        self.activate(&id, window, cx);
    }

    pub fn close_tab(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.backend.send("session:close", json!({ "id": id }));
        let Some(at) = self.tabs.iter().position(|t| t.info.id == id) else {
            return;
        };
        self.tabs.remove(at);
        if self.active.as_deref() == Some(id) {
            self.active = None;
            if let Some(next) = self.tabs.get(at.min(self.tabs.len().saturating_sub(1))) {
                let next = next.info.id.clone();
                self.activate(&next, window, cx);
            }
        }
        cx.notify();
    }

    pub fn show(&mut self, overlay: Option<Overlay>, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay = overlay;
        if overlay.is_none() {
            if let Some(tab) = self.active_tab() {
                let focus = tab.view.read(cx).focus_handle.clone();
                window.focus(&focus, cx);
            }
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
                    Ok(Ok(value)) => match serde_json::from_value(value) {
                        Ok(prefs) => store.prefs = prefs,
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

    fn on(&mut self, message: Incoming, cx: &mut Context<Self>) {
        match message {
            Incoming::Data { id, chunk } => match self.tabs.iter_mut().find(|t| t.info.id == id) {
                Some(tab) => {
                    tab.view.update(cx, |view, _| view.output(&chunk));
                    if !tab.unread && self.active.as_ref() != Some(&tab.info.id) {
                        tab.unread = true;
                        cx.notify();
                    }
                }
                None => self.early.entry(id).or_default().push_str(&chunk),
            },
            Incoming::Event { channel, payload } => {
                if channel == "session:changed" {
                    self.changed(&payload, cx);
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
        }
    }
}
