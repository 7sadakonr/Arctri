//! The panes of the window, or the welcome screen when nothing is open. The tab strips of the top panes stand above
//! their frames, in the title bar's row; dividers are dragged, and tabs are dragged between everything.
use super::components::{button, panel, Kind};
use super::drag::{self, probe, Measured, TabDrag};
use super::tabs::{self, Strip};
use super::theme::{self, palette, sz};
use super::titlebar::{self, drag_area};
use super::welcome::Welcome;
use crate::i18n::{t, tf};
use crate::layout::dnd::{drop_target_at, DropTarget};
use crate::layout::{drag_divider, Dir, Node, TabRef};
use crate::store::Store;
use crate::windows;
use arctri_core::types::{IntegrationStatus, Presentation, SessionInfo, SessionKind, SessionState};
use gpui::{
    canvas, div, prelude::*, relative, Context, DispatchPhase, DragMoveEvent, Empty, Entity,
    MouseButton, MouseUpEvent, Pixels, Point, SharedString, Subscription, Window,
};
use gpui_component::input::{InputEvent, InputState, SelectAll};

/// Between two panes (design px).
const GAP: f32 = 8.0;

/// A divider being dragged.
#[derive(Clone)]
struct DividerDrag {
    split: String,
    index: usize,
}

struct Dragging {
    key: String,
    target: Option<DropTarget>,
    /// The pointer, relative to the grid.
    at: (f32, f32),
}

struct Rename {
    id: String,
    input: Entity<InputState>,
    _events: Subscription,
}

/// Which edges of the window a part of the grid touches.
#[derive(Clone, Copy)]
struct Place {
    top: bool,
    left: bool,
    right: bool,
}

pub struct MainArea {
    store: Entity<Store>,
    welcome: Entity<Welcome>,
    measured: Measured,
    dragging: Option<Dragging>,
    rename: Option<Rename>,
    _escape: Subscription,
}

