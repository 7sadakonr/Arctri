//! The row of tabs of one pane: title, what is in it, activity and close.
use super::components::{agent_logo, file_image, icon, icon_button};
use super::theme::{self, palette, sz};
use crate::i18n::t;
use crate::layout::{FileMode, TabRef};
use crate::store::Store;
use arctri_core::types::SessionState;
use gpui::{div, prelude::*, App, Entity, MouseButton, SharedString, Window};
use gpui_component::tooltip::Tooltip;

/// What a tab says about itself beside its title.
#[derive(Clone, Copy, PartialEq)]
enum Activity {
    None,
    Working,
    Attention,
    Failed,
    Done,
    Unsaved,
}

fn activity(agent: Option<&(String, bool)>, unread: bool) -> Activity {
    match agent.map(|(s, u)| (s.as_str(), *u)) {
        Some(("working" | "starting", _)) => Activity::Working,
        Some(("needs-approval" | "needs-input", _)) => Activity::Attention,
        Some(("error" | "failed", true)) => Activity::Failed,
        Some(("finished", true)) => Activity::Done,
        _ if unread => Activity::Done,
        _ => Activity::None,
    }
}

struct Look {
    key: String,
    title: SharedString,
    image: gpui::AnyElement,
    mark: Activity,
    active: bool,
    dimmed: bool,
}

fn look(store: &Store, tab: &TabRef, active: bool, cx: &App) -> Option<Look> {
    let p = palette(cx);
    let tone = if active { p.fg } else { p.muted };
    let (title, image, mark, dimmed) = match tab {
        TabRef::Session { session_id, .. } => {
            let tab = store.tabs.iter().find(|t| t.info.id == *session_id)?;
            let info = &tab.info;
            let image = match info.agent_in_tab() {
                Some(agent) => agent_logo(agent.as_str(), 13.0, cx).into_any_element(),
                None => icon("square-terminal", 13.0, tone).into_any_element(),
            };
            let ended = matches!(info.state, SessionState::Exited | SessionState::Failed);
            let mark = activity(store.agents.get(session_id), tab.unread);
            (info.title.clone(), image, mark, ended)
        }
        TabRef::File(file) => {
            let path = file.file_path();
            let name = path.rsplit(['/', '\\']).next().unwrap_or(path).to_string();
            let image = match file.mode {
                FileMode::Diff => icon("diff", 13.0, tone).into_any_element(),
                FileMode::File => file_image(&name, false, false, 13.0).into_any_element(),
            };
            let dirty = store
                .files
                .get(&file.key)
                .is_some_and(|f| f.read(cx).is_dirty());
            let mark = if dirty {
                Activity::Unsaved
            } else {
                Activity::None
            };
            (name, image, mark, false)
        }
        TabRef::Transcript { title, .. } => (
            title.clone(),
            icon("message-square", 13.0, tone).into_any_element(),
            Activity::None,
            false,
        ),
    };
    Some(Look {
        key: tab.key().to_string(),
        title: title.into(),
        image,
        mark,
        active,
        dimmed,
    })
}

/// The tab strip of a group, with the button that opens a terminal in it.
pub fn strip(store: &Entity<Store>, group: &str, cx: &App) -> gpui::Div {
    let p = palette(cx);
    let state = store.read(cx);
    let tabs: Vec<Look> = state.layout.groups.get(group).map_or(Vec::new(), |g| {
        g.tabs
            .iter()
            .filter_map(|key| {
                let tab = state.layout.tabs.get(key)?;
                look(state, tab, g.active == *key, cx)
            })
            .collect()
    });
    let close_label = t(cx, "tab.close");
    let new_label = t(cx, "tab.new");
    let strip = tabs.into_iter().enumerate().map(|(i, tab)| {
        let Look {
            key,
            title,
            image,
            mark,
            active,
            dimmed,
        } = tab;
        let hover = SharedString::from(format!("tab-{group}-{i}"));
        let dot = |color| {
            div()
                .size(sz(6.0))
                .flex_none()
                .rounded_full()
                .bg(color)
                .into_any_element()
        };
        let mark = match mark {
            Activity::None => None,
            Activity::Working => Some(icon("loader-circle", 12.0, p.warn).into_any_element()),
            Activity::Attention => Some(dot(p.warn)),
            Activity::Failed => Some(dot(p.danger)),
            Activity::Done => Some(dot(p.ok)),
            Activity::Unsaved => Some(dot(p.fg)),
        };
        let close = {
            let (store, key) = (store.clone(), key.clone());
            move |window: &mut Window, cx: &mut App| {
                store.update(cx, |s, cx| s.close_key(&key, window, cx));
            }
        };
        let store = store.clone();
        let label = close_label.clone();
        let full = title.clone();
        div()
            .id((SharedString::from(format!("tab-{group}")), i))
            .group(hover.clone())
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
            .child(image)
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
                            .when(dimmed, |s| s.text_color(p.subtle))
                            .child(title),
                    )
                    .children(mark),
            )
            .child({
                let close = close.clone();
                div()
                    .id((SharedString::from(format!("close-{group}")), i))
                    .size(sz(18.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(sz(theme::RADIUS_XS))
                    .hover(|s| s.bg(p.hover))
                    // shown on the tab in front, and on the one under the pointer
                    .when(!active, |s| {
                        s.invisible().group_hover(hover.clone(), |s| s.visible())
                    })
                    .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
                    .child(icon("x", 12.0, p.muted))
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        close(window, cx);
                    })
            })
            .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
            .on_mouse_down(MouseButton::Middle, move |_, window, cx| close(window, cx))
            .on_click(move |_, window, cx| {
                store.update(cx, |s, cx| s.arrange(|l| l.reveal(&key), window, cx));
            })
    });
    let group = group.to_string();
    div()
        .h(sz(38.0))
        .flex_none()
        .w_full()
        .px(sz(6.0))
        .flex()
        .items_center()
        .gap(sz(4.0))
        .overflow_hidden()
        .children(strip)
        .child(
            icon_button(SharedString::from(format!("new-{group}")), "plus", cx)
                .tooltip(move |window, cx| Tooltip::new(new_label.clone()).build(window, cx))
                .on_click({
                    let store = store.clone();
                    move |_, window, cx| {
                        store.update(cx, |s, cx| {
                            s.layout.focus_group(&group);
                            s.open_terminal(None, window, cx);
                        })
                    }
                }),
        )
}
