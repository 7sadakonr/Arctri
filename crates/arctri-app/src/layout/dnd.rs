//! Where a dragged tab would land, from the pointer and the measured grid. Port of `dnd.ts`. Pure: no GPUI here.
use super::model::Layout;
use super::tree::{Dir, Edge, Rect};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Zone {
    Center,
    Side(Edge),
}

#[derive(Clone, PartialEq, Debug)]
pub enum DropTarget {
    /// Into a tab strip, before the tab at `index`.
    Strip { group: String, index: usize },
    /// A pane across a whole edge of the grid.
    Root { edge: Edge },
    /// A new pane on the divider after child `index` of a split.
    Divider { split: String, index: usize },
    /// A side of a pane, or into it. `small`: it was too small to split.
    Pane {
        group: String,
        zone: Zone,
        small: bool,
    },
}

pub struct GroupGeo {
    pub id: String,
    /// The whole group: its tab strip and the area below it.
    pub rect: Rect,
    pub strip: Rect,
    pub body: Rect,
    /// The tabs that are drawn: the index each has in its group, its left and its width.
    pub tabs: Vec<(usize, f32, f32)>,
}

/// A divider between two panes.
pub struct DividerGeo {
    pub split: String,
    /// The divider after child `index` of the split.
    pub index: usize,
    pub dir: Dir,
    pub rect: Rect,
    /// The groups on either side of it.
    pub adjacent: Vec<String>,
    /// The pane right before / after it when that side is one pane (not a nested split), else empty.
    pub before: String,
    pub after: String,
}

/// How the grid is divided at the top level.
#[derive(Default)]
pub struct RootInfo {
    pub single: bool,
    pub dir: Option<Dir>,
    pub first: String,
    pub last: String,
}

pub struct Geo {
    /// Width and height of the workspace; every position is relative to its top left.
    pub w: f32,
    pub h: f32,
    pub groups: Vec<GroupGeo>,
    pub dividers: Vec<DividerGeo>,
    pub root: Option<RootInfo>,
}

pub struct DragInfo {
    pub source_group: Option<String>,
    /// The dragged tab is the only one of its group (so that group would go away).
    pub source_alone: bool,
    pub group_count: usize,
}

const CENTER_SHARE: f32 = 0.4;
const CENTER_MIN: (f32, f32) = (120.0, 80.0);
/// A pane is not split when the half the new pane would get is smaller than this.
pub const MIN_SPLIT: (f32, f32) = (160.0, 100.0);
/// A share of the pane for the side the pointer was in last time: no flicker on a border.
const SIDE_BIAS: f32 = 0.03;
const STICKY_PX: f32 = 16.0;
pub const DIVIDER_PX: f32 = 14.0;
pub const ROOT_EDGE_PX: f32 = 48.0;
/// The top edge of the window is the tab strips, so only this rim counts for "along the top".
pub const ROOT_TOP_RIM_PX: f32 = 14.0;
pub const STRIP_SLACK_PX: f32 = 8.0;
const COMPASS_PX: f32 = 36.0;
const COMPASS_SMALL_PX: f32 = 28.0;
const COMPASS_GAP: f32 = 8.0;
const COMPASS_SLACK: f32 = 8.0;
const ROOT_BAR_LEN: f32 = 96.0;
const ROOT_BAR_THICK: f32 = 32.0;
const ROOT_BAR_TOP: f32 = 40.0;

const EDGES: [Edge; 4] = [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom];
const ZONES: [Zone; 5] = [
    Zone::Center,
    Zone::Side(Edge::Left),
    Zone::Side(Edge::Right),
    Zone::Side(Edge::Top),
    Zone::Side(Edge::Bottom),
];

/// Which part of a pane the pointer is over: a box in the middle joins as a tab, and the rest is cut by the pane's
/// diagonals into four halves. `sticky` is the zone it was in a moment ago, which is kept a little longer.
pub fn zone_at(x: f32, y: f32, w: f32, h: f32, sticky: Option<Zone>) -> Zone {
    if w <= 0.0 || h <= 0.0 {
        return Zone::Center;
    }
    let half = |dim: f32, min: f32| (0.3 * dim).min((CENTER_SHARE / 2.0 * dim).max(min / 2.0));
    let grow = match sticky {
        Some(Zone::Center) => STICKY_PX,
        Some(_) => -STICKY_PX,
        None => 0.0,
    };
    let hw = (half(w, CENTER_MIN.0) + grow).max(0.0);
    let hh = (half(h, CENTER_MIN.1) + grow).max(0.0);
    if (x - w / 2.0).abs() <= hw && (y - h / 2.0).abs() <= hh {
        return Zone::Center;
    }
    let (fx, fy) = (x / w, y / h);
    let distance = |(edge, d): (Edge, f32)| {
        if sticky == Some(Zone::Side(edge)) {
            d - SIDE_BIAS
        } else {
            d
        }
    };
    let mut best = (Edge::Left, fx);
    for c in [
        (Edge::Right, 1.0 - fx),
        (Edge::Top, fy),
        (Edge::Bottom, 1.0 - fy),
    ] {
        if distance(c) < distance(best) {
            best = c;
        }
    }
    Zone::Side(best.0)
}

