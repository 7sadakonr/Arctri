//! Dragging tabs: what is measured of the grid, where the tab would land (`layout::dnd`), and what shows it
//! (`DropHighlight.tsx`, `DropCompass.tsx`).
use super::components::icon;
use super::theme::{self, palette, sz};
use crate::i18n::t;
use crate::layout::dnd::{
    compass_rect, root_button_rect, slot_rect, DividerGeo, DragInfo, DropTarget, Geo, GroupGeo,
    RootInfo, Zone,
};
use crate::layout::{Edge, Layout, Node, Rect};
use gpui::{
    canvas, div, prelude::*, px, AnyElement, App, Bounds, Context, Pixels, Point, SharedString,
    Window,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// A tab being dragged, and the chip that follows the pointer.
#[derive(Clone)]
pub struct TabDrag {
    pub key: String,
    pub title: SharedString,
}

impl Render for TabDrag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        div()
            .max_w(sz(240.0))
            .px(sz(12.0))
            .py(sz(6.0))
            .rounded(sz(theme::RADIUS_MD))
            .bg(p.surface)
            .border_1()
            .border_color(p.border_strong)
            .shadow_lg()
            .font_family(theme::FONT)
            .text_size(sz(12.0))
            .text_color(p.fg)
            .truncate()
            .child(self.title.clone())
    }
}

/// Where things were drawn last, in window coordinates.
#[derive(Default)]
pub struct Geometry {
    pub area: Bounds<Pixels>,
    pub strips: HashMap<String, Bounds<Pixels>>,
    pub bodies: HashMap<String, Bounds<Pixels>>,
    /// (group, index of the tab in it, bounds)
    pub tabs: Vec<(String, usize, Bounds<Pixels>)>,
    /// (split, index of the child before it, bounds)
    pub dividers: Vec<(String, usize, Bounds<Pixels>)>,
    /// The room each strip has for its tabs, which decides how many are shown.
    pub widths: HashMap<String, f32>,
}

pub type Measured = Rc<RefCell<Geometry>>;

