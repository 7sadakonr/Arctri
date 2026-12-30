//! The row of tabs of one pane (`GroupTabBar.tsx`): title, what is in it, activity, pin and close; the tab's menu,
//! the tabs that do not fit, a new tab and the zoom of the pane.
use super::components::{agent_logo, file_image, icon, icon_button};
use super::drag::{probe, width_probe, Measured, TabDrag};
use super::theme::{self, palette, sz};
use crate::i18n::{t, tf};
use crate::layout::{split_tabs, Edge, FileMode, Siblings, TabRef};
use crate::store::Store;
use crate::windows;
use arctri_core::types::SessionState;
use gpui::{
    div, prelude::*, App, ClipboardItem, Entity, EntityId, MouseButton, SharedString, Window,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::{Input, InputState};
use gpui_component::menu::{ContextMenuExt, DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_component::tooltip::Tooltip;
use gpui_component::Sizable as _;

/// The narrowest a tab gets before the rest move to the overflow menu (design px).
const TAB_MIN: f32 = 96.0;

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
    title: SharedString,
    image: gpui::AnyElement,
    mark: Activity,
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
            let mut name = path.rsplit(['/', '\\']).next().unwrap_or(path).to_string();
            if let Some(rev) = &file.rev {
                name = format!("{name} @{}", rev.get(..7).unwrap_or(rev));
            }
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
        title: title.into(),
        image,
        mark,
        dimmed,
    })
}

/// The lines of a terminal tab's tooltip: its title, what its agent is doing and the folder it is in.
fn details(store: &Store, session: Option<&str>, title: &str, cx: &App) -> Option<SharedString> {
    let id = session?;
    let info = &store.tabs.iter().find(|t| t.info.id == id)?.info;
    let mut lines = vec![title.to_string()];
    let state = store.agents.get(id).map(|(s, _)| s.as_str());
    if let Some(state) = state.filter(|s| *s != "unknown") {
        let name = t(cx, &format!("agent.state.{state}"));
        lines.push(tf(cx, "tooltip.status", &[("state", &name)]).to_string());
        if state == "needs-approval" {
            lines.push(t(cx, "tooltip.actionInTerminal").to_string());
        }
    }
    if let Some(cwd) = &info.cwd {
        lines.push(cwd.path().to_string());
    }
    Some(lines.join("\n").into())
}

/// What a strip needs from the view that draws it.
pub struct Strip<'a> {
    pub store: &'a Entity<Store>,
    pub group: &'a str,
    pub measured: &'a Measured,
    pub view: EntityId,
    /// The tab whose title is being typed, and its input.
    pub renaming: Option<(&'a str, &'a Entity<InputState>)>,
}

fn item(
    label: SharedString,
    store: &Entity<Store>,
    run: impl Fn(&mut Store, &mut Window, &mut gpui::Context<Store>) + 'static,
) -> PopupMenuItem {
    let store = store.clone();
    PopupMenuItem::new(label).on_click(move |_, window, cx| {
        store.update(cx, |s, cx| run(s, window, cx));
    })
}