fn inside(r: Rect, x: f32, y: f32) -> bool {
    x >= r.x && x <= r.x + r.w && y >= r.y && y <= r.y + r.h
}

fn grow(r: Rect, n: f32) -> Rect {
    Rect {
        x: r.x - n,
        y: r.y - n,
        w: r.w + 2.0 * n,
        h: r.h + 2.0 * n,
    }
}

/// The five buttons of the compass, as a cross in the middle of a pane's body.
pub fn compass_rect(body: Rect, zone: Zone) -> Rect {
    let s = if body.w < 160.0 || body.h < 160.0 {
        COMPASS_SMALL_PX
    } else {
        COMPASS_PX
    };
    let cx = body.x + body.w / 2.0 - s / 2.0;
    let cy = body.y + body.h / 2.0 - s / 2.0;
    let step = s + COMPASS_GAP;
    let (dx, dy) = match zone {
        Zone::Center => (0.0, 0.0),
        Zone::Side(Edge::Left) => (-1.0, 0.0),
        Zone::Side(Edge::Right) => (1.0, 0.0),
        Zone::Side(Edge::Top) => (0.0, -1.0),
        Zone::Side(Edge::Bottom) => (0.0, 1.0),
    };
    Rect {
        x: cx + dx * step,
        y: cy + dy * step,
        w: s,
        h: s,
    }
}

/// The bars in the middle of the workspace's edges: a pane across the whole width or height.
pub fn root_button_rect(w: f32, h: f32, edge: Edge) -> Rect {
    let (l, t) = (ROOT_BAR_LEN, ROOT_BAR_THICK);
    let (x, y, w, h) = match edge {
        Edge::Left => (0.0, h / 2.0 - l / 2.0, t, l),
        Edge::Right => (w - t, h / 2.0 - l / 2.0, t, l),
        Edge::Top => (w / 2.0 - l / 2.0, ROOT_BAR_TOP, l, t),
        Edge::Bottom => (w / 2.0 - l / 2.0, h - t, l, t),
    };
    Rect { x, y, w, h }
}

/// The one place that decides where a drop would land.
pub fn drop_target_at(
    (x, y): (f32, f32),
    geo: &Geo,
    prev: Option<&DropTarget>,
    drag: &DragInfo,
) -> Option<DropTarget> {
    let all = Rect {
        x: 0.0,
        y: 0.0,
        w: geo.w,
        h: geo.h,
    };
    if !inside(all, x, y) {
        return None;
    }
    let single = geo
        .root
        .as_ref()
        .map_or(drag.group_count == 1, |r| r.single);
    let own = |group: &str| drag.source_alone && drag.source_group.as_deref() == Some(group);
    let pane = |group: &str, zone: Zone| DropTarget::Pane {
        group: group.to_string(),
        zone,
        small: false,
    };

    // the buttons of the workspace's edges, then the compass of the pane under the pointer: a button is exact
    if !single {
        for edge in EDGES {
            if inside(
                grow(root_button_rect(geo.w, geo.h, edge), COMPASS_SLACK),
                x,
                y,
            ) {
                return Some(DropTarget::Root { edge });
            }
        }
    }
    if let Some(under) = geo.groups.iter().find(|g| inside(g.rect, x, y)) {
        for zone in ZONES {
            // it cannot be split off itself
            if own(&under.id) && zone != Zone::Center {
                continue;
            }
            if !inside(grow(compass_rect(under.body, zone), COMPASS_SLACK), x, y) {
                continue;
            }
            return Some(match zone {
                Zone::Center => pane(&under.id, zone),
                Zone::Side(edge) => canonical_side(&under.id, edge, geo, drag),
            });
        }
    }

    // on the line between two panes: a new pane the full length of that line
    for d in &geo.dividers {
        let hit = match d.dir {
            Dir::Row => Rect {
                x: d.rect.x - DIVIDER_PX,
                w: d.rect.w + 2.0 * DIVIDER_PX,
                ..d.rect
            },
            Dir::Col => Rect {
                y: d.rect.y - DIVIDER_PX,
                h: d.rect.h + 2.0 * DIVIDER_PX,
                ..d.rect
            },
        };
        // next to the only tab of its own group this would put the tab back where it is
        if inside(hit, x, y) && !d.adjacent.iter().any(|g| own(g)) {
            return Some(DropTarget::Divider {
                split: d.split.clone(),
                index: d.index,
            });
        }
    }

    // a tab strip: insert at the position the pointer is at
    for g in &geo.groups {
        let strip = Rect {
            h: g.strip.h + STRIP_SLACK_PX,
            ..g.strip
        };
        if !inside(strip, x, y) {
            continue;
        }
        let index = g
            .tabs
            .iter()
            .rfind(|(_, left, width)| left + width / 2.0 < x)
            .map_or_else(|| g.tabs.first().map_or(0, |t| t.0), |t| t.0 + 1);
        return Some(DropTarget::Strip {
            group: g.id.clone(),
            index,
        });
    }

    // along an outer edge of the whole grid; a single pane's own sides already are that
    if !single {
        let mut near = (Edge::Left, x);
        for c in [(Edge::Right, geo.w - x), (Edge::Bottom, geo.h - y)] {
            if c.1 < near.1 {
                near = c;
            }
        }
        if y < ROOT_TOP_RIM_PX && y < near.1 {
            near = (Edge::Top, y);
        }
        if near.1 < ROOT_EDGE_PX {
            return Some(DropTarget::Root { edge: near.0 });
        }
    }

    let g = geo.groups.iter().find(|g| inside(g.body, x, y))?;
    if own(&g.id) {
        return Some(pane(&g.id, Zone::Center));
    }
    let make = |zone: Zone| match zone {
        Zone::Center => pane(&g.id, zone),
        Zone::Side(edge) => canonical_side(&g.id, edge, geo, drag),
    };
    // the zone it was in a moment ago (found from the previous target) is kept a little longer
    let before = prev.and_then(|p| ZONES.into_iter().find(|z| make(*z) == *p));
    Some(make(zone_at(
        x - g.body.x,
        y - g.body.y,
        g.body.w,
        g.body.h,
        before,
    )))
}

