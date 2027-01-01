//! The Settings dialog: a search box, the categories on the left, and each setting with a plain name and one line
//! of explanation. Changes are saved at once. Everything is reached with Tab and pressed with Enter or Space.
mod agents;
mod controls;
pub mod schema;

use super::components::{icon, Kind};
use super::theme::{self, palette, sz};
use crate::i18n::{both, t, tf};
use crate::platform::commands::set_pref;
use crate::platform::sound::{self, Alert};
use crate::platform::{take_request, Request, System};
use crate::store::{Overlay, Store};
use controls::Field;
use gpui::{
    div, prelude::*, AnyElement, Context, Entity, FocusHandle, ScrollHandle, SharedString,
    Subscription, Window,
};
use gpui_component::input::{Escape, Input, InputEvent, InputState};
use schema::{Control, Setting, CATEGORIES, SETTINGS};
use serde_json::{json, Value};
use std::collections::HashMap;

/// A step that wants a second press before it destroys something.
#[derive(Clone, PartialEq)]
enum Confirm {
    ClearHistory,
    Restore(&'static str),
}

pub struct Settings {
    store: Entity<Store>,
    search: Entity<InputState>,
    category: &'static str,
    shown: bool,
    confirm: Option<Confirm>,
    /// What a press just did, shown beside its button.
    done: Option<&'static str>,
    /// The text fields, made when first shown.
    fields: HashMap<String, Field>,
    /// One per row, to scroll the row with the keyboard into view.
    rows: HashMap<String, FocusHandle>,
    focused_row: Option<usize>,
    scroll: ScrollHandle,
    /// Whether the agents' copies of Arctri's commands are there (`agents:agentSkills`).
    skills: Value,
    hooks: Value,
    _search: Subscription,
}

impl Settings {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx));
        let subscription = cx.subscribe(&search, |view: &mut Self, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                view.scroll.scroll_to_item(0);
                cx.notify();
            }
        });
        cx.observe_in(&store, window, |view, store, window, cx| {
            let open = store.read(cx).overlay == Some(Overlay::Settings);
            if open && !view.shown {
                view.opened(window, cx);
            }
            view.shown = open;
            cx.notify();
        })
        .detach();
        cx.observe_global::<System>(|_, cx| cx.notify()).detach();
        Self {
            store,
            search,
            category: "general",
            shown: false,
            confirm: None,
            done: None,
            fields: HashMap::new(),
            rows: HashMap::new(),
            focused_row: None,
            scroll: ScrollHandle::new(),
            skills: Value::Null,
            hooks: Value::Null,
            _search: subscription,
        }
    }

    fn opened(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = match take_request(cx) {
            Some(Request::Settings(category)) => category,
            // a screenshot can start at any category: `ARCTRI_SETTINGS=agents`
            _ => cfg!(feature = "screenshot")
                .then(|| std::env::var("ARCTRI_SETTINGS").ok())
                .flatten()
                .and_then(|wanted| CATEGORIES.iter().find(|c| c.0 == wanted))
                .map_or(self.category, |c| c.0),
        };
        self.category = wanted;
        self.confirm = None;
        self.done = None;
        self.fields.clear();
        self.scroll.scroll_to_item(0);
        let placeholder = t(cx, "system.settings.search");
        self.search.update(cx, |input, cx| {
            input.set_placeholder(placeholder, window, cx);
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
        self.load_agents(cx);
    }

    fn show_category(&mut self, id: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.category = id;
        self.confirm = None;
        self.done = None;
        self.scroll.scroll_to_item(0);
        self.search
            .update(cx, |input, cx| input.set_value("", window, cx));
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_all(cx);
        self.store.update(cx, |s, cx| s.show(None, window, cx));
    }

    pub(super) fn save(&mut self, patch: Value, cx: &mut Context<Self>) {
        self.done = None;
        set_pref(&self.store, patch, cx);
    }

    /// The settings on screen: of the category, or of the whole dialog that the search finds.
    fn visible(&self, cx: &Context<Self>) -> Vec<&'static Setting> {
        let query = self.search.read(cx).value();
        let query = query.trim();
        SETTINGS
            .iter()
            .filter(|s| cfg!(windows) || !s.windows_only)
            .filter(|s| {
                if query.is_empty() {
                    return s.category == self.category;
                }
                let title = both(cx, &format!("system.set.{}", s.id));
                let hint = both(cx, &format!("system.set.{}.hint", s.id));
                let category = both(cx, &format!("system.category.{}", s.category));
                schema::matches(
                    &[
                        &title.0,
                        &title.1,
                        &hint.0,
                        &hint.1,
                        &category.0,
                        &category.1,
                        s.words,
                        s.id,
                    ],
                    query,
                )
            })
            .collect()
    }

    /// The control of one setting, on the right of its name.
    fn control(
        &mut self,
        setting: &'static Setting,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        let prefs = self.store.read(cx).prefs.clone();
        let id = setting.id;
        let flag = |key: &str| match key {
            "backgroundDaemon" => prefs.background_daemon,
            "spacesRailOpen" => prefs.spaces_rail_open,
            "sidebarOpen" => prefs.sidebar_open,
            "agentNormalBuffer" => prefs.agent_normal_buffer,
            "osc52" => prefs.osc52,
            "autoMergeWorktrees" => prefs.auto_merge_worktrees,
            "agentNotifications" => prefs.agent_notifications,
            "agentToast" => prefs.agent_toast,
            "agentSoundAttention" => prefs.agent_sound_attention,
            "agentSoundDone" => prefs.agent_sound_done,
            "gitAutoFetch" => prefs.git_auto_fetch,
            "updateAuto" => prefs.updates.auto_check,
            _ => false,
        };
        let number = |key: &str| match key {
            "historyLimit" => prefs.history_limit,
            "fontSize" => prefs.font_size,
            "scrollback" => prefs.scrollback,
            "spacesRailWidth" => prefs.spaces_rail_width.round() as u32,
            "spacesRailAgents" => prefs.spaces_rail_agents.round() as u32,
            "filePanelWidth" => prefs.file_panel_width.round() as u32,
            "viewerWidth" => prefs.viewer_width.round() as u32,
            _ => 0,
        };
        match setting.control {
            Control::Toggle => {
                let on = flag(id);
                controls::toggle(id, on, cx)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        let patch = if id == "updateAuto" {
                            let mut updates = json!({ "autoCheck": !on });
                            if let Some(channel) = &view.store.read(cx).prefs.updates.channel {
                                updates["channel"] = json!(channel);
                            }
                            json!({ "updates": updates })
                        } else {
                            json!({ id: !on })
                        };
                        view.save(patch, cx);
                    }))
                    .into_any_element()
            }
            Control::Choice(choices) => {
                let now = match id {
                    "language" => prefs.language.clone(),
                    "theme" => prefs.theme.clone(),
                    "sidebarView" => prefs.sidebar_view.clone(),
                    _ => prefs.conpty_mode.clone(),
                };
                let items = choices
                    .iter()
                    .map(|(value, label)| (value.to_string(), t(cx, label), now == *value))
                    .collect();
                self.segments(id, items, move |value| json!({ id: value }), cx)
            }
            Control::Scale => {
                let items = [0.9f32, 1.0, 1.1, 1.25, 1.5]
                    .iter()
                    .map(|v| {
                        let percent = format!("{}%", (v * 100.0).round());
                        (
                            v.to_string(),
                            percent.into(),
                            (prefs.ui_scale - v).abs() < 0.001,
                        )
                    })
                    .collect();
                self.segments(
                    id,
                    items,
                    |value| json!({ "uiScale": value.parse::<f64>().map(|v| (v * 100.0).round() / 100.0).unwrap_or(1.0) }),
                    cx,
                )
            }
            Control::Channel => {
                // unset follows the installed version: a prerelease follows beta
                let now = prefs.updates.channel.clone().unwrap_or_else(|| {
                    let pre = crate::platform::VERSION.contains('-');
                    if pre { "beta" } else { "stable" }.into()
                });
                let items = ["stable", "beta"]
                    .iter()
                    .map(|c| {
                        (
                            c.to_string(),
                            t(cx, &format!("update.channel.{c}")),
                            now == *c,
                        )
                    })
                    .collect();
                let auto = prefs.updates.auto_check;
                self.segments(
                    id,
                    items,
                    move |value| json!({ "updates": { "autoCheck": auto, "channel": value } }),
                    cx,
                )
            }
            Control::Shell => {
                let chosen = prefs.default_profile.clone().unwrap_or_default();
                let auto = if cfg!(target_os = "macos") {
                    "settings.defaultProfile.autoMac"
                } else {
                    "settings.defaultProfile.auto"
                };
                let mut items = vec![(String::new(), t(cx, auto), chosen.is_empty())];
                items.extend(self.store.read(cx).profiles.iter().map(|profile| {
                    (
                        profile.id.clone(),
                        profile.label.clone().into(),
                        chosen == profile.id,
                    )
                }));
                self.segments(id, items, |value| json!({ "defaultProfile": value }), cx)
            }
            Control::Cursor => {
                let mut row = controls::group(cx);
                for (i, style) in ["bar", "block", "underline"].into_iter().enumerate() {
                    let on = prefs.cursor_style == style;
                    let shape = div().bg(if on { p.accent_fg } else { p.muted });
                    let shape = match style {
                        "bar" => shape.w(sz(2.0)).h(sz(13.0)),
                        "block" => shape.w(sz(8.0)).h(sz(13.0)),
                        _ => shape.w(sz(9.0)).h(sz(2.0)).mt(sz(11.0)),
                    };
                    row = row.child(
                        controls::segment(("cursor", i), on, cx)
                            .child(shape)
                            .child(t(cx, &format!("settings.cursorStyle.{style}")))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.save(json!({ "cursorStyle": style }), cx)
                            })),
                    );
                }
                row.into_any_element()
            }
            Control::Number { min, max, step } => {
                self.stepper(id, number(id), (min, max, step), window, cx)
            }
            Control::ClearHistory => {
                if self.confirm == Some(Confirm::ClearHistory) {
                    div()
                        .flex()
                        .items_center()
                        .gap(sz(6.0))
                        .child(
                            div()
                                .text_size(sz(12.0))
                                .text_color(p.danger)
                                .child(t(cx, "system.confirm.history")),
                        )
                        .child(
                            controls::action("history-no", t(cx, "common.cancel"), Kind::Ghost, cx)
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.confirm = None;
                                    cx.notify();
                                })),
                        )
                        .child(
                            controls::action(
                                "history-yes",
                                t(cx, "settings.clearHistory"),
                                Kind::Secondary,
                                cx,
                            )
                            .border_color(p.danger)
                            .text_color(p.danger)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.store
                                    .read(cx)
                                    .backend
                                    .send("history:clear", Value::Null);
                                view.confirm = None;
                                view.done = Some("clearHistory");
                                cx.notify();
                            })),
                        )
                        .into_any_element()
                } else {
                    let button = controls::action(
                        "history-clear",
                        t(cx, "settings.clearHistory"),
                        Kind::Secondary,
                        cx,
                    )
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.confirm = Some(Confirm::ClearHistory);
                        cx.notify();
                    }));
                    self.with_done(id, "settings.historyCleared", button, cx)
                }
            }
            Control::ClearRecent => {
                let count = prefs.recent_projects.len().to_string();
                div()
                    .flex()
                    .items_center()
                    .gap(sz(8.0))
                    .child(div().text_size(sz(12.0)).text_color(p.muted).child(tf(
                        cx,
                        "system.recent.count",
                        &[("n", &count)],
                    )))
                    .child(
                        controls::action(
                            "recent-clear",
                            t(cx, "menu.clearRecent"),
                            Kind::Secondary,
                            cx,
                        )
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.save(json!({ "recentProjects": [] }), cx)
                        })),
                    )
                    .into_any_element()
            }
            Control::Sound => {
                let (on, kind) = if id == "agentSoundDone" {
                    (prefs.agent_sound_done, Alert::Done)
                } else {
                    (prefs.agent_sound_attention, Alert::Attention)
                };
                div()
                    .flex()
                    .items_center()
                    .gap(sz(10.0))
                    .child(
                        controls::action(
                            SharedString::from(format!("play-{id}")),
                            t(cx, "settings.sound.play"),
                            Kind::Secondary,
                            cx,
                        )
                        .debug_selector(move || format!("play-{id}"))
                        .on_click(move |_, _, _| sound::play(kind)),
                    )
                    .child(controls::toggle(id, on, cx).on_click(
                        cx.listener(move |view, _, _, cx| view.save(json!({ id: !on }), cx)),
                    ))
                    .into_any_element()
            }
            Control::Version => div()
                .flex()
                .items_center()
                .gap(sz(10.0))
                .child(
                    div()
                        .font_family(theme::FONT_MONO)
                        .text_size(sz(12.0))
                        .child(crate::platform::VERSION),
                )
                .child(
                    controls::action("check-updates", t(cx, "update.checkNow"), Kind::Primary, cx)
                        .on_click(cx.listener(|view, _, window, cx| {
                            crate::ui::update::check_now(&view.store, window, cx)
                        })),
                )
                .into_any_element(),
            Control::ResetHints => {
                let button = controls::action(
                    "reset-hints",
                    t(cx, "system.hints.reset"),
                    Kind::Secondary,
                    cx,
                )
                .on_click(cx.listener(|view, _, _, cx| {
                    view.save(json!({ "dismissedHints": [] }), cx);
                    view.done = Some("dismissedHints");
                }));
                self.with_done(id, "system.hints.done", button, cx)
            }
            Control::Diagnostics => {
                let copy = |channel: &'static str, what: &'static str| {
                    cx.listener(move |view: &mut Self, _: &gpui::ClickEvent, _, cx| {
                        crate::platform::commands::copy_answer(&view.store, channel, cx);
                        view.done = Some(what);
                        cx.notify();
                    })
                };
                let diagnostics = copy("app:diagnostics", "diagnostics");
                let log = copy("app:logTail", "diagnostics");
                let buttons = div()
                    .id("copy-buttons")
                    .flex()
                    .gap(sz(6.0))
                    .child(
                        controls::action(
                            "copy-diagnostics",
                            t(cx, "settings.diagnostics"),
                            Kind::Secondary,
                            cx,
                        )
                        .on_click(diagnostics),
                    )
                    .child(
                        controls::action(
                            "copy-log",
                            t(cx, "settings.copyLog"),
                            Kind::Secondary,
                            cx,
                        )
                        .on_click(log),
                    );
                self.with_done(id, "block.copied", buttons, cx)
            }
            Control::DataFolder => controls::action(
                "data-folder",
                t(cx, "toolbar.openFolder"),
                Kind::Secondary,
                cx,
            )
            .on_click(|_, _, cx| cx.reveal_path(&crate::paths::user_data()))
            .into_any_element(),
            // drawn over the whole width of their row
            Control::Preview | Control::Agents | Control::TaskGates => div().into_any_element(),
        }
    }

    fn with_done(
        &self,
        id: &str,
        key: &str,
        button: impl IntoElement,
        cx: &Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        div()
            .flex()
            .items_center()
            .gap(sz(8.0))
            .when(self.done == Some(id), |s| {
                s.child(div().text_size(sz(12.0)).text_color(p.ok).child(t(cx, key)))
            })
            .child(button)
            .into_any_element()
    }

    /// One row: the name, its explanation, what is wrong with it, and the control.
    fn row(
        &mut self,
        setting: &'static Setting,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let p = palette(cx);
        let title = t(cx, &format!("system.set.{}", setting.id));
        let hint = t(cx, &format!("system.set.{}.hint", setting.id));
        let block = match setting.control {
            Control::Preview => Some(controls::preview(&self.store.read(cx).prefs, cx)),
            Control::Agents => Some(self.agent_cards(window, cx)),
            Control::TaskGates => Some(self.task_gates(window, cx)),
            _ => None,
        };
        let control = block.is_none().then(|| self.control(setting, window, cx));
        // under the control: why the typed value is refused
        let error = self.error(setting.id, cx);
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(sz(8.0))
            .py(sz(13.0))
            .border_b_1()
            .border_color(p.border)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(sz(12.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(sz(210.0))
                            .flex()
                            .flex_col()
                            .gap(sz(3.0))
                            .child(div().font_family(theme::FONT_MEDIUM).child(title))
                            .child(div().text_size(sz(11.5)).text_color(p.muted).child(hint))
                            .when(setting.new_tabs, |s| {
                                s.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(sz(5.0))
                                        .text_size(sz(11.0))
                                        .text_color(p.warn)
                                        .child(icon("info", 11.0, p.warn))
                                        .child(t(cx, "settings.restartNote")),
                                )
                            }),
                    )
                    .children(control),
            )
            .children(error.map(|text| {
                div()
                    .flex()
                    .justify_end()
                    .text_size(sz(11.5))
                    .text_color(p.danger)
                    .child(text)
            }))
            .children(block)
    }

    fn restore_bar(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let p = palette(cx);
        let category = self.category;
        let bar = div()
            .flex_none()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(sz(8.0))
            .py(sz(14.0));
        if schema::restored_keys(category).is_empty() {
            return bar;
        }
        if self.confirm == Some(Confirm::Restore(category)) {
            bar.child(
                div()
                    .text_size(sz(12.0))
                    .text_color(p.muted)
                    .child(t(cx, "system.confirm.restore")),
            )
            .child(
                controls::action("restore-no", t(cx, "common.cancel"), Kind::Ghost, cx).on_click(
                    cx.listener(|view, _, _, cx| {
                        view.confirm = None;
                        cx.notify();
                    }),
                ),
            )
            .child(
                controls::action("restore-yes", t(cx, "system.restore"), Kind::Primary, cx)
                    .on_click(cx.listener(move |view, _, _, cx| view.restore(category, cx))),
            )
        } else {
            bar.child(
                controls::action("restore", t(cx, "system.restore"), Kind::Ghost, cx)
                    .text_color(p.muted)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.confirm = Some(Confirm::Restore(category));
                        cx.notify();
                    })),
            )
        }
    }

    fn restore(&mut self, category: &'static str, cx: &mut Context<Self>) {
        let defaults = arctri_core::persistence::prefs::defaults();
        let patch: serde_json::Map<String, Value> = schema::restored_keys(category)
            .into_iter()
            .map(|key| {
                // no key means "the system's shell", which a patch can only say with an empty one
                let value = defaults.get(key).cloned().unwrap_or_else(|| json!(""));
                (key.to_string(), value)
            })
            .collect();
        self.confirm = None;
        self.fields.clear();
        self.save(Value::Object(patch), cx);
        cx.notify();
    }

    fn sidebar(&mut self, searching: bool, narrow: bool, cx: &mut Context<Self>) -> gpui::Div {
        let p = palette(cx);
        let mut list = div()
            .w(sz(if narrow { 150.0 } else { 196.0 }))
            .flex_none()
            .flex()
            .flex_col()
            .gap(sz(2.0))
            .p(sz(10.0))
            .border_r_1()
            .border_color(p.border);
        for (i, (id, name)) in CATEGORIES.into_iter().enumerate() {
            let on = !searching && self.category == id;
            list = list.child(
                div()
                    .id(("category", i))
                    .tab_index(0)
                    .flex()
                    .items_center()
                    .gap(sz(9.0))
                    .h(sz(32.0))
                    .px(sz(10.0))
                    .rounded(sz(theme::RADIUS_SM))
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .cursor_pointer()
                    .text_size(sz(12.5))
                    .text_color(if on { p.fg } else { p.muted })
                    .when(on, |s| s.bg(p.surface))
                    .hover(|s| s.bg(p.hover))
                    .focus_visible(|s| s.border_color(p.fg))
                    .child(icon(name, 14.0, if on { p.fg } else { p.muted }))
                    .child(
                        div()
                            .truncate()
                            .child(t(cx, &format!("system.category.{id}"))),
                    )
                    .on_click(
                        cx.listener(move |view, _, window, cx| view.show_category(id, window, cx)),
                    ),
            );
        }
        list
    }
}

