//! The column at the left (`features/spaces`): the workspaces, one per folder, and below them the agents that are
//! running.
mod menus;
mod model;
mod team;

use super::actions::{OpenSettings, RenameTab};
use super::components::{agent_logo, button, icon, icon_button, panel, Kind};
use super::theme::{self, palette, sz};
use crate::i18n::{t, tf};
use crate::store::RecentProject;
use crate::store::{CoreEvent, Store};
use arctri_core::types::{Space, SpaceKind, SpaceState};
use gpui::{
    div, prelude::*, AnyElement, Context, DragMoveEvent, Empty, Entity, FocusHandle, Hsla,
    KeyDownEvent, MouseButton, PromptButton, PromptLevel, SharedString, Window,
};
use gpui_component::input::{Escape, Input, InputEvent, InputState};
use gpui_component::menu::{ContextMenuExt, PopupMenuItem};
pub(super) use model::format_elapsed;
use model::{AgentRow, Five, Status, Where};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

#[derive(serde::Deserialize)]
struct Made {
    ok: bool,
    value: Option<Space>,
    error: Option<String>,
}

/// The width is dragged by the right edge.
struct ResizeWidth;
/// The line between the workspaces and the agents is dragged to share the height.
struct ResizeAgents;

pub struct Rail {
    store: Entity<Store>,
    spaces: Vec<Space>,
    /// `spaces:list` has answered: before that no tab is given a workspace.
    loaded: bool,
    /// Which workspace each tab is in: decided when the tab appears, never changed by `cd`.
    space_of: HashMap<String, String>,
    /// Tabs whose workspace is being asked for.
    placing: HashSet<String>,
    /// The workspace a terminal was just asked for.
    opening: Option<String>,
    /// The tab last in front in each workspace.
    last: HashMap<String, String>,
    at: HashMap<String, Where>,
    status: HashMap<String, Status>,
    teams: team::Teams,
    front: Option<String>,
    renaming: Option<String>,
    /// What the keyboard moves between.
    row_focus: HashMap<String, FocusHandle>,
    /// The title the window was last given.
    title: String,
    renaming_since: Instant,
    name: Entity<InputState>,
    folded: HashSet<Five>,
    agents_open: bool,
    by_recent: bool,
    ticking: bool,
    drag_width: Option<f32>,
    drag_share: Option<f32>,
}

