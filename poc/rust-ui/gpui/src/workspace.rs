//! Tabs, each a tree of split panes.
use crate::bench::Bench;
use crate::session::{GridSize, Session};
use crate::view::{Metrics, TerminalView};
use gpui::{
    actions, div, point, prelude::*, px, rgb, size, App, Bounds, Context, CursorStyle, Entity,
    EntityId, KeyBinding, KeyDownEvent, MouseButton, MouseMoveEvent, Pixels, Window,
};
use std::time::Duration;

actions!(
    arctri,
    [NewTab, ClosePane, SplitRight, SplitDown, NextTab, PrevTab, Quit]
);

const TAB_BAR: f32 = 32.0;
const BLINK: Duration = Duration::from_millis(600);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-t", NewTab, None),
        KeyBinding::new("cmd-w", ClosePane, None),
        KeyBinding::new("cmd-d", SplitRight, None),
        KeyBinding::new("cmd-shift-d", SplitDown, None),
        KeyBinding::new("ctrl-tab", NextTab, None),
        KeyBinding::new("ctrl-shift-tab", PrevTab, None),
        KeyBinding::new("cmd-q", Quit, None),
    ]);
    cx.on_action(|_: &Quit, cx| cx.quit());
}

enum Node {
    Pane(Entity<TerminalView>),
    Split {
        id: usize,
        side_by_side: bool,
        ratio: f32,
        first: Box<Node>,
        second: Box<Node>,
    },
}

struct Divider {
    id: usize,
    side_by_side: bool,
    line: Bounds<Pixels>,
    area: Bounds<Pixels>,
}

impl Node {
    fn layout(
        &self,
        area: Bounds<Pixels>,
        panes: &mut Vec<(Entity<TerminalView>, Bounds<Pixels>)>,
        dividers: &mut Vec<Divider>,
    ) {
        match self {
            Node::Pane(view) => panes.push((view.clone(), area)),
            Node::Split {
                id,
                side_by_side,
                ratio,
                first,
                second,
            } => {
                let (mut a, mut b, mut line) = (area, area, area);
                if *side_by_side {
                    let w = (area.size.width * *ratio).floor();
                    a.size.width = w;
                    line.origin.x += w;
                    line.size.width = px(1.0);
                    b.origin.x += w + px(1.0);
                    b.size.width = area.size.width - w - px(1.0);
                } else {
                    let h = (area.size.height * *ratio).floor();
                    a.size.height = h;
                    line.origin.y += h;
                    line.size.height = px(1.0);
                    b.origin.y += h + px(1.0);
                    b.size.height = area.size.height - h - px(1.0);
                }
                dividers.push(Divider {
                    id: *id,
                    side_by_side: *side_by_side,
                    line,
                    area,
                });
                first.layout(a, panes, dividers);
                second.layout(b, panes, dividers);
            }
        }
    }

    fn panes(&self, out: &mut Vec<Entity<TerminalView>>) {
        match self {
            Node::Pane(view) => out.push(view.clone()),
            Node::Split { first, second, .. } => {
                first.panes(out);
                second.panes(out);
            }
        }
    }

    /// Replaces the pane `target` with a split holding it and `new`.
    fn split(
        &mut self,
        target: EntityId,
        side_by_side: bool,
        id: usize,
        new: &Entity<TerminalView>,
    ) {
        match self {
            Node::Pane(view) if view.entity_id() == target => {
                *self = Node::Split {
                    id,
                    side_by_side,
                    ratio: 0.5,
                    first: Box::new(Node::Pane(view.clone())),
                    second: Box::new(Node::Pane(new.clone())),
                };
            }
            Node::Pane(_) => {}
            Node::Split { first, second, .. } => {
                first.split(target, side_by_side, id, new);
                second.split(target, side_by_side, id, new);
            }
        }
    }

    /// The tree without the pane `target`; its sibling takes the parent's place.
    fn without(self, target: EntityId) -> Option<Node> {
        match self {
            Node::Pane(view) => (view.entity_id() != target).then_some(Node::Pane(view)),
            Node::Split {
                id,
                side_by_side,
                ratio,
                first,
                second,
            } => match (first.without(target), second.without(target)) {
                (Some(a), Some(b)) => Some(Node::Split {
                    id,
                    side_by_side,
                    ratio,
                    first: Box::new(a),
                    second: Box::new(b),
                }),
                (one, other) => one.or(other),
            },
        }
    }