impl Render for Settings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let rem = f32::from(window.rem_size()) / 16.0;
        let view_size = window.viewport_size();
        let width = f32::min(880.0, f32::from(view_size.width) / rem - 24.0);
        let height = f32::min(620.0, f32::from(view_size.height) / rem - 24.0);
        let searching = !self.search.read(cx).value().trim().is_empty();
        let visible = self.visible(cx);

        // the rows are the children of the scrolled list, so a row can be scrolled to by its place
        let mut content: Vec<AnyElement> = Vec::new();
        let mut focused = None;
        let mut category = "";
        for setting in &visible {
            if searching && setting.category != category {
                category = setting.category;
                content.push(
                    div()
                        .flex_none()
                        .pt(sz(14.0))
                        .text_size(sz(10.5))
                        .text_color(p.subtle)
                        .child(t(cx, &format!("system.category.{category}")).to_uppercase())
                        .into_any_element(),
                );
            }
            let handle = self
                .rows
                .entry(setting.id.to_string())
                .or_insert_with(|| cx.focus_handle())
                .clone();
            if handle.contains_focused(window, cx) {
                focused = Some(content.len());
            }
            let row = self.row(setting, window, cx).track_focus(&handle);
            content.push(row.into_any_element());
        }
        if focused != self.focused_row {
            self.focused_row = focused;
            // the cards are taller than the view: leave the scroll to the person there
            if let Some(at) = focused.filter(|_| self.category != "agents") {
                self.scroll.scroll_to_item(at);
            }
        }
        if visible.is_empty() {
            content.push(
                div()
                    .py(sz(24.0))
                    .text_color(p.muted)
                    .child(t(cx, "system.settings.nothing"))
                    .into_any_element(),
            );
        } else if !searching {
            content.push(self.restore_bar(cx).into_any_element());
        }

        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(sz(14.0))
            .px(sz(18.0))
            .h(sz(58.0))
            .border_b_1()
            .border_color(p.border)
            .child(
                div()
                    .flex_none()
                    .w(sz(if width < 700.0 { 118.0 } else { 164.0 }))
                    .font_family(theme::FONT_MEDIUM)
                    .text_size(sz(15.0))
                    .child(t(cx, "settings.title")),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap(sz(8.0))
                    .h(sz(34.0))
                    .px(sz(10.0))
                    .rounded(sz(theme::RADIUS_SM))
                    .bg(p.surface)
                    .border_1()
                    .border_color(p.border_strong)
                    .child(icon("search", 14.0, p.muted))
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&self.search).appearance(false)),
                    ),
            )
            .child(
                div()
                    .id("settings-close")
                    .tab_index(0)
                    .size(sz(30.0))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .rounded(sz(theme::RADIUS_SM))
                    .bg(p.surface)
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .focus_visible(|s| s.border_color(p.fg))
                    .child(icon("x", 14.0, p.muted))
                    .on_click(cx.listener(|view, _, window, cx| view.close(window, cx))),
            );

        div()
            .key_context("Dialog")
            .w(sz(width))
            .h(sz(height))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(sz(theme::RADIUS_XL))
            .bg(p.panel)
            .border_1()
            .border_color(p.border_strong)
            .shadow_lg()
            .capture_action(cx.listener(|view, _: &Escape, window, cx| {
                view.close(window, cx);
                cx.stop_propagation();
            }))
            .on_action(
                cx.listener(|view, _: &crate::ui::actions::Dismiss, window, cx| {
                    view.close(window, cx)
                }),
            )
            .child(header)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(self.sidebar(searching, width < 700.0, cx))
                    .child(
                        div()
                            .id("settings-content")
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .px(sz(20.0))
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .children(content),
                    ),
            )
    }
}