impl Rail {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(
            &name,
            window,
            |this, name, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => this.rename(cx),
                // a terminal opening in the workspace that was just clicked takes the focus a moment
                // later: that is not the end of the edit
                InputEvent::Blur if this.renaming_since.elapsed() < Duration::from_millis(800) => {
                    let name = name.clone();
                    window.defer(cx, move |window, cx| {
                        name.update(cx, |input, cx| input.focus(window, cx));
                    });
                }
                InputEvent::Blur => this.rename(cx),
                _ => {}
            },
        )
        .detach();
        cx.observe(&store, |this, _, cx| {
            this.follow(cx);
            cx.notify();
        })
        .detach();
        cx.subscribe(&store, |this, _, event: &CoreEvent, cx| {
            this.on_core(event, cx)
        })
        .detach();
        let backend = store.read(cx).backend.clone();
        let spaces = backend.call("spaces:list", Value::Null);
        let status = backend.call("agentStatus:list", Value::Null);
        cx.spawn(async move |this, cx| {
            let spaces = spaces.await;
            let status = status.await;
            let _ = this.update(cx, |this, cx| {
                if let Ok(Ok(list)) = spaces {
                    this.spaces = serde_json::from_value(list).unwrap_or_default();
                }
                if let Ok(Ok(list)) = status {
                    let list: Vec<Status> = serde_json::from_value(list).unwrap_or_default();
                    this.status = list
                        .into_iter()
                        .map(|s| (s.session_id.clone(), s))
                        .collect();
                }
                this.loaded = true;
                this.follow(cx);
                cx.notify();
            });
        })
        .detach();
        Self {
            store,
            spaces: Vec::new(),
            loaded: false,
            space_of: HashMap::new(),
            placing: HashSet::new(),
            opening: None,
            last: HashMap::new(),
            at: HashMap::new(),
            status: HashMap::new(),
            teams: team::Teams::default(),
            front: None,
            renaming: None,
            row_focus: HashMap::new(),
            title: String::new(),
            renaming_since: Instant::now(),
            name,
            folded: HashSet::new(),
            agents_open: true,
            by_recent: false,
            ticking: false,
            drag_width: None,
            drag_share: None,
        }
    }

    fn on_core(&mut self, event: &CoreEvent, cx: &mut Context<Self>) {
        match event.channel.as_str() {
            "spaces:changed" => {
                self.spaces = serde_json::from_value(event.payload.clone()).unwrap_or_default();
                self.follow(cx);
                cx.notify();
            }
            "agentStatus:changed" => {
                let Some(id) = event.payload["id"].as_str() else {
                    return;
                };
                match serde_json::from_value::<Status>(event.payload["status"].clone()) {
                    Ok(status) => self.status.insert(id.to_string(), status),
                    Err(_) => self.status.remove(id),
                };
                self.tick(cx);
                cx.notify();
            }
            channel @ ("agent:team" | "agent:tasks") => {
                if self.teams.take(channel, &event.payload) {
                    cx.notify();
                }
            }
            _ => {}
        }
    }

    fn name_of(&self, id: &str) -> String {
        self.spaces
            .iter()
            .find(|s| s.id == id)
            .map(|s| model::space_name(s, self.at.get(&s.id)).to_string())
            .unwrap_or_default()
    }

    fn has(&self, space: &str) -> bool {
        self.spaces.iter().any(|s| s.id == space)
    }

    /// Gives every tab its workspace and notes where the tab in front of each one is.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let backend = store.backend.clone();
        let active = store.active.clone();
        let tabs: Vec<_> = store.tabs.iter().map(|t| t.info.clone()).collect();
        // a tab that is looked at has nothing unread
        if active != self.front {
            backend.send("agentStatus:active", json!({ "sessionId": active }));
            self.front = active.clone();
        }
        if !self.loaded {
            return;
        }
        self.space_of
            .retain(|id, _| tabs.iter().any(|t| &t.id == id));
        self.teams.keep(|id| tabs.iter().any(|t| t.id == id));
        for info in &tabs {
            if self.space_of.get(&info.id).is_some_and(|s| self.has(s))
                || self.placing.contains(&info.id)
            {
                continue;
            }
            let known = info.space_id.clone().filter(|s| self.has(s)).or_else(|| {
                let listed = self
                    .spaces
                    .iter()
                    .find(|s| s.session_ids.contains(&info.id));
                listed.map(|s| s.id.clone())
            });
            if let Some(space) = known {
                self.space_of.insert(info.id.clone(), space);
                continue;
            }
            // the terminal asked for by a click on a workspace goes there, unless it started elsewhere
            let asked = self.opening.take().filter(|space| {
                let folder = self.spaces.iter().find(|s| &s.id == space);
                folder.is_some_and(|s| {
                    info.cwd
                        .as_ref()
                        .is_none_or(|cwd| cwd.path() == s.path.path())
                })
            });
            if let Some(space) = asked {
                backend.send(
                    "spaces:assign",
                    json!({ "sessionId": info.id, "spaceId": space }),
                );
                self.space_of.insert(info.id.clone(), space);
                continue;
            }
            let Some(cwd) = info.cwd.clone() else {
                continue;
            };
            let id = info.id.clone();
            self.placing.insert(id.clone());
            let made = backend.call("spaces:ensureProject", json!({ "cwd": cwd }));
            let backend = backend.clone();
            cx.spawn(async move |this, cx| {
                let made = made.await;
                let _ = this.update(cx, |this, cx| {
                    let Some(space) = answer(made).and_then(|m| m.value) else {
                        return;
                    };
                    this.placing.remove(&id);
                    backend.send(
                        "spaces:assign",
                        json!({ "sessionId": id, "spaceId": space.id }),
                    );
                    this.space_of.insert(id, space.id.clone());
                    if !this.has(&space.id) {
                        this.spaces.push(space);
                    }
                    this.follow(cx);
                    cx.notify();
                });
            })
            .detach();
        }
        self.sort_grids(cx);
        // the folder and branch of the tab in front of each workspace (else of the one last there)
        if let Some(id) = &active {
            if let Some(space) = self.space_of.get(id) {
                self.last.insert(space.clone(), id.clone());
            }
        }
        for (space, id) in &self.last {
            let Some(info) = tabs.iter().find(|t| &t.id == id) else {
                continue;
            };
            if let Some(cwd) = &info.cwd {
                let at = Where {
                    path: cwd.path().to_string(),
                    branch: info.git_branch.clone(),
                };
                self.at.insert(space.clone(), at);
            }
        }
        self.tick(cx);
    }

    /// Keeps the grid of each workspace to its own tabs, and leaves one that is gone.
    fn sort_grids(&mut self, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let folders: HashMap<String, Value> = self
            .spaces
            .iter()
            .filter_map(|s| Some((s.id.clone(), serde_json::to_value(&s.path).ok()?)))
            .collect();
        let active = store.active.clone();
        let mut moves: Vec<(String, String)> = store
            .tabs
            .iter()
            .filter_map(|t| Some((t.info.id.clone(), self.space_of.get(&t.info.id)?.clone())))
            .filter(|(id, space)| self.has(space) && !store.is_in(id, space))
            .collect();
        // the one in front first: it names the grid on screen
        moves.sort_by_key(|(id, _)| Some(id) != active.as_ref());
        let gone = store.here.as_ref().filter(|here| !self.has(here)).map(|_| {
            let held = |s: &&Space| !self.tabs_of(&s.id, cx).is_empty();
            let next = self.spaces.iter().find(held).or(self.spaces.first());
            next.map(|s| s.id.clone())
        });
        let changed = folders != store.folders;
        if moves.is_empty() && gone.is_none() && !changed {
            return;
        }
        let entity = self.store.clone();
        let window = store.window;
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                entity.update(cx, |s, cx| {
                    s.folders = folders;
                    for (id, space) in moves {
                        s.place(&id, &space, window, cx);
                    }
                    match gone {
                        Some(Some(next)) => s.show_space(&next, window, cx),
                        Some(None) => s.here = None,
                        None => {}
                    }
                });
            });
        });
    }

    fn rows(&self, cx: &Context<Self>) -> Vec<AgentRow> {
        let tabs = self.store.read(cx).tabs.iter().map(|t| &t.info);
        model::agent_rows(tabs, &self.status, &self.space_of)
    }

    /// The clock of a working agent moves every second, and only while one works.
    fn tick(&mut self, cx: &mut Context<Self>) {
        if self.ticking || !self.rows(cx).iter().any(|r| r.five == Five::Working) {
            return;
        }
        self.ticking = true;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let going = this.update(cx, |this, cx| {
                this.ticking = this.rows(cx).iter().any(|r| r.five == Five::Working);
                cx.notify();
                this.ticking
            });
            if !going.unwrap_or(false) {
                break;
            }
        })
        .detach();
    }

    fn tabs_of(&self, space: &str, cx: &Context<Self>) -> Vec<String> {
        self.store
            .read(cx)
            .tabs
            .iter()
            .filter(|t| self.space_of.get(&t.info.id).is_some_and(|s| s == space))
            .map(|t| t.info.id.clone())
            .collect()
    }

    /// Shows a workspace's tab; one with none yet gets a terminal in its folder.
    fn select(&mut self, space: &str, window: &mut Window, cx: &mut Context<Self>) {
        let tabs = self.tabs_of(space, cx);
        let to = self
            .last
            .get(space)
            .filter(|id| tabs.contains(id))
            .or_else(|| tabs.first())
            .cloned();
        match to {
            Some(id) => self.store.update(cx, |s, cx| s.activate(&id, window, cx)),
            None => {
                self.store
                    .update(cx, |s, cx| s.show_space(space, window, cx));
                let Some(path) = self
                    .spaces
                    .iter()
                    .find(|s| s.id == space)
                    .map(|s| s.path.path().to_string())
                else {
                    return;
                };
                self.opening = Some(space.to_string());
                self.store
                    .update(cx, |s, cx| s.open_terminal(Some(path), window, cx));
            }
        }
    }

    /// A folder from the recent list: its workspace if it already is one, else a new one.
    fn open_recent(
        &mut self,
        project: &RecentProject,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let have = self
            .spaces
            .iter()
            .find(|s| s.kind == SpaceKind::Project && s.path.path() == project.path);
        if let Some(id) = have.map(|s| s.id.clone()) {
            self.select(&id, window, cx);
            return cx.notify();
        }
        let cwd = json!({ "cwd": {
            "env": project.env, "path": project.path, "distro": project.distro,
        }});
        self.make("spaces:addWorkspace", cwd, window, cx);
    }

    /// Makes a workspace through `channel` and shows it.
    fn make(
        &mut self,
        channel: &'static str,
        payload: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let made = self.store.read(cx).backend.call(channel, payload);
        cx.spawn_in(window, async move |this, cx| {
            let made = made.await;
            let _ = this.update_in(cx, |this, window, cx| match answer(made) {
                Some(Made {
                    ok: true,
                    value: Some(space),
                    ..
                }) => {
                    let id = space.id.clone();
                    if !this.has(&id) {
                        this.spaces.push(space);
                    }
                    this.select(&id, window, cx);
                    cx.notify();
                }
                other => this.failed(other.and_then(|m| m.error), cx),
            });
        })
        .detach();
    }

    fn front_space(&self, cx: &Context<Self>) -> Option<String> {
        let store = self.store.read(cx);
        store
            .here
            .clone()
            .or_else(|| self.space_of.get(store.active.as_ref()?).cloned())
    }

    /// Shows the workspace above or below the one in front, in the order the column lists them.
    pub(super) fn step(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<String> = model::rail_tree(&self.spaces)
            .into_iter()
            .map(|(space, _)| space.id.clone())
            .collect();
        if ids.is_empty() {
            return;
        }
        let front = self.front_space(cx);
        let at = front.and_then(|f| ids.iter().position(|id| *id == f));
        let next = at.map_or(0, |at| {
            (at as isize + delta).rem_euclid(ids.len() as isize) as usize
        });
        self.select(&ids[next], window, cx);
    }

    pub(super) fn rename_front(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.front_space(cx) else {
            return;
        };
        let Some(name) = model::unique_names(&self.spaces, &self.at).remove(&id) else {
            return;
        };
        self.start_rename(id, name, window, cx);
    }

    fn failed(&mut self, error: Option<String>, cx: &mut Context<Self>) {
        let error = error.unwrap_or_else(|| "?".into());
        let text = tf(cx, "spaces.failed", &[("error", &error)]).to_string();
        self.store.update(cx, |s, cx| {
            s.error = Some(text);
            cx.notify();
        });
    }

    pub(super) fn add_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let Some(path) = paths.first().map(|p| p.to_string_lossy().into_owned()) else {
                return;
            };
            let env = if cfg!(windows) { "windows" } else { "local" };
            let _ = this.update_in(cx, |this, window, cx| {
                let cwd = json!({ "cwd": { "env": env, "path": path } });
                this.make("spaces:addWorkspace", cwd, window, cx);
            });
        })
        .detach();
    }

    fn start_rename(
        &mut self,
        space: String,
        current: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.renaming = Some(space);
        self.renaming_since = Instant::now();
        self.name
            .update(cx, |input, cx| input.set_value(current, window, cx));
        // the menu that started this takes the focus back as it closes
        let name = self.name.clone();
        window.defer(cx, move |window, cx| {
            name.update(cx, |input, cx| {
                input.focus(window, cx);
                input.select_all(window, cx);
            });
        });
        cx.notify();
    }

    fn rename(&mut self, cx: &mut Context<Self>) {
        let name: String = self.name.read(cx).value().trim().chars().take(60).collect();
        if let Some(id) = self.renaming.take() {
            if !name.is_empty() {
                self.store
                    .read(cx)
                    .backend
                    .send("spaces:rename", json!({ "id": id, "name": name }));
            }
        }
        cx.notify();
    }

    /// Takes a workspace off the list (`delete` also removes a worktree from disk). It asks first when work
    /// would be stopped, or lost.
    fn close(&mut self, id: String, delete: bool, window: &mut Window, cx: &mut Context<Self>) {
        #[derive(serde::Deserialize)]
        struct Risk {
            ok: bool,
            value: Option<RiskOf>,
        }
        #[derive(serde::Deserialize)]
        struct RiskOf {
            dirty: bool,
            unmerged: u64,
        }
        let tabs = self.tabs_of(&id, cx);
        let name = self
            .spaces
            .iter()
            .find(|s| s.id == id)
            .map_or_else(String::new, |s| {
                model::space_name(s, self.at.get(&s.id)).to_string()
            });
        let (agents, commands) = model::count_running(
            self.store
                .read(cx)
                .tabs
                .iter()
                .map(|t| &t.info)
                .filter(|i| tabs.contains(&i.id)),
            &self.status,
        );
        let backend = self.store.read(cx).backend.clone();
        cx.spawn_in(window, async move |this, cx| {
            let mut ask = Vec::new();
            if agents + commands > 0 {
                let text = this.update(cx, |_, cx| {
                    tf(
                        cx,
                        "spaces.closeBusy",
                        &[
                            ("name", &name),
                            ("agents", &agents.to_string()),
                            ("commands", &commands.to_string()),
                        ],
                    )
                });
                let Ok(text) = text else {
                    return;
                };
                ask.push(text);
            }
            if delete {
                let risk = backend.call("spaces:risk", json!({ "id": id })).await;
                let risk = risk
                    .ok()
                    .and_then(Result::ok)
                    .and_then(|v| serde_json::from_value::<Risk>(v).ok())
                    .filter(|r| r.ok)
                    .and_then(|r| r.value);
                if let Some(risk) = risk.filter(|r| r.dirty || r.unmerged > 0) {
                    let text = this.update(cx, |_, cx| {
                        let mut detail = Vec::new();
                        if risk.dirty {
                            detail.push(t(cx, "spaces.dirty").to_string());
                        }
                        if risk.unmerged > 0 {
                            let n = risk.unmerged.to_string();
                            detail.push(tf(cx, "spaces.unmerged", &[("n", &n)]).to_string());
                        }
                        let detail = detail.join(", ");
                        tf(
                            cx,
                            "spaces.discardAsk",
                            &[("name", &name), ("detail", &detail)],
                        )
                    });
                    let Ok(text) = text else {
                        return;
                    };
                    ask.push(text);
                }
            }
            // asked here, before anything is closed: a tab kept after its workspace is gone would be out of sight
            let unsaved = this.update(cx, |this, cx| {
                let dirty = this.store.read(cx).holds_unsaved(&tabs, cx);
                dirty.then(|| t(cx, "viewer.discard"))
            });
            match unsaved {
                Ok(question) => ask.extend(question),
                Err(_) => return,
            }
            for question in ask {
                let answer = this.update_in(cx, |_, window, cx| {
                    let yes = if delete {
                        "spaces.discard"
                    } else {
                        "spaces.menu.close"
                    };
                    window.prompt(
                        PromptLevel::Warning,
                        &question,
                        None,
                        &[
                            PromptButton::ok(t(cx, yes)),
                            PromptButton::cancel(t(cx, "common.cancel")),
                        ],
                        cx,
                    )
                });
                let Ok(answer) = answer else {
                    return;
                };
                if answer.await != Ok(0) {
                    return;
                }
            }
            // the core announces the new list before it answers: the closing tabs must not be given a
            // workspace again meanwhile, which would bring this one back
            if this
                .update(cx, |this, _| this.placing.extend(tabs.iter().cloned()))
                .is_err()
            {
                return;
            }
            if !delete {
                let _ = this.update(cx, |this, cx| this.remember(&id, cx));
            }
            let done = if delete {
                backend.call("spaces:remove", json!({ "id": id, "force": true }))
            } else {
                backend.call("spaces:closeProject", json!({ "id": id }))
            };
            let done = done.await;
            let _ = this.update_in(cx, |this, window, cx| match answer(done) {
                Some(Made { ok: true, .. }) => {
                    this.store.update(cx, |s, cx| {
                        for tab in &tabs {
                            s.drop_tab(tab, window, cx);
                        }
                    });
                    this.spaces.retain(|s| s.id != id);
                    cx.notify();
                }
                other => {
                    this.placing.retain(|t| !tabs.contains(t));
                    this.failed(other.and_then(|m| m.error), cx);
                }
            });
        })
        .detach();
    }
}

