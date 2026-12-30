//! `dnd.test.ts`
use super::*;

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}

fn group(id: &str, x: f32, y: f32, w: f32, h: f32, tabs: &[(usize, f32, f32)]) -> GroupGeo {
    GroupGeo {
        id: id.into(),
        rect: rect(x, y, w, h),
        strip: rect(x, y, w, 36.0),
        body: rect(x, y + 36.0, w, h - 36.0),
        tabs: tabs.to_vec(),
    }
}

fn divider(adjacent: &[&str], before: &str, after: &str) -> DividerGeo {
    DividerGeo {
        split: "s1".into(),
        index: 0,
        dir: Dir::Row,
        rect: rect(400.0, 0.0, 1.0, 500.0),
        adjacent: adjacent.iter().map(|s| s.to_string()).collect(),
        before: before.into(),
        after: after.into(),
    }
}

fn root(first: &str, last: &str) -> Option<RootInfo> {
    Some(RootInfo {
        single: false,
        dir: Some(Dir::Row),
        first: first.into(),
        last: last.into(),
    })
}

fn alone() -> Option<RootInfo> {
    Some(RootInfo {
        single: true,
        ..RootInfo::default()
    })
}

/// Two columns side by side, a (x 0..400) and b (400..800), in 800x500.
fn geo() -> Geo {
    Geo {
        w: 800.0,
        h: 500.0,
        groups: vec![
            group(
                "a",
                0.0,
                0.0,
                400.0,
                500.0,
                &[(0, 0.0, 120.0), (1, 120.0, 120.0)],
            ),
            group("b", 400.0, 0.0, 400.0, 500.0, &[(0, 400.0, 120.0)]),
        ],
        dividers: vec![divider(&["a", "b"], "a", "b")],
        root: root("a", "b"),
    }
}

fn one(w: f32) -> Geo {
    Geo {
        w: 800.0,
        h: 500.0,
        groups: vec![group("a", 0.0, 0.0, w, 500.0, &[])],
        dividers: vec![],
        root: alone(),
    }
}

fn drag(source: &str, alone: bool, count: usize) -> DragInfo {
    DragInfo {
        source_group: Some(source.into()),
        source_alone: alone,
        group_count: count,
    }
}

fn at(x: f32, y: f32) -> Option<DropTarget> {
    drop_target_at((x, y), &geo(), None, &drag("a", false, 2))
}

fn strip(group: &str, index: usize) -> Option<DropTarget> {
    Some(DropTarget::Strip {
        group: group.into(),
        index,
    })
}

fn edge(edge: Edge) -> Option<DropTarget> {
    Some(DropTarget::Root { edge })
}

fn pane(group: &str, zone: Zone) -> Option<DropTarget> {
    Some(DropTarget::Pane {
        group: group.into(),
        zone,
        small: false,
    })
}

fn line() -> Option<DropTarget> {
    Some(DropTarget::Divider {
        split: "s1".into(),
        index: 0,
    })
}

const LEFT: Zone = Zone::Side(Edge::Left);
const TOP: Zone = Zone::Side(Edge::Top);
const BOTTOM: Zone = Zone::Side(Edge::Bottom);
const RIGHT: Zone = Zone::Side(Edge::Right);

#[test]
fn zones_of_a_pane() {
    let z = |x, y, w, h| zone_at(x, y, w, h, None);
    assert_eq!(z(10.0, 200.0, 800.0, 400.0), LEFT);
    assert_eq!(z(790.0, 200.0, 800.0, 400.0), RIGHT);
    assert_eq!(z(400.0, 10.0, 800.0, 400.0), TOP);
    assert_eq!(z(400.0, 390.0, 800.0, 400.0), BOTTOM);
    assert_eq!(z(400.0, 200.0, 800.0, 400.0), Zone::Center);
    assert_eq!(z(5.0, 60.0, 800.0, 400.0), LEFT);
    // a 400x400 pane: corners go to the nearer half
    assert_eq!(z(80.0, 30.0, 400.0, 400.0), TOP);
    assert_eq!(z(30.0, 80.0, 400.0, 400.0), LEFT);
    // the middle is at least 120 wide and at most 40 % of a big pane
    assert_eq!(z(55.0, 150.0, 220.0, 300.0), Zone::Center);
    assert_eq!(z(45.0, 150.0, 220.0, 300.0), LEFT);
    assert_eq!(z(200.0, 500.0, 1000.0, 1000.0), LEFT);
    assert_eq!(z(305.0, 500.0, 1000.0, 1000.0), Zone::Center);
}

#[test]
fn a_strip_inserts_before_between_and_after() {
    assert_eq!(at(30.0, 18.0), strip("a", 0));
    assert_eq!(at(150.0, 18.0), strip("a", 1));
    assert_eq!(at(370.0, 18.0), strip("a", 2));
    // also a little below it
    assert_eq!(at(200.0, 42.0), strip("a", 2));
    assert!(matches!(at(200.0, 48.0), Some(DropTarget::Pane { .. })));
}

#[test]
fn outer_edges_and_panes() {
    assert_eq!(at(200.0, 490.0), edge(Edge::Bottom));
    assert_eq!(at(600.0, 485.0), edge(Edge::Bottom));
    assert_eq!(at(4.0, 250.0), edge(Edge::Left));
    assert_eq!(at(797.0, 250.0), edge(Edge::Right));
    assert_eq!(at(300.0, 455.0), edge(Edge::Bottom));
    assert!(matches!(at(300.0, 440.0), Some(DropTarget::Pane { .. })));
    assert_eq!(at(200.0, 250.0), pane("a", Zone::Center));
    assert_eq!(at(600.0, 120.0), pane("b", TOP));
    assert_eq!(at(200.0, 120.0), pane("a", TOP));
    assert_eq!(at(-5.0, 100.0), None);
}