    fn set_ratio(&mut self, target: usize, value: f32) {
        if let Node::Split {
            id,
            ratio,
            first,
            second,
            ..
        } = self
        {
            if *id == target {
                *ratio = value;
            }
            first.set_ratio(target, value);
            second.set_ratio(target, value);
        }
    }
}

struct Tab {
    root: Node,
    focused: Entity<TerminalView>,
}

pub struct Workspace {
    tabs: Vec<Tab>,
    active: usize,
    metrics: Metrics,
    command: Option<String>,
    next_split: usize,
    dragging: Option<usize>,
    dividers: Vec<Divider>,
}

impl Workspace {
    pub fn new(bench: Bench, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            tabs: Vec::new(),
            active: 0,
            metrics: Metrics::measure(window, cx),
            command: bench.cmd,
            next_split: 0,
            dragging: None,
            dividers: Vec::new(),
        };
        for _ in 0..bench.tabs {
            this.add_tab(window, cx);
        }
        this.select_tab(0, window, cx);
        cx.observe_window_activation(window, |_, _, cx| cx.notify())
            .detach();
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(BLINK).await;
            if this
                .update_in(cx, |this, window, cx| this.blink(window, cx))
                .is_err()
            {
                break;
            }
        })
        .detach();
        if let Some(every) = bench.switch_every {
            cx.spawn_in(window, async move |this, cx| loop {
                cx.background_executor().timer(every).await;
                let switched = this.update_in(cx, |this, window, cx| {
                    this.select_tab((this.active + 1) % this.tabs.len(), window, cx)
                });
                if switched.is_err() {
                    break;
                }
            })
            .detach();
        }
        #[cfg(feature = "screenshot")]
        crate::shot::schedule(window, cx);
        this
    }

    fn area(window: &Window) -> Bounds<Pixels> {
        let view = window.viewport_size();
        Bounds::new(
            point(px(0.0), px(TAB_BAR)),
            size(view.width, view.height - px(TAB_BAR)),
        )
    }

    fn open_pane(&self, grid: GridSize, cx: &mut Context<Self>) -> Entity<TerminalView> {
        let (session, events) = Session::spawn(self.command.as_deref(), grid).unwrap_or_else(|e| {
            eprintln!("could not start a terminal: {e}");
            let (mut session, events) = Session::detached(grid);
            session
                .emulator()
                .feed(format!("could not start: {e}").as_bytes());
            session.has_output = true;
            (session, events)
        });
        let metrics = self.metrics;
        let view = cx.new(|cx| TerminalView::new(session, events, metrics, cx));
        cx.observe(&view, |_, _, cx| cx.notify()).detach();
        view
    }

    fn add_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self.open_pane(self.metrics.grid(Self::area(window).size), cx);
        self.tabs.push(Tab {
            root: Node::Pane(pane.clone()),
            focused: pane,
        });
    }

    fn select_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get(index) {
            self.active = index;
            let focus = tab.focused.read(cx).focus_handle.clone();
            window.focus(&focus, cx);
            cx.notify();
        }
    }

    /// The pane with the keyboard in the active tab.
    fn focused(&mut self, window: &Window, cx: &App) -> Entity<TerminalView> {
        let tab = &mut self.tabs[self.active];
        let mut panes = Vec::new();
        tab.root.panes(&mut panes);
        if let Some(pane) = panes
            .into_iter()
            .find(|p| p.read(cx).focus_handle.is_focused(window))
        {
            tab.focused = pane;
        }
        tab.focused.clone()
    }

    fn blink(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !window.is_window_active() {
            return;
        }
        self.focused(window, cx).update(cx, |view, cx| {
            if view.cursor_blinks() || !view.blink_on {
                view.blink_on = !view.blink_on || !view.cursor_blinks();
                cx.notify();
            }
        });
    }

    fn split(&mut self, side_by_side: bool, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.focused(window, cx);
        let grid = target.read(cx).session.size;
        let pane = self.open_pane(grid, cx);
        self.next_split += 1;
        let tab = &mut self.tabs[self.active];
        tab.root
            .split(target.entity_id(), side_by_side, self.next_split, &pane);
        tab.focused = pane;
        self.select_tab(self.active, window, cx);
    }

    fn close_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.focused(window, cx).entity_id();
        let tab = self.tabs.remove(self.active);
        if let Some(root) = tab.root.without(target) {
            let mut panes = Vec::new();
            root.panes(&mut panes);
            let focused = panes.swap_remove(0);
            self.tabs.insert(self.active, Tab { root, focused });
        }
        if self.tabs.is_empty() {
            cx.quit();
        } else {
            self.select_tab(self.active.min(self.tabs.len() - 1), window, cx);
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        if k.modifiers.platform {
            if let Ok(n @ 1..=9) = k.key.parse::<usize>() {
                self.select_tab(n - 1, window, cx);
            }
        }
    }

    fn on_drag(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.dragging else { return };
        if e.pressed_button != Some(MouseButton::Left) {
            self.dragging = None;
            return;
        }
        if let Some(d) = self.dividers.iter().find(|d| d.id == id) {
            let ratio = if d.side_by_side {
                (e.position.x - d.area.origin.x) / d.area.size.width
            } else {
                (e.position.y - d.area.origin.y) / d.area.size.height
            };
            self.tabs[self.active]
                .root
                .set_ratio(id, ratio.clamp(0.1, 0.9));
            cx.notify();
        }
    }

    fn tab_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs = self.tabs.iter().enumerate().map(|(i, tab)| {
            let title = format!("{}  {}", i + 1, tab.focused.read(cx).title);
            div()
                .id(("tab", i))
                .h_full()
                .w(px(180.0))
                .px_3()
                .flex()
                .items_center()
                .overflow_hidden()
                .whitespace_nowrap()
                .border_r_1()
                .border_color(rgb(0x262626))
                .when(i == self.active, |d| d.bg(rgb(0x0a0a0a)))
                .when(i != self.active, |d| d.text_color(rgb(0x8a8a8a)))
                .on_click(cx.listener(move |this, _, window, cx| this.select_tab(i, window, cx)))
                .child(title)
        });
        div()
            .h(px(TAB_BAR))
            .w_full()
            .flex()
            .bg(rgb(0x171717))
            .text_size(px(12.0))
            .children(tabs)
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let area = Self::area(window);
        self.focused(window, cx);
        // every tab is sized, so hidden ones follow the window too
        let mut visible = Vec::new();
        for (i, tab) in self.tabs.iter().enumerate() {
            let (mut panes, mut dividers) = (Vec::new(), Vec::new());
            tab.root.layout(area, &mut panes, &mut dividers);
            for (pane, bounds) in &panes {
                let grid = self.metrics.grid(bounds.size);
                pane.update(cx, |view, _| {
                    view.visible = i == self.active;
                    view.session.resize(grid);
                });
            }
            if i == self.active {
                visible = panes;
                self.dividers = dividers;
            }
        }
        let place = |b: Bounds<Pixels>| {
            div()
                .absolute()
                .left(b.origin.x)
                .top(b.origin.y)
                .w(b.size.width)
                .h(b.size.height)
        };
        let dividers = self.dividers.iter().map(|d| {
            let (id, side_by_side) = (d.id, d.side_by_side);
            // wider than the 1px line, so it can be grabbed
            let mut grab = d.line;
            if side_by_side {
                grab.origin.x -= px(3.0);
                grab.size.width = px(7.0);
            } else {
                grab.origin.y -= px(3.0);
                grab.size.height = px(7.0);
            }
            place(grab)
                .cursor(if side_by_side {
                    CursorStyle::ResizeLeftRight
                } else {
                    CursorStyle::ResizeUpDown
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        this.dragging = Some(id);
                        cx.stop_propagation();
                    }),
                )
        });
        let lines = self
            .dividers
            .iter()
            .map(|d| place(d.line).bg(rgb(0x333333)));
        let dividers: Vec<_> = dividers.collect();
        div()
            .size_full()
            .relative()
            .bg(rgb(0x0a0a0a))
            .text_color(rgb(0xededed))
            .on_action(cx.listener(|this, _: &NewTab, window, cx| {
                this.add_tab(window, cx);
                this.select_tab(this.tabs.len() - 1, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ClosePane, window, cx| this.close_pane(window, cx)))
            .on_action(cx.listener(|this, _: &SplitRight, window, cx| this.split(true, window, cx)))
            .on_action(cx.listener(|this, _: &SplitDown, window, cx| this.split(false, window, cx)))
            .on_action(cx.listener(|this, _: &NextTab, window, cx| {
                this.select_tab((this.active + 1) % this.tabs.len(), window, cx);
            }))
            .on_action(cx.listener(|this, _: &PrevTab, window, cx| {
                let n = this.tabs.len();
                this.select_tab((this.active + n - 1) % n, window, cx);
            }))
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_move(cx.listener(Self::on_drag))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.dragging = None),
            )
            .child(self.tab_bar(cx))
            .children(visible.into_iter().map(|(pane, b)| place(b).child(pane)))
            .children(lines)
            .children(dividers)
    }
}