fn answer(
    made: Result<crate::backend::Answer, futures::channel::oneshot::Canceled>,
) -> Option<Made> {
    serde_json::from_value(made.ok()?.ok()?).ok()
}

/// Filled while something waits for the person, a ring otherwise.
fn status_dot(five: Five, cx: &gpui::App) -> gpui::Div {
    let p = palette(cx);
    let (ring, filled): (Hsla, bool) = match five {
        Five::Blocked => (p.warn, true),
        Five::Done => (p.ok, true),
        Five::Working => (p.accent, false),
        Five::Idle => (p.ok, false),
        Five::Unknown => (p.subtle, false),
    };
    div()
        .size(sz(9.0))
        .flex_none()
        .rounded_full()
        .border(sz(1.5))
        .border_color(ring)
        .when(filled, |s| s.bg(ring))
        .when(five == Five::Unknown, |s| s.border_dashed())
}

fn chevron(open: bool, cx: &gpui::App) -> gpui::Svg {
    let name = if open {
        "chevron-down"
    } else {
        "chevron-right"
    };
    icon(name, 11.0, palette(cx).subtle)
}

impl Rail {
    #[allow(clippy::too_many_arguments)] // one row's worth of what the list already worked out
    fn space_row(
        &mut self,
        i: usize,
        space: &Space,
        depth: usize,
        name: String,
        color: Hsla,
        five: Option<Five>,
        active: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        let at = self.at.get(&space.id);
        let path = at
            .map_or(space.path.path(), |w| w.path.as_str())
            .to_string();
        let branch = at
            .and_then(|w| w.branch.clone())
            .unwrap_or_else(|| space.branch.clone());
        let worktree = space.kind == SpaceKind::Worktree;
        let failed = space.error.is_some();
        let renaming = self.renaming.as_ref() == Some(&space.id);
        let letter = name
            .chars()
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "?".into());
        let lead = if depth > 0 {
            div()
                .size(sz(22.0))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .child(icon("git-branch", 14.0, color))
        } else {
            div()
                .size(sz(22.0))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .rounded(sz(theme::RADIUS_XS))
                .font_family(theme::FONT_MEDIUM)
                .text_size(sz(11.5))
                .bg(if active { color } else { color.opacity(0.16) })
                .text_color(if active { p.bg } else { color })
                .child(letter)
        };
        let title: SharedString = if branch.is_empty() {
            path.into()
        } else {
            format!("{path} · {branch}").into()
        };
        let panel = cx.entity().downgrade();
        let (id, menu_id, current) = (space.id.clone(), space.id.clone(), name.clone());
        let project = space.kind == SpaceKind::Project;
        // only a worktree that is ready and knows where it came from can be merged back
        let git = !branch.is_empty();
        let merge_into =
            (worktree && space.state == SpaceState::Ready && !space.base_branch.is_empty())
                .then(|| space.base_branch.clone());
        let focus = self
            .row_focus
            .entry(space.id.clone())
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone();
        let key_id = space.id.clone();
        let rename_id = space.id.clone();
        div()
            .id(("space", i))
            .when(!renaming, |s| {
                s.track_focus(&focus)
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                        match event.keystroke.key.as_str() {
                            "up" => this.focus_row(&key_id, -1, window, cx),
                            "down" => this.focus_row(&key_id, 1, window, cx),
                            "enter" => this.select(&key_id, window, cx),
                            "delete" | "backspace" => this.close(key_id.clone(), false, window, cx),
                            _ => return,
                        }
                        cx.stop_propagation();
                    }))
                    // F2 on a row renames the workspace, not the tab in front
                    .on_action(cx.listener(move |this, _: &RenameTab, window, cx| {
                        let name = this.name_of(&rename_id);
                        this.start_rename(rename_id.clone(), name, window, cx);
                    }))
            })
            .border_1()
            .border_color(gpui::transparent_black())
            .focus_visible(|s| s.border_color(p.fg))
            .w_full()
            .h(sz(40.0))
            .flex_none()
            .pl(sz(8.0 + 14.0 * depth as f32))
            .pr(sz(10.0))
            .flex()
            .items_center()
            .gap(sz(9.0))
            .rounded(sz(theme::RADIUS_SM))
            .cursor_pointer()
            .when(active, |s| s.bg(p.surface))
            .hover(|s| s.bg(p.hover))
            .child(lead)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(if renaming {
                        div()
                            .capture_action(cx.listener(|this, _: &Escape, _, cx| {
                                this.renaming = None;
                                cx.notify();
                            }))
                            .child(Input::new(&self.name).h(sz(24.0)))
                    } else {
                        div()
                            .truncate()
                            .line_height(sz(16.0))
                            .font_family(theme::FONT_MEDIUM)
                            .child(name)
                    })
                    .when(!renaming && (failed || !branch.is_empty()), |s| {
                        s.child(
                            div()
                                .truncate()
                                .line_height(sz(14.0))
                                .text_size(sz(10.5))
                                .text_color(if failed { p.danger } else { p.subtle })
                                .child(if failed {
                                    t(cx, "spaces.failedShort")
                                } else {
                                    branch.into()
                                }),
                        )
                    }),
            )
            .children(five.map(|five| status_dot(five, cx)))
            // not over the box being typed in
            .when(!renaming, |s| {
                s.tooltip(move |window, cx| {
                    gpui_component::tooltip::Tooltip::new(title.clone()).build(window, cx)
                })
            })
            .on_click(
                cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                    if this.renaming.as_ref() == Some(&id) {
                        return;
                    }
                    if event.click_count() == 2 {
                        this.start_rename(id.clone(), current.clone(), window, cx);
                    } else {
                        this.select(&id, window, cx);
                    }
                }),
            )
            .context_menu(move |menu, _, cx| {
                let merge_into = merge_into.clone();
                let entry = |label: &'static str,
                             act: fn(&mut Rail, String, &mut Window, &mut Context<Rail>)| {
                    let (panel, id) = (panel.clone(), menu_id.clone());
                    PopupMenuItem::new(t(cx, label)).on_click(move |_, window, cx| {
                        let _ = panel.update(cx, |this, cx| act(this, id.clone(), window, cx));
                    })
                };
                let menu = menu.item(entry("spaces.menu.rename", |this, id, window, cx| {
                    let current = this
                        .spaces
                        .iter()
                        .find(|s| s.id == id)
                        .map(|s| model::space_name(s, this.at.get(&s.id)).to_string())
                        .unwrap_or_default();
                    this.start_rename(id, current, window, cx);
                }));
                let menu = if project {
                    menu.item(entry("spaces.menu.duplicate", |this, id, window, cx| {
                        this.make("spaces:duplicate", json!({ "id": id }), window, cx);
                    }))
                } else {
                    menu
                };
                // only a git folder has worktrees
                let menu = if project && git {
                    menu.item(entry("spaces.menu.newWorktree", |this, id, window, cx| {
                        let name = this.name_of(&id);
                        super::worktree::new_worktree(this.store.clone(), id, &name, window, cx);
                    }))
                    .item(entry(
                        "spaces.menu.openWorktree",
                        |this, id, window, cx| {
                            let name = this.name_of(&id);
                            super::worktree::open_worktree(
                                this.store.clone(),
                                id,
                                &name,
                                window,
                                cx,
                            );
                        },
                    ))
                } else {
                    menu
                };
                let menu = match &merge_into {
                    Some(branch) => {
                        let (panel, id) = (panel.clone(), menu_id.clone());
                        let label = tf(cx, "spaces.menu.merge", &[("branch", branch)]);
                        menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                            let _ = panel.update(cx, |this, cx| {
                                super::worktree::merge(this.store.clone(), id.clone(), window, cx)
                            });
                        }))
                    }
                    None => menu,
                };
                let menu = menu.separator().item(entry("spaces.menu.close", {
                    |this, id, window, cx| this.close(id, false, window, cx)
                }));
                if worktree {
                    menu.item(entry("spaces.discard", |this, id, window, cx| {
                        this.close(id, true, window, cx)
                    }))
                } else {
                    menu
                }
            })
            .into_any_element()
    }

    fn agent_row(
        &mut self,
        row: AgentRow,
        space: Option<String>,
        active: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        let id = row.session_id.clone();
        let title: SharedString = format!(
            "{} · {} · {}{}",
            row.title,
            row.agent,
            t(cx, row.five.key()),
            row.message
                .as_ref()
                .map(|m| format!(" · {m}"))
                .unwrap_or_default()
        )
        .into();
        let mark = self
            .store
            .read(cx)
            .tabs
            .iter()
            .find(|t| t.info.id == row.session_id)
            .map(|t| super::status::of(&t.info, false, cx))
            .map(|(state, unread)| super::status::indicator(state, unread, cx));
        let elapsed = (row.five == Five::Working).then(|| {
            let now = super::git::now_secs() as i64 * 1000;
            format_elapsed(now - row.turn_since)
        });
        let sub = |text: String| {
            div()
                .truncate()
                .line_height(sz(14.0))
                .text_size(sz(10.5))
                .text_color(p.subtle)
                .child(text)
        };
        div()
            .id(SharedString::from(format!("agent-{}", row.session_id)))
            .w_full()
            .flex_none()
            .px(sz(8.0))
            .py(sz(5.0))
            .flex()
            .items_center()
            .gap(sz(8.0))
            .rounded(sz(theme::RADIUS_SM))
            .cursor_pointer()
            .when(active, |s| s.bg(p.surface))
            .hover(|s| s.bg(p.hover))
            .child(agent_logo(row.agent, 13.0, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().truncate().line_height(sz(16.0)).child(row.title))
                    .children(space.map(sub))
                    .children(row.message.map(sub)),
            )
            .children(elapsed.map(|e| {
                div()
                    .flex_none()
                    .font_family(theme::FONT_MONO)
                    .text_size(sz(10.5))
                    .text_color(p.muted)
                    .child(e)
            }))
            .children(mark)
            .tooltip(move |window, cx| {
                gpui_component::tooltip::Tooltip::new(title.clone()).build(window, cx)
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.store.update(cx, |s, cx| s.activate(&id, window, cx));
            }))
            .into_any_element()
    }

    /// Grouped by state, as a person scans them; the clock button lists them by recency instead.
    fn agent_list(
        &mut self,
        mut rows: Vec<AgentRow>,
        names: &HashMap<String, String>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let p = palette(cx);
        let active = self.store.read(cx).active.clone();
        let mut out = Vec::new();
        if rows.is_empty() {
            out.push(
                div()
                    .px(sz(8.0))
                    .py(sz(4.0))
                    .text_size(sz(12.0))
                    .text_color(p.muted)
                    .child(t(cx, "spaces.noAgents"))
                    .into_any_element(),
            );
        }
        let space_name = |r: &AgentRow| r.space_id.as_ref().and_then(|s| names.get(s)).cloned();
        if self.by_recent {
            rows.sort_by_key(|r| std::cmp::Reverse(r.since));
        }
        let groups: Vec<(Option<Five>, Vec<AgentRow>)> = if self.by_recent {
            vec![(None, rows)]
        } else {
            Five::ALL
                .into_iter()
                .map(|five| {
                    let of: Vec<AgentRow> =
                        rows.iter().filter(|r| r.five == five).cloned().collect();
                    (Some(five), of)
                })
                .filter(|(_, rows)| !rows.is_empty())
                .collect()
        };
        for (five, rows) in groups {
            if let Some(five) = five {
                let open = !self.folded.contains(&five);
                out.push(
                    div()
                        .id(five.key())
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(sz(5.0))
                        .px(sz(8.0))
                        .pt(sz(6.0))
                        .pb(sz(2.0))
                        .cursor_pointer()
                        .text_size(sz(11.0))
                        .text_color(p.subtle)
                        .child(chevron(open, cx))
                        .child(t(cx, five.key()))
                        .child(rows.len().to_string())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.folded.remove(&five) {
                                this.folded.insert(five);
                            }
                            cx.notify();
                        }))
                        .into_any_element(),
                );
                if !open {
                    continue;
                }
            }
            for row in rows {
                let is_active = active.as_ref() == Some(&row.session_id);
                let space = space_name(&row);
                let session = row.session_id.clone();
                out.push(self.agent_row(row, space, is_active, cx));
                out.extend(self.team_rows(&session, cx));
            }
        }
        out
    }
}