impl MainArea {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe_in(&store, window, |area, _, window, cx| {
            area.apply_look(window, cx);
            area.follow_rename(window, cx);
            cx.notify();
        })
        .detach();
        let welcome = cx.new(|cx| Welcome::new(store.clone(), window, cx));
        // before the key bindings: the editor and the input below have their own use for Escape
        let (area, own) = (cx.weak_entity(), window.window_handle().window_id());
        let escape = cx.intercept_keystrokes(move |event, window, cx| {
            if event.keystroke.key != "escape" || window.window_handle().window_id() != own {
                return;
            }
            let _ = area.update(cx, |area, cx| area.escape(window, cx));
        });
        Self {
            _escape: escape,
            store,
            welcome,
            measured: Measured::default(),
            dragging: None,
            rename: None,
        }
    }

    /// Calls off a drag or a rename.
    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dragging.take().is_some() {
            cx.stop_active_drag(window);
            cx.notify();
        } else if self.rename.is_some() {
            self.end_rename(false, window, cx);
        } else {
            return;
        }
        cx.stop_propagation();
    }

    /// Font size and cursor style of the preferences, in every terminal.
    fn apply_look(&self, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let prefs = &store.prefs;
        let (size, style, scrollback) = (
            prefs.font_size as f32,
            prefs.cursor_style.clone(),
            prefs.scrollback as usize,
        );
        let views: Vec<_> = store.tabs.iter().map(|t| t.view.clone()).collect();
        for view in views {
            view.update(cx, |view, cx| {
                view.set_look(size, &style, scrollback, window, cx)
            });
        }
    }

    /// Makes the input of the tab the store wants renamed.
    fn follow_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let wanted = store.renaming.clone();
        if wanted.as_ref() == self.rename.as_ref().map(|r| &r.id) {
            return;
        }
        let title = wanted.as_ref().and_then(|id| {
            let tab = store.tabs.iter().find(|t| t.info.id == *id)?;
            Some(tab.info.title.clone())
        });
        self.rename = wanted.zip(title).map(|(id, title)| {
            let input = cx.new(|cx| InputState::new(window, cx).default_value(title));
            let events = cx.subscribe_in(&input, window, |area, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    area.end_rename(true, window, cx);
                }
            });
            input.update(cx, |input, cx| input.focus(window, cx));
            // the old title is selected, so typing replaces it; the input takes actions once it has been drawn
            window.on_next_frame(|window, _| {
                window.on_next_frame(|window, cx| window.dispatch_action(Box::new(SelectAll), cx));
            });
            Rename {
                id,
                input,
                _events: events,
            }
        });
    }

    fn end_rename(&mut self, keep: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rename) = self.rename.take() else {
            return;
        };
        let title = rename.input.read(cx).value().trim().to_string();
        self.store.update(cx, |s, cx| {
            s.renaming = None;
            let old = s.tabs.iter().find(|t| t.info.id == rename.id);
            if keep && old.is_some_and(|t| t.info.title != title) {
                s.rename(&rename.id, &title, cx);
            }
            // the keyboard goes back to the tab in front
            s.show(None, window, cx);
        });
    }

    /// The line under a session that ended or that has no command blocks.
    fn footer(&self, info: &SessionInfo, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let p = palette(cx);
        let bar = |text: SharedString, color| {
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(sz(8.0))
                .px(sz(14.0))
                .py(sz(6.0))
                .border_t_1()
                .border_color(p.border)
                .text_size(sz(12.0))
                .text_color(color)
                .child(div().flex_1().child(text))
        };
        if matches!(info.state, SessionState::Exited | SessionState::Failed) {
            let exit = info.exit.as_ref();
            let code = exit.and_then(|e| e.code).unwrap_or(0);
            let failed = info.state == SessionState::Failed;
            let text = if failed {
                let reason = exit.and_then(|e| e.reason.as_deref()).unwrap_or("");
                tf(cx, "session.failed", &[("reason", reason)])
            } else {
                tf(cx, "session.exited", &[("code", &code.to_string())])
            };
            let color = if failed || code != 0 {
                p.danger
            } else {
                p.muted
            };
            let restart = button("restart", t(cx, "session.restart"), Kind::Secondary, cx)
                .on_click({
                    let (store, id) = (self.store.clone(), info.id.clone());
                    move |_, window, cx| store.update(cx, |s, cx| s.restart(&id, window, cx))
                });
            let close = button("close", t(cx, "session.close"), Kind::Ghost, cx).on_click({
                let (store, id) = (self.store.clone(), info.id.clone());
                move |_, window, cx| store.update(cx, |s, cx| s.close_tab(&id, window, cx))
            });
            return Some(bar(text, color).child(restart).child(close));
        }
        if info.kind != SessionKind::Shell {
            return None;
        }
        match info.integration {
            IntegrationStatus::Unavailable if info.presentation == Presentation::Blocks => {
                Some(bar(t(cx, "banner.noIntegration"), p.muted))
            }
            IntegrationStatus::Degraded => Some(bar(t(cx, "banner.degraded"), p.warn)),
            _ => None,
        }
    }

    /// What fills a pane below its tabs.
    fn body(&self, group: &str, cx: &mut Context<Self>) -> gpui::Div {
        let store = self.store.read(cx);
        let front = store
            .layout
            .groups
            .get(group)
            .and_then(|g| store.layout.tabs.get(&g.active));
        let body = div().flex_1().min_h_0().min_w_0().flex().flex_col();
        match front {
            Some(TabRef::Session { session_id, .. }) => {
                let tab = store.tabs.iter().find(|t| t.info.id == *session_id);
                let Some((view, info)) = tab.map(|t| (t.view.clone(), t.info.clone())) else {
                    return body;
                };
                let footer = self.footer(&info, cx);
                body.child(div().flex_1().min_h_0().child(view))
                    .children(footer)
            }
            Some(TabRef::File(file)) => match store.files.get(&file.key) {
                Some(view) => body.child(div().flex_1().min_h_0().child(view.clone())),
                None => body,
            },
            Some(tab @ TabRef::Transcript { .. }) => match store.transcripts.get(tab.key()) {
                Some(view) => body.child(div().flex_1().min_h_0().child(view.clone())),
                None => body,
            },
            None => body,
        }
    }

    /// A workspace whose last tab was closed stays, with a way to open a terminal in it.
    fn empty_workspace(&self, cx: &mut Context<Self>) -> gpui::Div {
        let p = palette(cx);
        let store = self.store.clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(sz(12.0))
            .text_color(p.muted)
            .child(t(cx, "spaces.emptyTitle"))
            .child(
                button(
                    "space-empty-open",
                    t(cx, "spaces.emptyOpen"),
                    Kind::Secondary,
                    cx,
                )
                .on_click(move |_, window, cx| {
                    store.update(cx, |s, cx| s.open_here(None, window, cx))
                }),
            )
    }

    /// The top row above a pane: it moves the window where no tab is, and leaves room for what lies over its ends.
    fn top_row(&self, place: Place, window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        let store = self.store.read(cx);
        let rail = !store.aux && store.prefs.spaces_rail_open;
        let side = store.prefs.sidebar_open;
        let lights = titlebar::left_room(window);
        drag_area(div())
            .h(sz(titlebar::HEIGHT))
            .flex_none()
            .w_full()
            .min_w_0()
            .flex()
            .when(place.left && !rail, |s| {
                s.child(div().flex_none().w(gpui::px(lights))).when(
                    store
                        .active_tab()
                        .is_some_and(|t| t.info.git_branch.is_some()),
                    |s| s.child(div().flex_none().w(sz(titlebar::BRANCH_ROOM))),
                )
            })
            .when(place.right && !side, |s| s.pr(sz(titlebar::RIGHT_ROOM)))
    }

    fn pane(
        &self,
        group: &str,
        place: Place,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let p = palette(cx);
        let layout = &self.store.read(cx).layout;
        let marked = layout.groups.len() > 1 && layout.focused.as_deref() == Some(group);
        let above = place.top && titlebar::merged();
        let strip = tabs::strip(
            Strip {
                store: &self.store,
                group,
                measured: &self.measured,
                view: cx.entity_id(),
                renaming: self.rename.as_ref().map(|r| (r.id.as_str(), &r.input)),
            },
            cx,
        );
        let id = group.to_string();
        let strip = div()
            .relative()
            .h_full()
            .flex_1()
            .min_w_0()
            .child(probe(&self.measured, move |g, bounds| {
                g.strips.insert(id, bounds);
            }))
            .child(strip);
        let id = group.to_string();
        let body = div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(probe(&self.measured, move |g, bounds| {
                g.bodies.insert(id, bounds);
            }))
            .child(self.body(group, cx));
        let frame = panel(cx)
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .when(marked, |s| s.border_color(p.muted));
        let (above_frame, inside) = if above {
            (Some(self.top_row(place, window, cx).child(strip)), None)
        } else {
            (
                None,
                Some(
                    div()
                        .h(sz(38.0))
                        .flex_none()
                        .flex()
                        .px(sz(6.0))
                        .child(strip),
                ),
            )
        };
        let store = self.store.clone();
        let id = group.to_string();
        div()
            .id(SharedString::from(format!("pane-{group}")))
            .size_full()
            .flex()
            .flex_col()
            .capture_any_mouse_down(move |_, window, cx| {
                if store.read(cx).layout.focused.as_deref() != Some(id.as_str()) {
                    store.update(cx, |s, cx| s.arrange(|l| l.focus_group(&id), window, cx));
                }
            })
            .children(above_frame)
            .child(frame.children(inside).child(body))
            .into_any_element()
    }

    fn divider(
        &self,
        split: &str,
        index: usize,
        dir: Dir,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let p = palette(cx);
        let row = dir == Dir::Row;
        let drag = DividerDrag {
            split: split.to_string(),
            index,
        };
        let name = SharedString::from(format!("divider-{split}-{index}"));
        let grip = div().rounded_full().map(|s| {
            if row {
                s.w(sz(3.0)).h(sz(36.0))
            } else {
                s.h(sz(3.0)).w(sz(36.0))
            }
        });
        let measured = split.to_string();
        let split = split.to_string();
        let store = self.store.clone();
        div()
            .id(name.clone())
            .group(name.clone())
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .map(|s| {
                if row {
                    s.w(sz(GAP)).h_full().cursor_col_resize()
                } else {
                    s.h(sz(GAP)).w_full().cursor_row_resize()
                }
            })
            .child(probe(&self.measured, move |g, bounds| {
                g.dividers.push((measured, index, bounds));
            }))
            .child(grip.group_hover(name, |s| s.bg(p.subtle)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_drag(drag, |_, _, _, cx| cx.new(|_| Empty))
            .on_click(move |event, window, cx| {
                // a double click shares the room equally
                if event.click_count() > 1 {
                    store.update(cx, |s, cx| {
                        s.arrange(
                            |l| {
                                if let Some(root) = &mut l.root {
                                    root.set_sizes(&split, &[1.0; 64][..children_of(root, &split)]);
                                }
                            },
                            window,
                            cx,
                        )
                    });
                }
            })
            .into_any_element()
    }

    fn move_divider(
        &mut self,
        split: &str,
        event: &DragMoveEvent<DividerDrag>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = event.drag(cx).index;
        if event.drag(cx).split != split {
            return;
        }
        let gap = f32::from(sz(GAP).to_pixels(window.rem_size()));
        self.store.update(cx, |s, cx| {
            let Some(root) = &mut s.layout.root else {
                return;
            };
            let Some(Node::Split { dir, sizes, .. }) = find(root, split) else {
                return;
            };
            let bounds = event.bounds;
            let (at, length) = match dir {
                Dir::Row => (
                    f32::from(event.event.position.x - bounds.origin.x),
                    f32::from(bounds.size.width),
                ),
                Dir::Col => (
                    f32::from(event.event.position.y - bounds.origin.y),
                    f32::from(bounds.size.height),
                ),
            };
            let room = (length - gap * (sizes.len() - 1) as f32).max(1.0);
            let share = (at - gap * index as f32 - gap / 2.0) / room;
            let now: f32 = sizes.iter().take(index + 1).sum();
            let next = drag_divider(sizes, index, share - now);
            root.set_sizes(split, &next);
            cx.notify();
        });
    }

    fn node(
        &self,
        node: &Node,
        place: Place,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        match node {
            Node::Group { id } => self.pane(id, place, window, cx),
            Node::Split {
                id,
                dir,
                children,
                sizes,
            } => {
                let row = *dir == Dir::Row;
                let mut items = Vec::new();
                for (i, (child, size)) in children.iter().zip(sizes).enumerate() {
                    let first = i == 0;
                    let last = i + 1 == children.len();
                    let here = Place {
                        top: place.top && (row || first),
                        left: place.left && (!row || first),
                        right: place.right && (!row || last),
                    };
                    if !first {
                        items.push(self.divider(id, i - 1, *dir, cx));
                    }
                    let cell = div().min_w_0().min_h_0().flex_shrink(1.0);
                    let cell = if row {
                        cell.h_full().w(relative(*size))
                    } else {
                        cell.w_full().h(relative(*size))
                    };
                    items.push(
                        cell.child(self.node(child, here, window, cx))
                            .into_any_element(),
                    );
                }
                let split = id.clone();
                div()
                    .id(SharedString::from(id.clone()))
                    .size_full()
                    .min_w_0()
                    .min_h_0()
                    .flex()
                    .when(!row, |s| s.flex_col())
                    .on_drag_move(cx.listener(
                        move |area, event: &DragMoveEvent<DividerDrag>, window, cx| {
                            area.move_divider(&split, event, window, cx);
                        },
                    ))
                    .children(items)
                    .into_any_element()
            }
        }
    }

    fn drag_tab(&mut self, event: &DragMoveEvent<TabDrag>, cx: &mut Context<Self>) {
        let key = event.drag(cx).key.clone();
        let layout = &self.store.read(cx).layout;
        let measured = self.measured.borrow();
        let at = (
            f32::from(event.event.position.x - measured.area.origin.x),
            f32::from(event.event.position.y - measured.area.origin.y),
        );
        let geo = drag::geo(&measured, layout);
        let previous = self.dragging.as_ref().and_then(|d| d.target.as_ref());
        let target = drop_target_at(at, &geo, previous, &drag::drag_info(layout, &key));
        drop(measured);
        self.dragging = Some(Dragging { key, target, at });
        cx.notify();
    }

    /// The end of a drag: in this window, over another of the app's, or outside, which makes a new window.
    fn drop_tab(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dragging) = self.dragging.take() else {
            return;
        };
        cx.notify();
        let size = window.viewport_size();
        let outside = position.x < Pixels::ZERO
            || position.y < Pixels::ZERO
            || position.x > size.width
            || position.y > size.height;
        if outside {
            let store = self.store.read(cx);
            let Some(tab) = store.layout.tabs.get(&dragging.key) else {
                return;
            };
            if matches!(tab, TabRef::Transcript { .. }) {
                return;
            }
            let front = matches!(tab, TabRef::File(_)).then(|| dragging.key.clone());
            let (id, alone) = (tab.session_id().to_string(), store.tabs.len() == 1);
            let aux = store.aux;
            let place = window.bounds().origin + position;
            let from = self.store.clone();
            let this = window.window_handle().window_id();
            cx.defer(move |cx| {
                let to = match windows::window_at(place, this, cx) {
                    Some(other) => windows::To::Window(other),
                    // the only tab of a window of its own is already a window of its own
                    None if aux && alone => return,
                    None => {
                        windows::To::New(Some(place - gpui::point(gpui::px(80.0), gpui::px(16.0))))
                    }
                };
                windows::move_session(from, id, front, to, cx);
            });
            return;
        }
        if let Some(target) = dragging.target {
            self.store.update(cx, |s, cx| {
                s.arrange(|l| l.apply_drop(&dragging.key, &target), window, cx)
            });
        }
    }

    /// Watches the end of a drag wherever the pointer is.
    fn drag_listeners(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let area = cx.entity();
        canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                window.on_mouse_event(move |e: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        area.update(cx, |a, cx| a.drop_tab(e.position, window, cx));
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }
}

fn find<'a>(node: &'a Node, split: &str) -> Option<&'a Node> {
    match node {
        Node::Group { .. } => None,
        Node::Split { id, children, .. } => {
            if id == split {
                Some(node)
            } else {
                children.iter().find_map(|c| find(c, split))
            }
        }
    }
}