/// An invisible child that writes down the bounds of its parent.
pub fn probe(
    measured: &Measured,
    record: impl FnOnce(&mut Geometry, Bounds<Pixels>) + 'static,
) -> impl IntoElement {
    let measured = measured.clone();
    canvas(
        move |bounds, _, _| record(&mut measured.borrow_mut(), bounds),
        |_, _, _, _| (),
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// Like [`probe`], for the room a strip has for tabs: a change draws `view` again.
pub fn width_probe(measured: &Measured, group: &str, view: gpui::EntityId) -> impl IntoElement {
    let measured = measured.clone();
    let group = group.to_string();
    canvas(
        move |bounds, window, _| {
            let width = f32::from(bounds.size.width);
            let old = measured.borrow_mut().widths.insert(group, width);
            if old.is_none_or(|old| (old - width).abs() > 0.5) {
                window.on_next_frame(move |_, cx| cx.notify(view));
            }
        },
        |_, _, _, _| (),
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

fn local(bounds: Bounds<Pixels>, origin: Point<Pixels>) -> Rect {
    Rect {
        x: f32::from(bounds.origin.x - origin.x),
        y: f32::from(bounds.origin.y - origin.y),
        w: f32::from(bounds.size.width),
        h: f32::from(bounds.size.height),
    }
}

fn union(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    Rect {
        x,
        y,
        w: (a.x + a.w).max(b.x + b.w) - x,
        h: (a.y + a.h).max(b.y + b.h) - y,
    }
}

fn split_of<'a>(node: &'a Node, id: &str) -> Option<&'a Node> {
    match node {
        Node::Group { .. } => None,
        Node::Split {
            id: own, children, ..
        } => {
            if own == id {
                Some(node)
            } else {
                children.iter().find_map(|c| split_of(c, id))
            }
        }
    }
}

/// The measured grid in the form the drop rules take.
pub fn geo(measured: &Geometry, layout: &Layout) -> Geo {
    let origin = measured.area.origin;
    let groups = measured
        .bodies
        .iter()
        .filter_map(|(id, body)| {
            let body = local(*body, origin);
            let strip = local(*measured.strips.get(id)?, origin);
            let mut tabs: Vec<(usize, f32, f32)> = measured
                .tabs
                .iter()
                .filter(|(g, _, _)| g == id)
                .map(|(_, i, b)| {
                    let r = local(*b, origin);
                    (*i, r.x, r.w)
                })
                .collect();
            tabs.sort_by(|a, b| a.1.total_cmp(&b.1));
            Some(GroupGeo {
                id: id.clone(),
                rect: union(strip, body),
                strip,
                body,
                tabs,
            })
        })
        .collect();
    let dividers = measured
        .dividers
        .iter()
        .filter_map(|(split, index, bounds)| {
            let Node::Split { dir, children, .. } = split_of(layout.root.as_ref()?, split)? else {
                return None;
            };
            let (before, after) = (children.get(*index)?, children.get(index + 1)?);
            let leaf = |n: &Node| match n {
                Node::Group { id } => id.clone(),
                Node::Split { .. } => String::new(),
            };
            let mut adjacent = before.group_ids();
            adjacent.extend(after.group_ids());
            Some(DividerGeo {
                split: split.clone(),
                index: *index,
                dir: *dir,
                rect: local(*bounds, origin),
                adjacent,
                before: leaf(before),
                after: leaf(after),
            })
        })
        .collect();
    let leaf = |n: Option<&Node>| match n {
        Some(Node::Group { id }) => id.clone(),
        _ => String::new(),
    };
    let root = match &layout.root {
        Some(Node::Split { dir, children, .. }) if layout.zoomed.is_none() => RootInfo {
            single: false,
            dir: Some(*dir),
            first: leaf(children.first()),
            last: leaf(children.last()),
        },
        _ => RootInfo {
            single: true,
            ..RootInfo::default()
        },
    };
    Geo {
        w: f32::from(measured.area.size.width),
        h: f32::from(measured.area.size.height),
        groups,
        dividers,
        root: Some(root),
    }
}

pub fn drag_info(layout: &Layout, key: &str) -> DragInfo {
    let group = layout.group_of(key);
    DragInfo {
        source_group: group.map(|g| g.id.clone()),
        source_alone: group.is_some_and(|g| g.tabs.len() == 1),
        group_count: layout.groups.len(),
    }
}

fn zone_icon(zone: Zone) -> &'static str {
    match zone {
        Zone::Center => "layers",
        Zone::Side(Edge::Left) => "panel-left",
        Zone::Side(Edge::Right) => "panel-right",
        Zone::Side(Edge::Top) => "panel-top",
        Zone::Side(Edge::Bottom) => "panel-bottom",
    }
}

fn zone_label(zone: Zone) -> &'static str {
    match zone {
        Zone::Center => "drop.into",
        Zone::Side(Edge::Left) => "drop.left",
        Zone::Side(Edge::Right) => "drop.right",
        Zone::Side(Edge::Top) => "drop.top",
        Zone::Side(Edge::Bottom) => "drop.bottom",
    }
}

fn place(rect: Rect) -> gpui::Div {
    div()
        .absolute()
        .left(px(rect.x))
        .top(px(rect.y))
        .w(px(rect.w.max(0.0)))
        .h(px(rect.h.max(0.0)))
}

/// The area the tab would get: the pane a split would make, or the pane it would join.
fn footprint(target: &DropTarget, key: &str, geo: &Geo, layout: &Layout) -> Option<Rect> {
    let group_rect = |id: &str| geo.groups.iter().find(|g| g.id == id).map(|g| g.rect);
    match target {
        DropTarget::Strip { group, .. }
        | DropTarget::Pane {
            group,
            zone: Zone::Center,
            ..
        } => group_rect(group),
        _ => {
            // worked out by doing the drop on a copy
            let mut next = layout.clone();
            next.zoomed = None;
            next.apply_drop(key, target);
            let dest = next.group_of(key)?.id.clone();
            let all = Rect {
                x: 0.0,
                y: 0.0,
                w: geo.w,
                h: geo.h,
            };
            let rects = next.root.as_ref()?.rects(all);
            rects.into_iter().find(|(id, _)| *id == dest).map(|r| r.1)
        }
    }
}