/// The target for one side of a pane. Where that side is the edge of the grid, or the border with a neighbour,
/// splitting there gives the same layout as the edge or the divider, so it is that one target.
pub fn canonical_side(group: &str, edge: Edge, geo: &Geo, drag: &DragInfo) -> DropTarget {
    let side = matches!(edge, Edge::Left | Edge::Right);
    let g = geo.groups.iter().find(|g| g.id == group);
    if g.is_some_and(|g| {
        if side {
            g.rect.w / 2.0 < MIN_SPLIT.0
        } else {
            g.rect.h / 2.0 < MIN_SPLIT.1
        }
    }) {
        return DropTarget::Pane {
            group: group.to_string(),
            zone: Zone::Center,
            small: true,
        };
    }
    if let Some(info) = geo.root.as_ref().filter(|r| !r.single) {
        if let Some(dir) = info.dir {
            let first = edge
                == if dir == Dir::Row {
                    Edge::Left
                } else {
                    Edge::Top
                };
            let last = edge
                == if dir == Dir::Row {
                    Edge::Right
                } else {
                    Edge::Bottom
                };
            if (first && info.first == group) || (last && info.last == group) {
                return DropTarget::Root { edge };
            }
        }
    }
    let dir = if side { Dir::Row } else { Dir::Col };
    let after = matches!(edge, Edge::Right | Edge::Bottom);
    let d = geo.dividers.iter().find(|d| {
        d.dir == dir
            && if after {
                d.before == group
            } else {
                d.after == group
            }
    });
    match d {
        // next to the only tab of its own pane this would put the tab back where it is
        Some(d)
            if !(drag.source_alone
                && drag
                    .source_group
                    .as_ref()
                    .is_some_and(|s| d.adjacent.contains(s))) =>
        {
            DropTarget::Divider {
                split: d.split.clone(),
                index: d.index,
            }
        }
        _ => DropTarget::Pane {
            group: group.to_string(),
            zone: Zone::Side(edge),
            small: false,
        },
    }
}

/// The slim marker at the slot where a dropped tab would sit in a tab strip.
pub fn slot_rect(g: &GroupGeo, index: usize) -> Rect {
    let x = g
        .tabs
        .iter()
        .find(|t| t.0 == index)
        .map(|t| t.1)
        .or_else(|| g.tabs.last().map(|t| t.1 + t.2))
        .unwrap_or(g.strip.x);
    Rect {
        x: x - 2.0,
        y: g.strip.y + 5.0,
        w: 4.0,
        h: g.strip.h - 10.0,
    }
}

impl Layout {
    pub fn apply_drop(&mut self, key: &str, target: &DropTarget) {
        match target {
            DropTarget::Strip { group, index } => self.move_tab(key, group, Some(*index)),
            DropTarget::Root { edge } => self.drop_on_root(key, *edge, 0.5),
            DropTarget::Divider { split, index } => self.drop_on_divider(key, split, *index),
            DropTarget::Pane { group, zone, .. } => match zone {
                Zone::Center => self.move_tab(key, group, None),
                Zone::Side(edge) => self.drop_on_edge(key, group, *edge, 0.5),
            },
        }
    }
}

#[cfg(test)]
mod tests;