fn children_of(node: &Node, split: &str) -> usize {
    match find(node, split) {
        Some(Node::Split { children, .. }) => children.len().min(64),
        _ => 0,
    }
}

impl Render for MainArea {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        // a drag that ended elsewhere leaves nothing behind
        if !cx.has_active_drag() {
            self.dragging = None;
        }
        if self
            .rename
            .as_ref()
            .is_some_and(|r| !self.store.read(cx).tabs.iter().any(|t| t.info.id == r.id))
        {
            self.rename = None;
        }
        let store = self.store.read(cx);
        let error = store.error.clone();
        let root = store.layout.root.clone();
        let zoomed = store.layout.zoomed.clone();
        let place = Place {
            top: true,
            left: true,
            right: true,
        };
        let content = match (zoomed, root) {
            (Some(group), _) => self.pane(&group, place, window, cx),
            (None, Some(root)) => self.node(&root, place, window, cx),
            (None, None) => {
                let new = super::components::icon_button("new-first", "plus", cx)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click({
                        let store = self.store.clone();
                        move |_, window, cx| {
                            store.update(cx, |s, cx| s.open_terminal(None, window, cx))
                        }
                    });
                let row = titlebar::merged()
                    .then(|| self.top_row(place, window, cx).items_center().child(new));
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .children(row)
                    .child(panel(cx).flex_1().min_h_0().overflow_hidden().map(|body| {
                        match self.store.read(cx).here {
                            Some(_) => body.child(self.empty_workspace(cx)),
                            None => body.child(self.welcome.clone()),
                        }
                    }))
                    .into_any_element()
            }
        };
        let overlay = self.dragging.as_ref().map(|d| {
            let layout = &self.store.read(cx).layout;
            let geo = drag::geo(&self.measured.borrow(), layout);
            drag::overlay(&geo, layout, &d.key, d.target.as_ref(), d.at, cx)
        });
        let measured = &self.measured;
        let clear = probe(measured, |g, bounds| {
            g.area = bounds;
            g.strips.clear();
            g.bodies.clear();
            g.tabs.clear();
            g.dividers.clear();
        });
        div()
            .relative()
            .size_full()
            .rounded(sz(theme::RADIUS_LG))
            .on_drag_move(cx.listener(|area, event: &DragMoveEvent<TabDrag>, _, cx| {
                area.drag_tab(event, cx);
            }))
            .child(clear)
            .child(content)
            .children(overlay)
            .child(self.drag_listeners(cx))
            .children(error.map(|e| {
                div()
                    .absolute()
                    .bottom(sz(8.0))
                    .left(sz(8.0))
                    .right(sz(8.0))
                    .p(sz(8.0))
                    .rounded(sz(theme::RADIUS_SM))
                    .bg(p.panel)
                    .border_1()
                    .border_color(p.danger)
                    .text_color(p.danger)
                    .child(e)
            }))
    }
}