impl Render for Rail {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let prefs = &self.store.read(cx).prefs;
        let scale = prefs.ui_scale;
        let preferred = self.drag_width.unwrap_or(prefs.spaces_rail_width);
        let share = self.drag_share.unwrap_or(prefs.spaces_rail_agents);
        // in a narrow window both columns give way, so the terminal keeps some room
        let room = f32::from(window.viewport_size().width) / scale;
        let width = preferred.min(((room - 280.0) / 2.0).max(150.0));

        let rows = self.rows(cx);
        let names = model::unique_names(&self.spaces, &self.at);
        let colors = model::space_colors(&self.spaces, p.spaces.len());
        let active_space = self.front_space(cx);
        // the window goes by the workspace in front, as the system lists windows
        let title = match active_space.as_ref().and_then(|id| names.get(id)) {
            Some(name) => format!("{name} \u{2014} Arctri"),
            None => "Arctri".into(),
        };
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }
        let spaces = self.spaces.clone();
        let space_rows: Vec<AnyElement> = model::rail_tree(&spaces)
            .into_iter()
            .enumerate()
            .map(|(i, (space, depth))| {
                let name = names.get(&space.id).cloned().unwrap_or_default();
                let color = p.spaces[colors.get(&space.id).copied().unwrap_or(0)];
                let five = model::space_five(&rows, &space.id);
                let active = active_space.as_ref() == Some(&space.id);
                self.space_row(i, space, depth, name, color, five, active, cx)
            })
            .collect();
        let empty = (self.loaded && space_rows.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap(sz(10.0))
                .p(sz(8.0))
                .child(
                    div()
                        .text_size(sz(12.0))
                        .text_color(p.muted)
                        .child(t(cx, "spaces.listEmpty")),
                )
                .child(
                    button(
                        "open-folder",
                        t(cx, "spaces.openFolder"),
                        Kind::Secondary,
                        cx,
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.add_workspace(window, cx))),
                )
        });

        let count = rows.len();
        let blocked = rows.iter().any(|r| r.five == Five::Blocked);
        let agents_open = self.agents_open;
        let agents = agents_open.then(|| self.agent_list(rows, &names, cx));

        let heading = |text: SharedString| {
            div()
                .font_family(theme::FONT_MEDIUM)
                .text_size(sz(12.0))
                .text_color(p.muted)
                .child(text)
        };
        panel(cx)
            .id("rail")
            .relative()
            .w(sz(width))
            .flex_none()
            .h_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .text_size(sz(12.5))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .pl(sz(14.0))
                    .pr(sz(8.0))
                    .py(sz(8.0))
                    .child(heading(t(cx, "spaces.title")))
                    .child(self.new_button(cx)),
            )
            .child(
                div()
                    .id("spaces")
                    .flex_1()
                    .min_h(sz(60.0))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(sz(2.0))
                    .px(sz(6.0))
                    .children(space_rows)
                    .children(empty)
                    .child(self.empty_area(cx)),
            )
            .child(
                div()
                    .id("agents-resize")
                    .h(sz(5.0))
                    .w_full()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .cursor_row_resize()
                    .child(div().h(gpui::px(1.0)).w_full().bg(p.border))
                    .on_drag(ResizeAgents, |_, _, _, cx| cx.new(|_| Empty)),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .pl(sz(14.0))
                    .pr(sz(8.0))
                    .py(sz(4.0))
                    .child(
                        div()
                            .id("agents-fold")
                            .flex()
                            .items_center()
                            .gap(sz(6.0))
                            .cursor_pointer()
                            .child(heading(t(cx, "spaces.agents")))
                            .child(chevron(agents_open, cx))
                            .when(!agents_open && count > 0, |s| {
                                s.child(div().text_color(p.muted).child(count.to_string()))
                            })
                            .when(!agents_open && blocked, |s| {
                                s.child(status_dot(Five::Blocked, cx))
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.agents_open = !this.agents_open;
                                cx.notify();
                            })),
                    )
                    .child(
                        icon_button("agents-recent", "clock", cx)
                            .when(self.by_recent, |s| s.bg(p.surface))
                            .tooltip(|window, cx| {
                                gpui_component::tooltip::Tooltip::new(t(cx, "spaces.sortRecent"))
                                    .build(window, cx)
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.by_recent = !this.by_recent;
                                cx.notify();
                            })),
                    ),
            )
            .children(agents.map(|agents| {
                div()
                    .id("agents")
                    .flex()
                    .flex_col()
                    .flex_none()
                    .max_h(gpui::relative(share / 100.0))
                    .overflow_y_scroll()
                    .px(sz(6.0))
                    .pb(sz(6.0))
                    .children(agents)
            }))
            .child(
                div()
                    .id("rail-settings")
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(sz(9.0))
                    .px(sz(14.0))
                    .py(sz(10.0))
                    .border_t_1()
                    .border_color(p.border)
                    .cursor_pointer()
                    .text_color(p.muted)
                    .hover(|s| s.bg(p.hover))
                    .child(icon("settings", 14.0, p.muted))
                    .child(t(cx, "spaces.settingsLabel"))
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(OpenSettings), cx)),
            )
            .child(
                div()
                    .id("rail-resize")
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .w(sz(5.0))
                    .cursor_col_resize()
                    .on_drag(ResizeWidth, |_, _, _, cx| cx.new(|_| Empty)),
            )
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<ResizeWidth>, _, cx| {
                    let left = f32::from(event.bounds.left());
                    let w = (f32::from(event.event.position.x) - left) / scale;
                    this.drag_width = Some(w.clamp(180.0, 400.0).round());
                    cx.notify();
                }),
            )
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<ResizeAgents>, _, cx| {
                    let height = f32::from(event.bounds.size.height).max(1.0);
                    let below = f32::from(event.bounds.bottom() - event.event.position.y);
                    // the heading and the settings row lie below the line too
                    let share = (below / height) * 100.0 - 10.0;
                    this.drag_share = Some(share.clamp(15.0, 75.0).round());
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.save_sizes(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.save_sizes(cx)),
            )
    }
}