/// The menu of a tab.
fn tab_menu(mut menu: PopupMenu, store: &Entity<Store>, key: &str, cx: &App) -> PopupMenu {
    let state = store.read(cx);
    let Some(tab) = state.layout.tabs.get(key) else {
        return menu;
    };
    let Some(group) = state.layout.group_of(key) else {
        return menu;
    };
    let (group, alone) = (group.id.clone(), group.tabs.len() < 2);
    let k = key.to_string();
    if let TabRef::Session { session_id, .. } = tab {
        let id = session_id.clone();
        let cwd = state
            .tabs
            .iter()
            .find(|t| t.info.id == id)
            .and_then(|t| t.info.cwd.as_ref())
            .map(|c| c.path().to_string());
        let pinned = state.pinned.contains(&id);
        let with =
            |label: &str, run: fn(&mut Store, &str, &mut Window, &mut gpui::Context<Store>)| {
                let id = id.clone();
                item(t(cx, label), store, move |s, window, cx| {
                    run(s, &id, window, cx)
                })
            };
        menu = menu
            .item(with("tab.duplicate", |s, id, w, cx| s.duplicate(id, w, cx)))
            .separator()
            .item(with(
                if pinned { "tab.unpin" } else { "tab.pin" },
                |s, id, w, cx| s.toggle_pin(id, w, cx),
            ))
            .item(with("menu.renameTab", |s, id, _, cx| {
                s.renaming = Some(id.to_string());
                cx.notify();
            }))
            .item(with("menu.restart", |s, id, w, cx| s.restart(id, w, cx)));
        if let Some(path) = cwd {
            let copy = path.clone();
            let show = if cfg!(target_os = "macos") {
                "menu.showFolderMac"
            } else {
                "menu.showFolder"
            };
            menu = menu
                .separator()
                .item(
                    PopupMenuItem::new(t(cx, "tab.copyPath")).on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                    }),
                )
                .item(PopupMenuItem::new(t(cx, show)).on_click(move |_, _, cx| {
                    cx.reveal_path(std::path::Path::new(&path));
                }));
        }
        menu = menu.separator();
    }
    let split = |label: &str, edge: Edge| {
        let (k, group) = (k.clone(), group.clone());
        item(t(cx, label), store, move |s, window, cx| {
            s.arrange(|l| l.drop_on_edge(&k, &group, edge, 0.5), window, cx);
        })
        .disabled(alone)
    };
    menu = menu
        .item(split("pane.splitRight", Edge::Right))
        .item(split("pane.splitDown", Edge::Bottom));
    if !matches!(tab, TabRef::Transcript { .. }) {
        let (id, from, aux) = (tab.session_id().to_string(), store.clone(), state.aux);
        let front = matches!(tab, TabRef::File(_)).then(|| k.clone());
        let label = if aux {
            "tab.moveToMain"
        } else {
            "tab.moveToNewWindow"
        };
        menu = menu.item(PopupMenuItem::new(t(cx, label)).on_click(move |_, _, cx| {
            let to = if aux {
                windows::To::Main
            } else {
                windows::To::New(None)
            };
            windows::move_session(from.clone(), id.clone(), front.clone(), to, cx);
        }));
    }
    let close = k.clone();
    let siblings = |label: &str, which: Siblings| {
        let k = k.clone();
        item(t(cx, label), store, move |s, window, cx| {
            s.close_siblings(&k, which, window, cx);
        })
    };
    menu.separator()
        .item(item(t(cx, "tab.close"), store, move |s, window, cx| {
            s.close_key(&close, window, cx);
        }))
        .item(siblings("tab.closeOthers", Siblings::Others))
        .item(siblings("tab.closeRight", Siblings::Right))
}

/// Stops the press from reaching the title bar, which would move the window.
fn keep_press<E: InteractiveElement>(el: E) -> E {
    el.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

fn tab(strip: &Strip, key: &str, index: usize, active: bool, cx: &App) -> Option<gpui::AnyElement> {
    let p = palette(cx);
    let store = strip.store;
    let state = store.read(cx);
    let tab = state.layout.tabs.get(key)?;
    let Look {
        title,
        image,
        mark,
        dimmed,
    } = look(state, tab, active, cx)?;
    let session = match tab {
        TabRef::Session { session_id, .. } => Some(session_id.clone()),
        _ => None,
    };
    let pinned = session.as_ref().is_some_and(|id| state.pinned.contains(id));
    let preview = matches!(tab, TabRef::File(f) if f.preview);
    let group = strip.group;
    let hover = SharedString::from(format!("tab-{group}-{key}"));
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
    let renaming = strip
        .renaming
        .filter(|(id, _)| session.as_deref() == Some(*id))
        .map(|(_, input)| input.clone());
    let close = {
        let (store, key) = (store.clone(), key.to_string());
        move |window: &mut Window, cx: &mut App| {
            store.update(cx, |s, cx| s.close_key(&key, window, cx));
        }
    };
    let label = t(cx, if pinned { "tab.unpin" } else { "tab.close" });
    let full = title.clone();
    let button = {
        let (close, store, session) = (close.clone(), store.clone(), session.clone());
        keep_press(div().id((SharedString::from(format!("close-{group}")), index)))
            .size(sz(18.0))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(sz(theme::RADIUS_XS))
            .hover(|s| s.bg(p.hover))
            // shown on the tab in front, and on the one under the pointer
            .when(!active && !pinned, |s| {
                s.invisible().group_hover(hover.clone(), |s| s.visible())
            })
            .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
            .child(icon(if pinned { "pin" } else { "x" }, 12.0, p.muted))
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                match session.as_ref().filter(|_| pinned) {
                    Some(id) => store.update(cx, |s, cx| s.toggle_pin(id, window, cx)),
                    None => close(window, cx),
                }
            })
    };
    let drag = TabDrag {
        key: key.to_string(),
        title: title.clone(),
    };
    let (group_name, measured_group) = (group.to_string(), group.to_string());
    let menu_store = store.clone();
    let menu_key = key.to_string();
    let click_store = store.clone();
    let click_key = key.to_string();
    Some(
        keep_press(div().id((SharedString::from(format!("tab-{group_name}")), index)))
            .group(hover)
            .relative()
            .h(sz(30.0))
            .w(sz(176.0))
            .min_w(sz(56.0))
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
            .when(active, |s| s.bg(p.surface).border_color(p.border))
            .when(!active, |s| s.hover(|s| s.bg(p.hover)))
            .child(probe(strip.measured, move |g, bounds| {
                g.tabs.push((measured_group, index, bounds));
            }))
            .child(image)
            .child(match renaming {
                Some(input) => div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&input).appearance(false).xsmall())
                    .into_any_element(),
                None => div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(sz(6.0))
                    .text_color(if active { p.fg } else { p.muted })
                    .when(active, |s| s.font_family(theme::FONT_MEDIUM))
                    .child(
                        div()
                            .truncate()
                            .when(dimmed, |s| s.text_color(p.subtle))
                            .when(preview, |s| s.italic())
                            .child(title),
                    )
                    .children(mark)
                    .into_any_element(),
            })
            .child(button)
            // a terminal says its state and folder; another tab only a title that may be cut off
            .when_some(
                details(state, session.as_deref(), &full, cx)
                    .or_else(|| (full.chars().count() > 14).then(|| full.clone())),
                |s, text| s.tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx)),
            )
            .on_mouse_down(MouseButton::Middle, move |_, window, cx| {
                if !pinned {
                    close(window, cx);
                }
            })
            .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
            .on_click(move |event, window, cx| {
                click_store.update(cx, |s, cx| {
                    s.arrange(|l| l.reveal(&click_key), window, cx);
                    // a double click renames a terminal and keeps a previewed file
                    if event.click_count() > 1 {
                        match s.layout.tabs.get(&click_key) {
                            Some(TabRef::Session { session_id, .. }) => {
                                s.renaming = Some(session_id.clone());
                            }
                            _ => s.layout.keep(&click_key),
                        }
                        cx.notify();
                    }
                });
            })
            .context_menu(move |menu, _, cx| tab_menu(menu, &menu_store, &menu_key, cx))
            .into_any_element(),
    )
}

