//! A tree of splits whose leaves are groups (a group is a row of tabs with one shown). Port of `tree.ts`.
use serde::{Deserialize, Serialize};

pub const MIN_SIZE: f32 = 0.08;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Dir {
    Row,
    Col,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Node {
    Group {
        id: String,
    },
    Split {
        id: String,
        dir: Dir,
        children: Vec<Node>,
        sizes: Vec<f32>,
    },
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Edge {
    fn dir(self) -> Dir {
        match self {
            Edge::Left | Edge::Right => Dir::Row,
            Edge::Top | Edge::Bottom => Dir::Col,
        }
    }

    fn before(self) -> bool {
        matches!(self, Edge::Left | Edge::Top)
    }
}

fn new_split_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    // a restored layout has ids from an earlier run, so the time is part of the name
    let at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    format!("split-{at}-{}", SEQ.fetch_add(1, Ordering::Relaxed))
}

fn normalize(sizes: &[f32]) -> Vec<f32> {
    let sum: f32 = sizes.iter().sum();
    sizes
        .iter()
        .map(|s| {
            if sum > 0.0 {
                s / sum
            } else {
                1.0 / sizes.len() as f32
            }
        })
        .collect()
}

/// Shares after a child is added at `at`: it gets 1/n, the others keep their proportions in the rest.
pub fn add_sibling(sizes: &[f32], at: usize) -> Vec<f32> {
    let n = (sizes.len() + 1) as f32;
    let mut next: Vec<f32> = sizes.iter().map(|s| s * (n - 1.0) / n).collect();
    next.insert(at.min(next.len()), 1.0 / n);
    next
}

impl Node {
    pub fn group(id: impl Into<String>) -> Self {
        Node::Group { id: id.into() }
    }

    pub fn id(&self) -> &str {
        match self {
            Node::Group { id } | Node::Split { id, .. } => id,
        }
    }

    /// The groups in reading order.
    pub fn group_ids(&self) -> Vec<String> {
        match self {
            Node::Group { id } => vec![id.clone()],
            Node::Split { children, .. } => children.iter().flat_map(Node::group_ids).collect(),
        }
    }

    pub fn has_group(&self, group: &str) -> bool {
        match self {
            Node::Group { id } => id == group,
            Node::Split { children, .. } => children.iter().any(|c| c.has_group(group)),
        }
    }

    fn wrap(self, edge: Edge, new_id: &str, ratio: f32) -> Node {
        let fresh = Node::group(new_id);
        let (children, sizes) = if edge.before() {
            (vec![fresh, self], vec![ratio, 1.0 - ratio])
        } else {
            (vec![self, fresh], vec![1.0 - ratio, ratio])
        };
        Node::Split {
            id: new_split_id(),
            dir: edge.dir(),
            children,
            sizes,
        }
    }

    /// Puts a new group at `edge` of `group`. In a split of the same direction it joins with an equal share.
    pub fn split_group(self, group: &str, edge: Edge, new_id: &str, ratio: f32) -> Node {
        match self {
            Node::Group { ref id } if id == group => self.wrap(edge, new_id, ratio),
            Node::Group { .. } => self,
            Node::Split {
                id,
                dir,
                mut children,
                mut sizes,
            } => {
                let here = children
                    .iter()
                    .position(|c| matches!(c, Node::Group { id } if id == group));
                match here {
                    Some(i) if dir == edge.dir() => {
                        let at = if edge.before() { i } else { i + 1 };
                        children.insert(at, Node::group(new_id));
                        sizes = add_sibling(&sizes, at);
                    }
                    _ => {
                        children = children
                            .into_iter()
                            .map(|c| c.split_group(group, edge, new_id, ratio))
                            .collect();
                    }
                }
                Node::Split {
                    id,
                    dir,
                    children,
                    sizes,
                }
            }
        }
    }

    /// Puts a new group along a whole edge of the grid.
    pub fn split_root(self, edge: Edge, new_id: &str, ratio: f32) -> Node {
        match self {
            Node::Split {
                id,
                dir,
                mut children,
                sizes,
            } if dir == edge.dir() => {
                let at = if edge.before() { 0 } else { children.len() };
                children.insert(at, Node::group(new_id));
                Node::Split {
                    id,
                    dir,
                    children,
                    sizes: add_sibling(&sizes, at),
                }
            }
            other => other.wrap(edge, new_id, ratio),
        }
    }

    /// A new group on the divider after child `index` of a split.
    pub fn insert_at_divider(&mut self, split: &str, index: usize, new_id: &str) {
        if let Node::Split {
            id,
            children,
            sizes,
            ..
        } = self
        {
            if id == split && index + 1 < children.len() {
                children.insert(index + 1, Node::group(new_id));
                *sizes = add_sibling(sizes, index + 1);
            } else {
                for child in children {
                    child.insert_at_divider(split, index, new_id);
                }
            }
        }
    }

    /// The area each group gets in `area` (dividers take no room here).
    pub fn rects(&self, area: Rect) -> Vec<(String, Rect)> {
        match self {
            Node::Group { id } => vec![(id.clone(), area)],
            Node::Split {
                dir,
                children,
                sizes,
                ..
            } => {
                let mut at = 0.0;
                let mut out = Vec::new();
                for (child, &share) in children.iter().zip(sizes) {
                    let r = match dir {
                        Dir::Row => Rect {
                            x: area.x + at * area.w,
                            w: share * area.w,
                            ..area
                        },
                        Dir::Col => Rect {
                            y: area.y + at * area.h,
                            h: share * area.h,
                            ..area
                        },
                    };
                    out.extend(child.rects(r));
                    at += share;
                }
                out
            }
        }
    }

    /// Takes a group out. A split left with one child gives way to it; same-direction splits are merged.
    pub fn remove_group(self, group: &str) -> Option<Node> {
        match self {
            Node::Group { ref id } => (id != group).then_some(self),
            Node::Split {
                id,
                dir,
                children,
                sizes,
            } => {
                let mut kept: Vec<(Node, f32)> = children
                    .into_iter()
                    .zip(sizes)
                    .filter_map(|(c, s)| c.remove_group(group).map(|c| (c, s)))
                    .collect();
                if kept.len() < 2 {
                    return kept.pop().map(|(node, _)| node);
                }
                let (mut nodes, mut shares) = (Vec::new(), Vec::new());
                for (node, size) in kept {
                    match node {
                        Node::Split {
                            dir: d,
                            children,
                            sizes,
                            ..
                        } if d == dir => {
                            nodes.extend(children);
                            shares.extend(sizes.iter().map(|s| s * size));
                        }
                        node => {
                            nodes.push(node);
                            shares.push(size);
                        }
                    }
                }
                Some(Node::Split {
                    id,
                    dir,
                    children: nodes,
                    sizes: normalize(&shares),
                })
            }
        }
    }

    /// New shares for one split, each at least `MIN_SIZE`, together 1.
    pub fn set_sizes(&mut self, split: &str, next: &[f32]) {
        if let Node::Split {
            id,
            children,
            sizes,
            ..
        } = self
        {
            if id == split {
                if next.len() == children.len() {
                    let floored: Vec<f32> = next.iter().map(|s| s.max(MIN_SIZE)).collect();
                    *sizes = normalize(&floored);
                }
            } else {
                for child in children {
                    child.set_sizes(split, next);
                }
            }
        }
    }
}

/// Moves the divider after child `index` by `delta`, taking from the neighbour; stops at the minimum.
pub fn drag_divider(sizes: &[f32], index: usize, delta: f32) -> Vec<f32> {
    let mut next = sizes.to_vec();
    if index + 1 >= next.len() {
        return next;
    }
    let (a, b) = (next[index], next[index + 1]);
    let d = delta.min(b - MIN_SIZE).max(MIN_SIZE - a);
    next[index] = a + d;
    next[index + 1] = b - d;
    next
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: &[f32], b: &[f32]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-5)
    }

    fn sizes(node: &Node) -> &[f32] {
        match node {
            Node::Split { sizes, .. } => sizes,
            _ => &[],
        }
    }

    #[test]
    fn splitting_the_same_way_adds_equal_siblings() {
        let root = Node::group("a")
            .split_group("a", Edge::Right, "b", 0.5)
            .split_group("b", Edge::Right, "c", 0.5);
        assert_eq!(root.group_ids(), ["a", "b", "c"]);
        assert!(close(sizes(&root), &[1.0 / 3.0; 3]));
    }

    #[test]
    fn removing_gives_way_and_merges() {
        let root = Node::group("a")
            .split_group("a", Edge::Right, "b", 0.5)
            .split_group("b", Edge::Bottom, "c", 0.5);
        let root = root.remove_group("c").unwrap();
        assert_eq!(root.group_ids(), ["a", "b"]);
        assert_eq!(root.remove_group("a"), Some(Node::group("b")));
        assert_eq!(Node::group("a").remove_group("a"), None);
    }

    #[test]
    fn dragging_stops_at_the_minimum() {
        assert!(close(&drag_divider(&[0.5, 0.5], 0, 0.9), &[0.92, 0.08]));
        assert!(close(&drag_divider(&[0.5, 0.5], 0, -0.9), &[0.08, 0.92]));
        assert!(close(&drag_divider(&[1.0], 0, 0.1), &[1.0]));
    }

    #[test]
    fn rects_fill_the_area() {
        let root = Node::group("a").split_group("a", Edge::Bottom, "b", 0.25);
        let area = Rect {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 80.0,
        };
        let rects = root.rects(area);
        assert_eq!(rects[0].1.h, 60.0);
        assert_eq!((rects[1].1.y, rects[1].1.h), (60.0, 20.0));
    }

    #[test]
    fn reads_the_saved_form_of_the_old_app() {
        let json = r#"{"type":"split","id":"split-1","dir":"row","sizes":[0.5,0.5],
                       "children":[{"type":"group","id":"g1"},{"type":"group","id":"g2"}]}"#;
        let node: Node = serde_json::from_str(json).unwrap();
        assert_eq!(node.group_ids(), ["g1", "g2"]);
        assert!(serde_json::to_string(&node)
            .unwrap()
            .contains(r#""dir":"row""#));
    }
}