impl Rail {
    fn save_sizes(&mut self, cx: &mut Context<Self>) {
        let (width, share) = (self.drag_width.take(), self.drag_share.take());
        if width.is_none() && share.is_none() {
            return;
        }
        self.store.update(cx, |s, cx| {
            let mut patch = serde_json::Map::new();
            if let Some(width) = width {
                s.prefs.spaces_rail_width = width;
                patch.insert("spacesRailWidth".into(), json!(width));
            }
            if let Some(share) = share {
                s.prefs.spaces_rail_agents = share;
                patch.insert("spacesRailAgents".into(), json!(share));
            }
            s.set_prefs(Value::Object(patch), cx);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::click_tests::{tab, window};
    use gpui::TestAppContext;

    #[gpui::test]
    fn a_recent_folder_that_is_a_workspace_is_gone_to_not_opened_again(cx: &mut TestAppContext) {
        let (store, cx) = window(cx);
        tab(&store, "one", cx);
        let rail = cx.update(|window, cx| cx.new(|cx| Rail::new(store.clone(), window, cx)));
        // the core answers on threads of its own
        let settle = |cx: &mut gpui::VisualTestContext| {
            for _ in 0..20 {
                std::thread::sleep(std::time::Duration::from_millis(20));
                cx.run_until_parked();
            }
        };
        // the list of workspaces the column asks for at first is empty, and must be in before ours
        settle(cx);
        // a folder that exists: the core would gladly make a second workspace of it
        let folder = std::env::temp_dir().to_string_lossy().into_owned();
        let at = json!({ "env": "local", "path": folder });
        let space: Space = serde_json::from_value(json!({
            "id": "here", "kind": "project", "repoRoot": at, "name": "p", "branch": "", "baseBranch": "",
            "path": at, "createdBy": "user", "createdAt": 0, "sessionIds": ["one"], "state": "ready"
        }))
        .unwrap();
        let project = RecentProject {
            env: "local".into(),
            distro: None,
            path: folder,
            opened_at: 0.0,
        };
        rail.update_in(cx, |rail, window, cx| {
            rail.spaces = vec![space];
            rail.space_of.insert("one".into(), "here".into());
            rail.open_recent(&project, window, cx);
        });
        // a second workspace would be made by the core
        settle(cx);
        assert_eq!(rail.read_with(cx, |rail, _| rail.spaces.len()), 1);
        assert_eq!(
            store.read_with(cx, |s, _| s.active.clone()).as_deref(),
            Some("one")
        );
    }
}
