//! The panel at the right (`features/sidebar`): the files, changes, branches and history of the tab's folder.
mod branches;
mod changes;
mod clipboard;
mod files;
mod history;
mod tree_input;
mod widgets;

use super::components::{icon, icon_button, panel};
use super::files::{Entry, Tree};
use super::git::{self, Changes, Commit, CommitFile, Refs, Snapshot};
use super::theme::{self, palette, sz};
use crate::i18n::{t, tf};
use crate::store::{CoreEvent, Store};
use gpui::{
    div, prelude::*, AnyElement, Context, DragMoveEvent, Empty, Entity, SharedString, Window,
};
use gpui_component::input::{InputEvent, InputState, TextareaState};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

const POLL: Duration = Duration::from_secs(3);

/// The tab whose folder is shown.
#[derive(Clone, PartialEq)]
struct Tab {
    id: String,
    cwd: String,
    branch: Option<String>,
    /// Paths of a Windows folder are written with backslashes.
    sep: char,
}

/// What has been read for one tab, kept so that going back to it paints at once.
#[derive(Default)]
struct Data {
    cwd: String,
    tree: Tree,
    expanded: HashSet<String>,
    root_failed: bool,
    /// The folder could not be watched (WSL): it is read again on every poll.
    polling: bool,
    /// The outer `None`: not read yet. The inner one: not a git repository.
    changes: Option<Option<Changes>>,
    changes_loading: bool,
    /// Another reading was asked for while one ran.
    changes_again: bool,
    misses: u8,
    refs: Option<Option<Refs>>,
    log: Option<Option<Vec<Commit>>>,
    commit_files: HashMap<String, Option<Vec<CommitFile>>>,
    open_commit: Option<String>,
    snap: Option<Snapshot>,
    /// Ticks shown at once while git catches up.
    optimistic: HashMap<String, bool>,
    /// The commit message being written.
    draft: String,
    selected: Option<String>,
}

/// A name being typed in the file tree.
enum Edit {
    Rename(String),
    Create { parent: String, is_dir: bool },
}

#[derive(Clone, Copy, PartialEq)]
enum View {
    Files,
    Changes,
    Branches,
    History,
}

impl View {
    const ALL: [View; 4] = [View::Files, View::Changes, View::Branches, View::History];

    fn of(pref: &str) -> Self {
        match pref {
            "changes" => View::Changes,
            "branches" => View::Branches,
            "history" => View::History,
            _ => View::Files,
        }
    }
    fn id(self) -> &'static str {
        match self {
            View::Files => "files",
            View::Changes => "changes",
            View::Branches => "branches",
            View::History => "history",
        }
    }
    fn icon(self) -> &'static str {
        match self {
            View::Files => "folder",
            View::Changes => "diff",
            View::Branches => "git-branch",
            View::History => "rotate-ccw-clock",
        }
    }
    fn label(self) -> &'static str {
        match self {
            View::Files => "sidebar.files",
            View::Changes => "panels.changesTab",
            View::Branches => "sidebar.branches",
            View::History => "sidebar.history",
        }
    }
    fn tip(self) -> &'static str {
        match self {
            View::Files => "sidebar.tip.files",
            View::Changes => "sidebar.tip.changes",
            View::Branches => "sidebar.tip.branches",
            View::History => "sidebar.tip.history",
        }
    }
}

/// The width is being dragged by the panel's left edge.
struct Resize;