/// The tab strip of a group: what fits, the menu of the rest, a new tab and the zoom.
pub fn strip(strip: Strip, cx: &App) -> gpui::Div {
    let p = palette(cx);
    let store = strip.store;
    let state = store.read(cx);
    let group = strip.group.to_string();
    let found = state.layout.groups.get(&group);
    let order = found.map(|g| g.tabs.clone()).unwrap_or_default();
    let active = found.map(|g| g.active.clone()).unwrap_or_default();
    let scale = state.prefs.ui_scale;
    let width = strip
        .measured
        .borrow()
        .widths
        .get(&group)
        .copied()
        .unwrap_or(0.0);
    let pinned = |key: &str| matches!(state.layout.tabs.get(key), Some(TabRef::Session { session_id, .. }) if state.pinned.contains(session_id));
    let (shown, hidden) = split_tabs(
        &order,
        pinned,
        &active,
        width,
        TAB_MIN * scale,
        56.0 * scale,
    );
    let many = state.layout.groups.len() > 1;
    let zoomed = state.layout.zoomed.as_deref() == Some(group.as_str());
    let tabs: Vec<gpui::AnyElement> = shown
        .iter()
        .filter_map(|key| {
            let index = order.iter().position(|k| k == key)?;
            tab(&strip, key, index, *key == active, cx)
        })
        .collect();
    let hidden: Vec<(String, SharedString)> = hidden
        .into_iter()
        .filter_map(|key| {
            let title = look(state, state.layout.tabs.get(&key)?, false, cx)?.title;
            Some((key, title))
        })
        .collect();
    let overflow = (!hidden.is_empty()).then(|| {
        let store = store.clone();
        let count = hidden.len().to_string();
        keep_press(div().flex_none()).child(
            Button::new(SharedString::from(format!("overflow-{group}")))
                .ghost()
                .small()
                .label(format!("» {count}"))
                .tooltip(t(cx, "tab.overflow"))
                .dropdown_menu(move |mut menu, _, _| {
                    for (key, title) in &hidden {
                        let key = key.clone();
                        menu = menu.item(item(title.clone(), &store, move |s, window, cx| {
                            s.arrange(|l| l.reveal(&key), window, cx);
                        }));
                    }
                    menu
                }),
        )
    });
    // a press on it opens its menu and does not drag the window
    let plus = div()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(super::agent_menu::new_tab_button(store, &group, cx));
    let zoom = (many || zoomed).then(|| {
        let label = t(cx, if zoomed { "pane.restore" } else { "pane.zoom" });
        let (store, group) = (store.clone(), group.clone());
        keep_press(icon_button(
            SharedString::from(format!("zoom-{group}")),
            if zoomed { "minimize-2" } else { "maximize-2" },
            cx,
        ))
        .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
        .on_click(move |_, window, cx| {
            store.update(cx, |s, cx| {
                s.arrange(|l| l.toggle_zoom(Some(&group)), window, cx)
            })
        })
    });
    div()
        .h_full()
        .w_full()
        .min_w_0()
        .flex()
        .items_center()
        .gap(sz(4.0))
        .text_color(p.muted)
        .child(
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .gap(sz(4.0))
                .overflow_hidden()
                .child(width_probe(strip.measured, &group, strip.view))
                .children(tabs)
                .children(overflow)
                .child(plus),
        )
        .children(zoom)
}
