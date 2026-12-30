//! The row of tabs above the main pane: title, what runs there, activity and close.
use super::actions::ToggleSidePanel;
use super::components::{icon, icon_button};
use super::theme::{self, palette, sz};
use crate::i18n::t;
use crate::store::{CoreEvent, Store};
use arctri_core::types::SessionState;
use gpui::{div, prelude::*, Context, Entity, MouseButton, SharedString, Window};
use gpui_component::tooltip::Tooltip;
use serde_json::Value;
use std::collections::HashMap;

pub struct Tabs {
    store: Entity<Store>,
    /// State of the agent in each tab, as the core last said.
    agents: HashMap<String, (String, bool)>,
}

/// What a tab says about itself beside its title.
#[derive(Clone, Copy, PartialEq)]
enum Activity {
    None,
    Working,
    Attention,
    Failed,
    Done,
}

impl Tabs {
    pub fn new(store: Entity<Store>, _: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&store, |tabs, _, event: &CoreEvent, cx| {
            if event.channel == "agentStatus:changed" {
                tabs.status(&event.payload);
                cx.notify();
            }
        })
        .detach();
        Self {
            store,
            agents: HashMap::new(),
        }
    }

    fn status(&mut self, payload: &Value) {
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
    }

    fn activity(&self, id: &str, unread: bool) -> Activity {
        match self.agents.get(id).map(|(s, u)| (s.as_str(), *u)) {
            Some(("working" | "starting", _)) => Activity::Working,
            Some(("needs-approval" | "needs-input", _)) => Activity::Attention,
            Some(("error" | "failed", true)) => Activity::Failed,
            Some(("finished", true)) => Activity::Done,
            _ if unread => Activity::Done,
            _ => Activity::None,
        }
    }
}

impl Render for Tabs {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let store = self.store.read(cx);
        let tabs: Vec<_> = store
            .tabs
            .iter()
            .map(|tab| {
                let info = &tab.info;
                (
                    info.id.clone(),
                    SharedString::from(info.title.clone()),
                    store.active.as_deref() == Some(info.id.as_str()),
                    info.agent_in_tab().is_some(),
                    matches!(info.state, SessionState::Exited | SessionState::Failed),
                    self.activity(&info.id, tab.unread),
                )
            })
            .collect();
        let close_label = t(cx, "tab.close");
        let new_label = t(cx, "tab.new");
        let strip =
            tabs.into_iter()
                .enumerate()
                .map(|(i, (id, title, active, agent, ended, activity))| {
                    let group = SharedString::from(format!("tab-{i}"));
                    let dot = |color| {
                        div()
                            .size(sz(6.0))
                            .flex_none()
                            .rounded_full()
                            .bg(color)
                            .into_any_element()
                    };
                    let mark = match activity {
                        Activity::None => None,
                        Activity::Working => {
                            Some(icon("loader-circle", 12.0, p.warn).into_any_element())
                        }
                        Activity::Attention => Some(dot(p.warn)),
                        Activity::Failed => Some(dot(p.danger)),
                        Activity::Done => Some(dot(p.ok)),
                    };
                    let close = {
                        let (store, id) = (self.store.clone(), id.clone());
                        move |window: &mut Window, cx: &mut gpui::App| {
                            store.update(cx, |s, cx| s.close_tab(&id, window, cx));
                        }
                    };
                    let store = self.store.clone();
                    let label = close_label.clone();
                    let full = title.clone();
                    div()
                        .id(("tab", i))
                        .group(group.clone())
                        .h(sz(30.0))
                        .w(sz(176.0))
                        .min_w(sz(72.0))
                        .flex_shrink(1.0)
                        .pl(sz(12.0))
                        .pr(sz(6.0))
                        .flex()
                        .items_center()
                        .gap(sz(8.0))
                        .rounded(sz(theme::RADIUS_SM))
                        .border_1()
                        .border_color(gpui::transparent_black())
                        .cursor_pointer()
                        .text_size(sz(12.0))
                        .text_color(if active { p.fg } else { p.muted })
                        .when(active, |s| {
                            s.bg(p.surface)
                                .border_color(p.border)
                                .font_family(theme::FONT_MEDIUM)
                        })
                        .when(!active, |s| s.hover(|s| s.bg(p.hover)))
                        .child(icon(
                            if agent { "sparkles" } else { "square-terminal" },
                            13.0,
                            if active { p.fg } else { p.muted },
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(sz(6.0))
                                .child(
                                    div()
                                        .truncate()
                                        .when(ended, |s| s.text_color(p.subtle))
                                        .child(title),
                                )
                                .children(mark),
                        )
                        .child({
                            let close = close.clone();
                            div()
                                .id(("close-tab", i))
                                .size(sz(18.0))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(sz(theme::RADIUS_XS))
                                .hover(|s| s.bg(p.hover))
                                // shown on the tab in front, and on the one under the pointer
                                .when(!active, |s| {
                                    s.invisible().group_hover(group.clone(), |s| s.visible())
                                })
                                .tooltip(move |window, cx| {
                                    Tooltip::new(label.clone()).build(window, cx)
                                })
                                .child(icon("x", 12.0, p.muted))
                                .on_click(move |_, window, cx| {
                                    cx.stop_propagation();
                                    close(window, cx);
                                })
                        })
                        .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
                        .on_mouse_down(MouseButton::Middle, move |_, window, cx| close(window, cx))
                        .on_click(move |_, window, cx| {
                            store.update(cx, |s, cx| s.activate(&id, window, cx));
                        })
                });
        div()
            .h(sz(38.0))
            .w_full()
            .px(sz(10.0))
            .flex()
            .items_center()
            .gap(sz(6.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(sz(4.0))
                    .overflow_hidden()
                    .children(strip)
                    .child(
                        icon_button("new-tab", "plus", cx)
                            .tooltip(move |window, cx| {
                                Tooltip::new(new_label.clone()).build(window, cx)
                            })
                            .on_click({
                                let store = self.store.clone();
                                move |_, window, cx| {
                                    store.update(cx, |s, cx| s.open_terminal(None, window, cx))
                                }
                            }),
                    ),
            )
            .child(
                icon_button("toggle-side-panel", "panel-right", cx).on_click(|_, window, cx| {
                    window.dispatch_action(Box::new(ToggleSidePanel), cx);
                }),
            )
    }
}