pub struct SidePanel {
    store: Entity<Store>,
    tab: Option<Tab>,
    data: HashMap<String, Data>,
    view: View,
    open: bool,
    drag_width: Option<f32>,
    filter: Entity<InputState>,
    branch_filter: Entity<InputState>,
    message: Entity<TextareaState>,
    branch_name: Entity<InputState>,
    creating_branch: bool,
    name: Entity<InputState>,
    edit: Option<Edit>,
    /// The rows of the tree picked with Shift and Cmd/Ctrl, and where a Shift range starts.
    picked: HashSet<String>,
    anchor: Option<String>,
    clip: Option<clipboard::Clip>,
    hide_dotfiles: bool,
    tree_focus: gpui::FocusHandle,
    tree_scroll: gpui::UniformListScrollHandle,
    /// The closed folder a drag rests on, about to open.
    hover_open: Option<(String, gpui::Task<()>)>,
    /// The git action running now.
    busy: Option<&'static str>,
    /// What went wrong last, until it is dismissed.
    notice: Option<SharedString>,
    /// The placeholders are in this language.
    placeholders: SharedString,
}

impl SidePanel {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx));
        let branch_filter = cx.new(|cx| InputState::new(window, cx));
        let branch_name = cx.new(|cx| InputState::new(window, cx));
        let name = cx.new(|cx| InputState::new(window, cx));
        let message = cx.new(|cx| TextareaState::new(window, cx).rows(3));
        for input in [&filter, &branch_filter] {
            cx.subscribe(input, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            })
            .detach();
        }
        cx.subscribe_in(
            &message,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter {
                    secondary: true, ..
                } => this.commit(window, cx),
                _ => {}
            },
        )
        .detach();
        cx.subscribe_in(
            &branch_name,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => this.create_branch(window, cx),
                _ => {}
            },
        )
        .detach();
        cx.subscribe_in(
            &name,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => this.commit_name(window, cx),
                InputEvent::Blur => {
                    this.edit = None;
                    cx.notify();
                }
                _ => {}
            },
        )
        .detach();
        cx.observe_in(&store, window, |this, _, window, cx| {
            this.follow(window, cx);
            cx.notify();
        })
        .detach();
        cx.subscribe(&store, |this, _, event: &CoreEvent, cx| {
            this.on_core(event, cx)
        })
        .detach();
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.refresh(cx);
            }
        })
        .detach();
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(POLL).await;
            let alive = this.update_in(cx, |this, window, cx| {
                if this.open && window.is_window_active() {
                    this.poll(cx);
                }
            });
            if alive.is_err() {
                break;
            }
        })
        .detach();
        let mut panel = Self {
            store,
            tab: None,
            data: HashMap::new(),
            view: View::Files,
            open: false,
            drag_width: None,
            filter,
            branch_filter,
            message,
            branch_name,
            creating_branch: false,
            name,
            edit: None,
            picked: HashSet::new(),
            anchor: None,
            clip: None,
            hide_dotfiles: false,
            tree_focus: cx.focus_handle(),
            tree_scroll: Default::default(),
            hover_open: None,
            busy: None,
            notice: None,
            placeholders: SharedString::default(),
        };
        panel.follow(window, cx);
        panel
    }

    fn data(&self) -> Option<&Data> {
        self.data.get(&self.tab.as_ref()?.id)
    }

    fn data_mut(&mut self) -> Option<&mut Data> {
        self.data.get_mut(&self.tab.as_ref()?.id)
    }

    fn changes(&self) -> Option<&Changes> {
        self.data()?.changes.as_ref()?.as_ref()
    }

    /// Follows the tab in front, its folder and branch, and the chosen view.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let tab = store.active_tab().and_then(|t| {
            let cwd = t.info.cwd.as_ref()?;
            Some(Tab {
                id: t.info.id.clone(),
                cwd: cwd.path().to_string(),
                branch: t.info.git_branch.clone(),
                sep: if cwd.kind_name() == "windows" {
                    '\\'
                } else {
                    '/'
                },
            })
        });
        let view = View::of(&store.prefs.sidebar_view);
        let open = store.prefs.sidebar_open;
        let switched = view != self.view || open != self.open;
        self.view = view;
        self.open = open;
        if tab == self.tab {
            if switched {
                self.refresh(cx);
            }
            return;
        }
        let old = std::mem::replace(&mut self.tab, tab.clone());
        let same_tab = old.as_ref().map(|t| &t.id) == tab.as_ref().map(|t| &t.id);
        if !same_tab {
            let written = self.message.read(cx).value().to_string();
            if let Some(data) = old.as_ref().and_then(|t| self.data.get_mut(&t.id)) {
                data.draft = written;
            }
            if let Some(old) = &old {
                self.watch(&old.id, Vec::new(), cx);
            }
            self.edit = None;
            self.notice = None;
            self.creating_branch = false;
        }
        if let Some(tab) = &tab {
            let data = self.data.entry(tab.id.clone()).or_default();
            if data.cwd != tab.cwd {
                // a new folder is a new root; only what was typed stays
                *data = Data {
                    cwd: tab.cwd.clone(),
                    expanded: HashSet::from([String::new()]),
                    draft: std::mem::take(&mut data.draft),
                    ..Data::default()
                };
            }
        }
        if !same_tab {
            let draft = self.data().map(|d| d.draft.clone()).unwrap_or_default();
            self.message
                .update(cx, |input, cx| input.set_value(draft, window, cx));
        }
        self.refresh(cx);
    }

    /// Reads again everything the view in front shows.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.open || self.tab.is_none() {
            return;
        }
        // the count in the header is shown whatever the view
        self.load_changes(cx);
        match self.view {
            View::Files => self.reload_tree(cx),
            View::Changes | View::Branches => {
                self.load_refs(cx);
                self.load_snapshot(cx);
            }
            View::History => self.load_log(cx),
        }
    }

    fn poll(&mut self, cx: &mut Context<Self>) {
        self.load_changes(cx);
        if self.view == View::Files && self.data().is_some_and(|d| d.polling) {
            self.reload_tree(cx);
        }
    }

    /// Asks the core for something about one tab and keeps the answer with that tab.
    fn fetch<T: for<'de> Deserialize<'de> + 'static>(
        &mut self,
        channel: &'static str,
        payload: Value,
        cx: &mut Context<Self>,
        apply: impl FnOnce(&mut Self, Option<T>, &mut Context<Self>) + 'static,
    ) {
        let backend = self.store.read(cx).backend.clone();
        cx.spawn(async move |this, cx| {
            let answer = git::ask::<T>(&backend, channel, payload).await;
            let _ = this.update(cx, |this, cx| {
                apply(this, answer, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// As [`Self::fetch`], for readings on a timer: the answer says whether there is anything to draw again, so
    /// that an idle window stays still.
    fn refetch<T: for<'de> Deserialize<'de> + 'static>(
        &mut self,
        channel: &'static str,
        payload: Value,
        cx: &mut Context<Self>,
        apply: impl FnOnce(&mut Self, Option<T>, &mut Context<Self>) -> bool + 'static,
    ) {
        let backend = self.store.read(cx).backend.clone();
        cx.spawn(async move |this, cx| {
            let answer = git::ask::<T>(&backend, channel, payload).await;
            let _ = this.update(cx, |this, cx| {
                if apply(this, answer, cx) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn load_changes(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.tab.as_ref().map(|t| t.id.clone()) else {
            return;
        };
        self.load_changes_of(id, cx);
    }

    /// One reading at a time: a slow git on a big repository must not pile up processes.
    fn load_changes_of(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(data) = self.data.get_mut(&id) else {
            return;
        };
        if data.changes_loading {
            data.changes_again = true;
            return;
        }
        data.changes_loading = true;
        let cwd = data.cwd.clone();
        self.refetch::<Changes>(
            "git:changes",
            json!({ "sessionId": id }),
            cx,
            move |this, answer, cx| {
                let Some(data) = this.data.get_mut(&id) else {
                    return false;
                };
                data.changes_loading = false;
                if data.cwd != cwd {
                    this.load_changes_of(id, cx);
                    return true;
                }
                let again = std::mem::take(&mut data.changes_again);
                let had = matches!(data.changes, Some(Some(_)));
                // a single empty answer (git timed out) must not empty the list: wait for a second one
                data.misses = if answer.is_none() {
                    data.misses.saturating_add(1)
                } else {
                    0
                };
                let mut redraw = false;
                if answer.is_some() || !had || data.misses >= 2 {
                    let changed = data.changes.as_ref() != Some(&answer);
                    data.changes = Some(answer);
                    redraw = changed || !data.optimistic.is_empty();
                    if !again {
                        data.optimistic.clear();
                    }
                    let shown = this.tab.as_ref().is_some_and(|t| t.id == id);
                    if changed && shown {
                        match this.view {
                            View::Files => this.reload_tree(cx),
                            View::Changes | View::Branches => this.load_refs(cx),
                            View::History => this.load_log(cx),
                        }
                    }
                }
                if again {
                    this.load_changes_of(id, cx);
                }
                redraw
            },
        );
    }

    fn load_refs(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.tab.as_ref().map(|t| t.id.clone()) else {
            return;
        };
        self.fetch::<Refs>(
            "git:refs",
            json!({ "sessionId": id }),
            cx,
            move |this, refs, _| {
                if let Some(data) = this.data.get_mut(&id) {
                    data.refs = Some(refs);
                }
            },
        );
    }

    fn load_snapshot(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.tab.as_ref().map(|t| t.id.clone()) else {
            return;
        };
        self.fetch::<Snapshot>(
            "git:syncStatus",
            json!({ "sessionId": id }),
            cx,
            move |this, snap, _| {
                if let (Some(data), Some(snap)) = (this.data.get_mut(&id), snap) {
                    data.snap = Some(snap);
                }
            },
        );
    }

    fn load_log(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.tab.as_ref().map(|t| t.id.clone()) else {
            return;
        };
        self.fetch::<Vec<Commit>>(
            "git:log",
            json!({ "sessionId": id, "limit": 100 }),
            cx,
            move |this, log, _| {
                if let Some(data) = this.data.get_mut(&id) {
                    data.log = Some(log);
                }
            },
        );
    }

    fn reload_tree(&mut self, cx: &mut Context<Self>) {
        let Some(data) = self.data() else {
            return;
        };
        let dirs: Vec<String> = data.expanded.iter().cloned().collect();
        for dir in &dirs {
            self.load_dir(dir.clone(), cx);
        }
        if let Some(id) = self.tab.as_ref().map(|t| t.id.clone()) {
            self.watch(&id, dirs, cx);
        }
    }

    fn load_dir(&mut self, rel: String, cx: &mut Context<Self>) {
        #[derive(Deserialize)]
        struct Listed {
            ok: bool,
            #[serde(default)]
            entries: Vec<Entry>,
        }
        let Some(tab) = self.tab.clone() else {
            return;
        };
        self.fetch::<Listed>(
            "fs:list",
            json!({ "sessionId": tab.id, "rel": rel }),
            cx,
            move |this, listed, _| {
                let Some(data) = this.data.get_mut(&tab.id) else {
                    return;
                };
                if data.cwd != tab.cwd {
                    return;
                }
                match listed {
                    Some(listed) if listed.ok => {
                        if rel.is_empty() {
                            data.root_failed = false;
                        }
                        data.tree.insert(rel, listed.entries);
                    }
                    _ if rel.is_empty() && !data.tree.contains_key("") => data.root_failed = true,
                    _ => {}
                }
            },
        );
    }

    /// Tells the core which folders are open, so it can say when they change.
    fn watch(&mut self, id: &str, dirs: Vec<String>, cx: &mut Context<Self>) {
        #[derive(Deserialize)]
        struct Watched {
            polling: bool,
        }
        let id = id.to_string();
        let backend = self.store.read(cx).backend.clone();
        let answer = super::viewer::watch::watch(&backend, &id, "panel", dirs, cx);
        cx.spawn(async move |this, cx| {
            let Ok(Ok(answer)) = answer.await else {
                return;
            };
            let _ = this.update(cx, |this, _| {
                if let (Some(data), Ok(watched)) = (
                    this.data.get_mut(&id),
                    serde_json::from_value::<Watched>(answer),
                ) {
                    data.polling = watched.polling;
                }
            });
        })
        .detach();
    }

    fn on_core(&mut self, event: &CoreEvent, cx: &mut Context<Self>) {
        let Some(tab) = self.tab.clone() else {
            return;
        };
        let p = &event.payload;
        let mine = || {
            p["sessionIds"]
                .as_array()
                .is_some_and(|ids| ids.iter().any(|x| x.as_str() == Some(&tab.id)))
        };
        match event.channel.as_str() {
            "fs:changed" if p["id"].as_str() == Some(&tab.id) && self.open => {
                for dir in p["dirs"].as_array().into_iter().flatten() {
                    if let Some(dir) = dir.as_str() {
                        self.load_dir(dir.to_string(), cx);
                    }
                }
                self.load_changes(cx);
            }
            "git:syncChanged" if mine() => {
                if let Ok(snap) = serde_json::from_value::<Snapshot>(p["snapshot"].clone()) {
                    if let Some(data) = self.data_mut() {
                        let moved = data.snap.as_ref().is_none_or(|old| {
                            old.head_sha != snap.head_sha || old.fetched_at != snap.fetched_at
                        });
                        data.snap = Some(snap);
                        if moved && self.open {
                            match self.view {
                                View::Changes | View::Branches => self.load_refs(cx),
                                View::History => self.load_log(cx),
                                View::Files => {}
                            }
                        }
                        cx.notify();
                    }
                }
            }
            "git:repoChanged" if mine() => self.refresh(cx),
            _ => {}
        }
    }

    fn set_view(&mut self, view: View, cx: &mut Context<Self>) {
        self.store.update(cx, |s, cx| {
            s.set_prefs(json!({ "sidebarView": view.id() }), cx)
        });
    }

    fn fail(&mut self, reason: &str, cx: &mut Context<Self>) {
        self.notice = Some(crate::i18n::tf(
            cx,
            "sidebar.gitFailed",
            &[("reason", reason)],
        ));
        cx.notify();
    }

    fn header(&mut self, width: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let count = self.changes().map_or(0, |c| c.files.len());
        let segments: Vec<AnyElement> = View::ALL
            .into_iter()
            .map(|view| {
                let on = view == self.view;
                div()
                    .id(view.id())
                    .h(sz(26.0))
                    .px(sz(match (on, width >= 200.0) {
                        (true, true) => 10.0,
                        (false, true) => 8.0,
                        _ => 4.0,
                    }))
                    .flex()
                    .items_center()
                    .gap(sz(6.0))
                    .when(on, |s| s.min_w_0())
                    .when(!on, |s| s.flex_none())
                    .rounded(sz(theme::RADIUS_SM - 2.0))
                    .cursor_pointer()
                    .when(on, |s| s.bg(p.hover))
                    .hover(|s| s.bg(p.hover))
                    .child(icon(view.icon(), 13.0, if on { p.fg } else { p.muted }))
                    .when(on && width >= 200.0, |s| {
                        s.child(
                            div()
                                .truncate()
                                .font_family(theme::FONT_MEDIUM)
                                .text_size(sz(12.0))
                                .child(t(cx, view.label())),
                        )
                    })
                    .when(view == View::Changes && count > 0, |s| {
                        s.child(
                            div()
                                .px(sz(5.0))
                                .rounded_full()
                                .bg(p.border)
                                .text_size(sz(10.0))
                                .text_color(p.muted)
                                .child(count.to_string()),
                        )
                    })
                    .tooltip(widgets::tip(t(cx, view.tip())))
                    .on_click(cx.listener(move |this, _, _, cx| this.set_view(view, cx)))
                    .into_any_element()
            })
            .collect();
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .p(sz(8.0))
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .items_center()
                    .gap(sz(2.0))
                    .p(sz(2.0))
                    .rounded(sz(theme::RADIUS_SM))
                    .bg(p.surface)
                    .children(segments),
            )
            .child(
                icon_button("close-panel", "chevron-right", cx).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.store
                            .update(cx, |s, cx| s.set_prefs(json!({ "sidebarOpen": false }), cx));
                    },
                )),
            )
    }

    /// The inputs are made once: their placeholders follow the language.
    fn translate_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let marker = t(cx, "panels.filterFiles");
        if self.placeholders == marker {
            return;
        }
        self.placeholders = marker.clone();
        self.filter
            .update(cx, |i, cx| i.set_placeholder(marker, window, cx));
        let text = t(cx, "files.filter");
        self.branch_filter
            .update(cx, |i, cx| i.set_placeholder(text, window, cx));
        let key = if cfg!(target_os = "macos") {
            "⌘+Enter"
        } else {
            "Ctrl+Enter"
        };
        let text = tf(cx, "panels.commitPlaceholder", &[("key", key)]);
        self.message
            .update(cx, |i, cx| i.set_placeholder(text, window, cx));
        let text = t(cx, "sidebar.branchName");
        self.branch_name
            .update(cx, |i, cx| i.set_placeholder(text, window, cx));
    }
}

impl Render for SidePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        self.translate_inputs(window, cx);
        let scale = self.store.read(cx).prefs.ui_scale;
        let preferred = self
            .drag_width
            .unwrap_or(self.store.read(cx).prefs.file_panel_width);
        // in a narrow window both columns give way, so the terminal keeps some room
        let room = f32::from(window.viewport_size().width) / scale;
        let width = preferred.min(((room - 280.0) / 2.0).max(160.0));
        let body = if self.tab.is_none() {
            // no tab, so there is no folder to say anything about
            widgets::message(t(cx, "tab.noSessions"), cx).into_any_element()
        } else {
            match self.view {
                View::Files => self.files_view(cx),
                View::Changes => self.changes_view(cx),
                View::Branches => self.branches_view(cx),
                View::History => self.history_view(cx),
            }
        };
        panel(cx)
            .id("side-panel")
            .relative()
            .w(sz(width))
            .flex_none()
            .h_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .text_size(sz(12.5))
            .child(self.header(width, cx))
            .children(self.notice.clone().map(|notice| {
                div()
                    .id("panel-notice")
                    .mx(sz(8.0))
                    .mb(sz(6.0))
                    .p(sz(8.0))
                    .max_h(sz(96.0))
                    .overflow_y_scroll()
                    .rounded(sz(theme::RADIUS_SM))
                    .border_1()
                    .border_color(p.danger.opacity(0.4))
                    .text_color(p.danger)
                    .text_size(sz(11.5))
                    .cursor_pointer()
                    .child(notice)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.notice = None;
                        cx.notify();
                    }))
            }))
            .child(div().flex_1().min_h_0().flex().flex_col().child(body))
            .child(
                widgets::resize_handle("side-resize")
                    .left_0()
                    .on_drag(Resize, |_, _, _, cx| cx.new(|_| Empty)),
            )
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<Resize>, _, cx| {
                    let right = f32::from(event.bounds.right());
                    let w = (right - f32::from(event.event.position.x)) / scale;
                    this.drag_width = Some(w.clamp(200.0, 600.0).round());
                    cx.notify();
                }),
            )
            .on_mouse_up(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| this.save_width(cx)),
            )
            .on_mouse_up_out(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| this.save_width(cx)),
            )
    }
}

impl SidePanel {
    fn save_width(&mut self, cx: &mut Context<Self>) {
        if let Some(width) = self.drag_width.take() {
            self.store.update(cx, |s, cx| {
                s.prefs.file_panel_width = width;
                s.set_prefs(json!({ "filePanelWidth": width }), cx)
            });
        }
    }
}