#[test]
fn a_zone_is_kept_until_clearly_past_the_border() {
    let go = |x, prev: Option<DropTarget>| {
        drop_target_at((x, 268.0), &geo(), prev.as_ref(), &drag("a", false, 2))
    };
    let middle = pane("a", Zone::Center);
    assert_eq!(go(115.0, None), edge(Edge::Left));
    assert_eq!(go(115.0, middle.clone()), middle);
    assert_eq!(go(125.0, None), middle);
    assert_eq!(go(125.0, edge(Edge::Left)), edge(Edge::Left));
    assert_eq!(go(60.0, middle), edge(Edge::Left));
}

#[test]
fn a_lone_tab_is_not_split_off_itself() {
    let t = drop_target_at((410.0, 250.0), &geo(), None, &drag("b", true, 2));
    assert_eq!(t, pane("b", Zone::Center));
    let mut g = one(800.0);
    g.root = None;
    let t = drop_target_at((200.0, 495.0), &g, None, &drag("a", true, 1));
    assert!(matches!(t, Some(DropTarget::Pane { .. })));
}

#[test]
fn a_small_pane_joins_instead_of_splitting() {
    let g = one(2.0 * MIN_SPLIT.0 - 20.0);
    let t = drop_target_at((20.0, 268.0), &g, None, &drag("a", false, 1));
    assert_eq!(
        t,
        Some(DropTarget::Pane {
            group: "a".into(),
            zone: Zone::Center,
            small: true
        })
    );
}

#[test]
fn dividers() {
    for x in [402.0, 390.0, 412.0, 430.0] {
        assert_eq!(at(x, 250.0), line(), "{x}");
    }
    assert_eq!(at(350.0, 250.0), line());
    assert_eq!(at(440.0, 250.0), line());
    assert_eq!(at(401.0, 18.0), line());
    let t = drop_target_at((402.0, 250.0), &geo(), None, &drag("a", true, 2));
    assert!(matches!(t, Some(DropTarget::Pane { .. })));
}

#[test]
fn one_zone_per_layout() {
    assert_eq!(at(60.0, 250.0), edge(Edge::Left));
    assert_eq!(at(760.0, 250.0), edge(Edge::Right));
    assert_eq!(at(200.0, 400.0), pane("a", BOTTOM));
    let g = one(800.0);
    let d = drag("a", false, 1);
    assert_eq!(drop_target_at((10.0, 250.0), &g, None, &d), pane("a", LEFT));
    assert_eq!(
        drop_target_at((400.0, 495.0), &g, None, &d),
        pane("a", BOTTOM)
    );
}

#[test]
fn a_nested_split_keeps_the_pane_zone() {
    let mut g = geo();
    g.groups[1] = group("b", 400.0, 0.0, 400.0, 250.0, &[(0, 400.0, 120.0)]);
    g.dividers = vec![divider(&["a", "b", "c"], "a", "")];
    g.root = root("a", "");
    let d = drag("a", false, 2);
    assert_eq!(
        drop_target_at((440.0, 150.0), &g, None, &d),
        pane("b", LEFT)
    );
    assert_eq!(drop_target_at((350.0, 250.0), &g, None, &d), line());
}

#[test]
fn the_slot_in_a_strip() {
    let g = geo();
    assert_eq!(slot_rect(&g.groups[0], 0), rect(-2.0, 5.0, 4.0, 26.0));
    assert_eq!(slot_rect(&g.groups[0], 1).x, 118.0);
    assert_eq!(slot_rect(&g.groups[0], 2).x, 238.0);
}

#[test]
fn compass_and_edge_buttons() {
    let g = geo();
    let body = g.groups[0].body;
    let mid = |r: Rect| (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let c = compass_rect(body, Zone::Center);
    assert_eq!(mid(c).0, body.x + body.w / 2.0);
    assert!(compass_rect(body, LEFT).x + c.w < c.x);
    assert!(compass_rect(body, BOTTOM).y > c.y + c.h);
    assert_eq!(c.w, 36.0);
    assert_eq!(
        compass_rect(rect(0.0, 0.0, 150.0, 300.0), Zone::Center).w,
        28.0
    );
    let point = |z| {
        let (x, y) = mid(compass_rect(body, z));
        at(x, y)
    };
    assert_eq!(point(Zone::Center), pane("a", Zone::Center));
    assert_eq!(point(RIGHT), line());
    assert_eq!(point(LEFT), edge(Edge::Left));
    assert_eq!(point(BOTTOM), pane("a", BOTTOM));
    let (x, y) = mid(compass_rect(body, RIGHT));
    let own = drop_target_at((x, y), &g, None, &drag("a", true, 2));
    assert_eq!(own, pane("a", Zone::Center));
    let (x, y) = mid(root_button_rect(g.w, g.h, Edge::Bottom));
    assert_eq!(at(x, y), edge(Edge::Bottom));
    let t = drop_target_at((x, y), &one(800.0), None, &drag("a", false, 1));
    assert!(!matches!(t, Some(DropTarget::Root { .. })));
}