/// What is drawn over the grid while a tab is dragged, in the grid's coordinates.
pub fn overlay(
    geo: &Geo,
    layout: &Layout,
    key: &str,
    target: Option<&DropTarget>,
    pointer: (f32, f32),
    cx: &App,
) -> AnyElement {
    let p = palette(cx);
    let info = drag_info(layout, key);
    let mut layer = div().absolute().top_0().left_0().size_full();
    if let Some((target, frame)) = target.and_then(|t| Some((t, footprint(t, key, geo, layout)?))) {
        let outline_only = matches!(target, DropTarget::Strip { .. });
        let (glyph, label, whole) = match target {
            DropTarget::Root { edge } => (
                zone_icon(Zone::Side(*edge)),
                zone_label(Zone::Side(*edge)),
                true,
            ),
            DropTarget::Pane { zone, small, .. } => {
                let label = if *small {
                    "drop.tooSmall"
                } else {
                    zone_label(*zone)
                };
                (zone_icon(*zone), label, false)
            }
            DropTarget::Strip { .. } => ("layers", "drop.into", false),
            DropTarget::Divider { .. } => ("rows-2", "drop.between", false),
        };
        let mut text = t(cx, label).to_string();
        if whole {
            text = format!("{text} · {}", t(cx, "drop.wholeWindow"));
        }
        let frame = Rect {
            x: frame.x + 2.0,
            y: frame.y + 2.0,
            w: frame.w - 4.0,
            h: frame.h - 4.0,
        };
        layer = layer.child(
            place(frame)
                .rounded(sz(theme::RADIUS_LG))
                .border_2()
                .border_color(p.muted)
                .when(!outline_only, |s| s.bg(p.accent.opacity(0.09)))
                .flex()
                .flex_col()
                .items_center()
                .justify_end()
                .pb(sz(12.0))
                .when(frame.w > 120.0 && frame.h > 60.0, |s| {
                    s.child(
                        div()
                            .max_w_full()
                            .flex()
                            .items_center()
                            .gap(sz(6.0))
                            .px(sz(12.0))
                            .py(sz(4.0))
                            .rounded_full()
                            .bg(p.surface)
                            .border_1()
                            .border_color(p.border_strong)
                            .text_size(sz(11.0))
                            .child(icon(glyph, 13.0, p.fg))
                            .child(div().min_w_0().truncate().child(text)),
                    )
                }),
        );
        if let DropTarget::Strip { group, index } = target {
            if let Some(g) = geo.groups.iter().find(|g| g.id == *group) {
                layer = layer.child(place(slot_rect(g, *index)).rounded_full().bg(p.fg));
            }
        }
    }
    let inside = |r: Rect| {
        pointer.0 >= r.x && pointer.0 <= r.x + r.w && pointer.1 >= r.y && pointer.1 <= r.y + r.h
    };
    if let Some(group) = geo.groups.iter().find(|g| inside(g.rect)) {
        let own = info.source_alone && info.source_group.as_deref() == Some(group.id.as_str());
        let zones = [
            Zone::Center,
            Zone::Side(Edge::Left),
            Zone::Side(Edge::Right),
            Zone::Side(Edge::Top),
            Zone::Side(Edge::Bottom),
        ];
        for zone in zones.into_iter().filter(|z| !own || *z == Zone::Center) {
            let aimed = match zone {
                Zone::Center => DropTarget::Pane {
                    group: group.id.clone(),
                    zone,
                    small: false,
                },
                Zone::Side(edge) => crate::layout::dnd::canonical_side(&group.id, edge, geo, &info),
            };
            let on = target == Some(&aimed);
            let color = if on { p.accent_fg } else { p.muted };
            layer = layer.child(
                place(compass_rect(group.body, zone))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(sz(theme::RADIUS_SM))
                    .border_1()
                    .border_color(p.border_strong)
                    .bg(if on { p.accent } else { p.surface })
                    .shadow_md()
                    .child(icon(zone_icon(zone), 16.0, color)),
            );
        }
    }
    if !geo.root.as_ref().is_some_and(|r| r.single) {
        for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
            let rect = root_button_rect(geo.w, geo.h, edge);
            let on = matches!(target, Some(DropTarget::Root { edge: e }) if *e == edge);
            let side = matches!(edge, Edge::Left | Edge::Right);
            let line = if side {
                Rect {
                    x: rect.x + rect.w / 2.0 - 2.0,
                    w: 4.0,
                    ..rect
                }
            } else {
                Rect {
                    y: rect.y + rect.h / 2.0 - 2.0,
                    h: 4.0,
                    ..rect
                }
            };
            layer = layer.child(place(line).rounded_full().bg(p.accent).opacity(if on {
                0.95
            } else {
                0.4
            }));
        }
    }
    layer.into_any_element()
}
