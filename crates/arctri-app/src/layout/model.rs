//! The tabs of the grid and what happens to them. Port of `model.ts`.
use super::tree::{Edge, Node};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileMode {
    File,
    Diff,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileTab {
    pub key: String,
    pub session_id: String,
    /// Identity within the session: the file's path, or `<rev>:<path>` for a file as a commit changed it.
    pub rel: String,
    pub mode: FileMode,
    /// The file's path when `rel` is not it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rev: Option<String>,
    /// Opened by a single click in the Changes list: the next such click replaces this tab.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub preview: bool,
}

impl FileTab {
    pub fn file_path(&self) -> &str {
        self.path.as_deref().unwrap_or(&self.rel)
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum TabRef {
    Session {
        key: String,
        #[serde(rename = "sessionId")]
        session_id: String,
    },
    File(FileTab),
    Transcript {
        key: String,
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(rename = "agentId")]
        agent_id: String,
        title: String,
    },
}

impl TabRef {
    pub fn session(id: &str) -> Self {
        TabRef::Session {
            key: session_key(id),
            session_id: id.to_string(),
        }
    }

    pub fn key(&self) -> &str {
        match self {
            TabRef::Session { key, .. } | TabRef::Transcript { key, .. } => key,
            TabRef::File(f) => &f.key,
        }
    }

    pub fn session_id(&self) -> &str {
        match self {
            TabRef::Session { session_id, .. } | TabRef::Transcript { session_id, .. } => {
                session_id
            }
            TabRef::File(f) => &f.session_id,
        }
    }
}

pub fn session_key(id: &str) -> String {
    format!("s:{id}")
}

pub fn file_key(id: &str, rel: &str) -> String {
    format!("f:{id}:{rel}")
}

pub fn transcript_key(id: &str, agent: &str) -> String {
    format!("t:{id}:{agent}")
}

#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
pub struct Group {
    pub id: String,
    pub tabs: Vec<String>,
    pub active: String,
}

pub struct OpenFile {
    pub session_id: String,
    pub rel: String,
    pub mode: FileMode,
    pub path: Option<String>,
    pub rev: Option<String>,
    pub preview: bool,
}

#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root: Option<Node>,
    pub groups: BTreeMap<String, Group>,
    pub tabs: BTreeMap<String, TabRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focused: Option<String>,
    /// A group shown alone, filling the workspace, until it is restored.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub zoomed: Option<String>,
}

impl Layout {
    pub fn group_ids(&self) -> Vec<String> {
        self.root.as_ref().map(Node::group_ids).unwrap_or_default()
    }

    pub fn group_of(&self, key: &str) -> Option<&Group> {
        self.groups
            .values()
            .find(|g| g.tabs.iter().any(|t| t == key))
    }

    fn group_id_of(&self, key: &str) -> Option<String> {
        self.group_of(key).map(|g| g.id.clone())
    }

    pub fn focused_group(&self) -> Option<&Group> {
        self.groups.get(self.focused.as_deref()?)
    }

    /// The tab in front of the focused group.
    pub fn front(&self) -> Option<&TabRef> {
        self.tabs.get(&self.focused_group()?.active)
    }

    /// The session in front: the one whose tab (or file) is shown in the focused group.
    pub fn active_session(&self) -> Option<&str> {
        self.front().map(TabRef::session_id)
    }

    /// Whether a tab is on screen: in front of a group that is shown.
    pub fn is_shown(&self, key: &str) -> bool {
        self.group_of(key)
            .is_some_and(|g| g.active == key && self.zoomed.as_ref().is_none_or(|z| *z == g.id))
    }

    fn new_group_id(&self) -> String {
        (1..)
            .map(|n| format!("g{n}"))
            .find(|id| !self.groups.contains_key(id))
            .unwrap_or_default()
    }

    fn add_group(&mut self, id: &str) {
        self.groups.insert(
            id.to_string(),
            Group {
                id: id.to_string(),
                ..Group::default()
            },
        );
    }

    /// Opens an empty group at an edge of `beside`.
    fn split_beside(&mut self, beside: &str, edge: Edge, ratio: f32) -> Option<String> {
        let root = self.root.take()?;
        let id = self.new_group_id();
        self.root = Some(root.split_group(beside, edge, &id, ratio));
        self.add_group(&id);
        Some(id)
    }

    /// Puts a tab into a group (the focused one by default), creating the first group when the grid is empty.
    pub fn insert_tab(
        &mut self,
        tab: TabRef,
        group: Option<&str>,
        index: Option<usize>,
        activate: bool,
    ) {
        let key = tab.key().to_string();
        self.tabs.insert(key.clone(), tab);
        let target = group
            .filter(|g| self.groups.contains_key(*g))
            .map(str::to_string)
            .or_else(|| self.focused.clone().filter(|f| self.groups.contains_key(f)))
            .or_else(|| self.group_ids().into_iter().next())
            .unwrap_or_else(|| {
                let id = self.new_group_id();
                self.root = Some(Node::group(&id));
                self.add_group(&id);
                self.focused = Some(id.clone());
                id
            });
        let Some(g) = self.groups.get_mut(&target) else {
            return;
        };
        if g.tabs.contains(&key) {
            if activate {
                self.reveal(&key);
            }
            return;
        }
        let at = index.map_or(g.tabs.len(), |i| i.min(g.tabs.len()));
        g.tabs.insert(at, key.clone());
        if activate || g.active.is_empty() {
            g.active = key;
        }
        if activate {
            self.focused = Some(target);
        }
    }

    /// Takes a tab out of its group (the tab stays known); an emptied group disappears and the grid closes up.
    fn detach(&mut self, key: &str) {
        let Some(id) = self.group_id_of(key) else {
            return;
        };
        let Some(g) = self.groups.get_mut(&id) else {
            return;
        };
        let i = g.tabs.iter().position(|t| t == key).unwrap_or(0);
        g.tabs.retain(|t| t != key);
        if !g.tabs.is_empty() {
            if g.active == key {
                g.active = g.tabs[i.min(g.tabs.len() - 1)].clone();
            }
            return;
        }
        self.drop_group(&id);
    }

    fn drop_group(&mut self, id: &str) {
        let old = self.group_ids();
        self.groups.remove(id);
        self.root = self.root.take().and_then(|r| r.remove_group(id));
        if self.focused.as_deref() == Some(id) {
            let now = self.group_ids();
            let at = old.iter().position(|g| g == id).unwrap_or(0);
            // prefer the group that was next to the one that closed
            self.focused = old
                .get(at + 1)
                .into_iter()
                .chain(at.checked_sub(1).and_then(|i| old.get(i)))
                .find(|g| now.contains(g))
                .or_else(|| now.first())
                .cloned();
        }
        if self.zoomed.as_deref() == Some(id) {
            self.zoomed = None;
        }
    }

    pub fn close_tab(&mut self, key: &str) {
        self.detach(key);
        self.tabs.remove(key);
    }

    /// The keys of the tabs that belong to a session: its terminal, its files and its transcripts.
    pub fn keys_of_session(&self, id: &str) -> Vec<String> {
        self.tabs
            .values()
            .filter(|t| t.session_id() == id)
            .map(|t| t.key().to_string())
            .collect()
    }

    /// Shows a tab and gives its group the focus.
    pub fn reveal(&mut self, key: &str) {
        let Some(id) = self.group_id_of(key) else {
            return;
        };
        if let Some(g) = self.groups.get_mut(&id) {
            g.active = key.to_string();
        }
        // a tab outside the zoomed group could not be seen
        if self.zoomed.as_deref().is_some_and(|z| z != id) {
            self.zoomed = None;
        }
        self.focused = Some(id);
    }

    /// Moves a tab into a group at a position; within the same group this only reorders.
    pub fn move_tab(&mut self, key: &str, group: &str, index: Option<usize>) {
        let (Some(tab), Some(from)) = (self.tabs.get(key).cloned(), self.group_id_of(key)) else {
            return;
        };
        if !self.groups.contains_key(group) {
            return;
        }
        if from == group {
            let Some(g) = self.groups.get_mut(group) else {
                return;
            };
            let was = g.tabs.iter().position(|t| t == key).unwrap_or(0);
            g.tabs.retain(|t| t != key);
            let at = index.map_or(g.tabs.len(), |i| {
                if i > was { i - 1 } else { i }.min(g.tabs.len())
            });
            g.tabs.insert(at, key.to_string());
            self.reveal(key);
            return;
        }
        self.detach(key);
        self.insert_tab(tab, Some(group), index, true);
    }

    /// Drops a tab on an edge of the whole grid.
    pub fn drop_on_root(&mut self, key: &str, edge: Edge, ratio: f32) {
        let Some(from) = self.group_of(key) else {
            return;
        };
        if self.group_ids().len() == 1 && from.tabs.len() == 1 {
            return;
        }
        let Some(root) = self.root.take() else {
            return;
        };
        let id = self.new_group_id();
        self.root = Some(root.split_root(edge, &id, ratio));
        self.add_group(&id);
        self.move_tab(key, &id, None);
    }

    /// Drops a tab on the edge of a group: the tab gets a new group on that side.
    pub fn drop_on_edge(&mut self, key: &str, group: &str, edge: Edge, ratio: f32) {
        let Some(g) = self.groups.get(group) else {
            return;
        };
        if !self.tabs.contains_key(key) || (g.tabs.len() == 1 && g.tabs[0] == key) {
            return;
        }
        if let Some(id) = self.split_beside(group, edge, ratio) {
            self.move_tab(key, &id, None);
        }
    }

    /// Drops a tab on a divider between two panes: a new group is inserted there.
    pub fn drop_on_divider(&mut self, key: &str, split: &str, index: usize) {
        if !self.tabs.contains_key(key) || self.group_of(key).is_none() {
            return;
        }
        let id = self.new_group_id();
        let Some(root) = self.root.as_mut() else {
            return;
        };
        root.insert_at_divider(split, index, &id);
        if !root.has_group(&id) {
            return;
        }
        self.add_group(&id);
        self.move_tab(key, &id, None);
    }

    /// Puts a tab in a group of its own beside the one holding `beside`, without moving the focus.
    pub fn insert_beside(&mut self, tab: TabRef, beside: &str, edge: Edge) {
        let Some(home) = self.group_id_of(beside) else {
            return self.insert_tab(tab, None, None, false);
        };
        let key = tab.key().to_string();
        if let Some(id) = self.split_beside(&home, edge, 0.5) {
            self.tabs.insert(key.clone(), tab);
            if let Some(g) = self.groups.get_mut(&id) {
                g.tabs = vec![key.clone()];
                g.active = key;
            }
        }
    }

    pub fn open_file(&mut self, f: OpenFile) {
        let key = file_key(&f.session_id, &f.rel);
        if self.group_of(&key).is_some() {
            if let Some(TabRef::File(known)) = self.tabs.get_mut(&key) {
                known.mode = f.mode;
                known.path = f.path.or(known.path.take());
                known.rev = f.rev.or(known.rev.take());
                return self.reveal(&key);
            }
        }
        if self.root.is_none() {
            return;
        }
        let tab = TabRef::File(FileTab {
            key: key.clone(),
            session_id: f.session_id.clone(),
            rel: f.rel,
            mode: f.mode,
            path: f.path,
            rev: f.rev,
            preview: f.preview,
        });
        let is_file = |k: &String| matches!(self.tabs.get(k), Some(TabRef::File(_)));
        let of_session = |k: &String| matches!(self.tabs.get(k), Some(TabRef::File(t)) if t.session_id == f.session_id);
        let target = self
            .focused_group()
            .filter(|g| is_file(&g.active))
            .or_else(|| self.groups.values().find(|g| g.tabs.iter().any(of_session)))
            .or_else(|| self.groups.values().find(|g| g.tabs.iter().any(is_file)))
            .map(|g| g.id.clone());
        let target = target.or_else(|| {
            // beside the session's own terminal, so the file opens next to what it belongs to
            let home = self
                .group_id_of(&session_key(&f.session_id))
                .or_else(|| self.focused.clone())
                .or_else(|| self.group_ids().into_iter().next())?;
            self.split_beside(&home, Edge::Right, 0.45)
        });
        let Some(target) = target else {
            return;
        };
        if f.preview {
            let old = self.groups.get(&target).and_then(|g| {
                g.tabs
                    .iter()
                    .find(|k| matches!(self.tabs.get(*k), Some(TabRef::File(t)) if t.preview))
                    .cloned()
            });
            if let (Some(old), Some(g)) = (old, self.groups.get_mut(&target)) {
                for t in &mut g.tabs {
                    if *t == old {
                        t.clone_from(&key);
                    }
                }
                g.active.clone_from(&key);
                self.tabs.remove(&old);
                self.tabs.insert(key, tab);
                self.focused = Some(target);
                return;
            }
        }
        self.insert_tab(tab, Some(&target), None, true);
    }

    /// Opens the transcript of a subagent or teammate beside the terminal of its lead.
    pub fn open_transcript(&mut self, session_id: &str, agent_id: &str, title: &str) {
        let key = transcript_key(session_id, agent_id);
        if self.group_of(&key).is_some() {
            return self.reveal(&key);
        }
        if self.root.is_none() {
            return;
        }
        let tab = TabRef::Transcript {
            key,
            session_id: session_id.into(),
            agent_id: agent_id.into(),
            title: title.into(),
        };
        let same = self
            .groups
            .values()
            .find(|g| {
                g.tabs.iter().any(|k| {
                    matches!(self.tabs.get(k), Some(TabRef::Transcript { session_id: s, .. }) if s == session_id)
                })
            })
            .map(|g| g.id.clone());
        let target = same.or_else(|| {
            let home = self
                .group_id_of(&session_key(session_id))
                .or_else(|| self.focused.clone())
                .or_else(|| self.group_ids().into_iter().next())?;
            self.split_beside(&home, Edge::Right, 0.45)
        });
        if let Some(target) = target {
            self.insert_tab(tab, Some(&target), None, true);
        }
    }

    /// A preview tab the person kept (edited or double-clicked) stops being one.
    pub fn keep(&mut self, key: &str) {
        if let Some(TabRef::File(f)) = self.tabs.get_mut(key) {
            f.preview = false;
        }
    }

    pub fn focus_group(&mut self, id: &str) {
        if self.groups.contains_key(id) {
            self.focused = Some(id.to_string());
        }
    }

    /// The group before or after the focused one, going round.
    pub fn focus_step(&mut self, step: isize) {
        let ids = self.group_ids();
        let Some(at) = ids.iter().position(|g| Some(g) == self.focused.as_ref()) else {
            return;
        };
        let next = (at as isize + step).rem_euclid(ids.len() as isize) as usize;
        self.focused = Some(ids[next].clone());
        if self.zoomed.is_some() {
            self.zoomed.clone_from(&self.focused);
        }
    }

    /// The tab `step` places from the one in front of the focused group.
    pub fn step_tab(&mut self, step: isize) {
        let Some(g) = self.focused_group() else {
            return;
        };
        let at = g.tabs.iter().position(|t| *t == g.active).unwrap_or(0) as isize;
        let key = g.tabs[(at + step).rem_euclid(g.tabs.len() as isize) as usize].clone();
        self.reveal(&key);
    }

    pub fn toggle_zoom(&mut self, group: Option<&str>) {
        let Some(id) = group.map(str::to_string).or_else(|| self.focused.clone()) else {
            return;
        };
        if !self.groups.contains_key(&id) {
            return;
        }
        self.zoomed = (self.zoomed.as_ref() != Some(&id)).then(|| id.clone());
        self.focused = Some(id);
    }

    /// Takes out the groups left without a tab (a split whose new tab never arrived).
    pub fn prune_empty(&mut self) {
        let empty: Vec<String> = self
            .groups
            .values()
            .filter(|g| g.tabs.is_empty())
            .map(|g| g.id.clone())
            .collect();
        for id in empty {
            self.drop_group(&id);
        }
    }

    /// A group with no tab yet at the edge of the focused one: the next tab that opens lands there.
    pub fn open_empty_group(&mut self, edge: Edge) {
        let Some(at) = self.focused.clone() else {
            return;
        };
        if let Some(id) = self.split_beside(&at, edge, 0.5) {
            self.focused = Some(id);
            self.zoomed = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(ids: &[&str]) -> Layout {
        let mut l = Layout::default();
        for id in ids {
            l.insert_tab(TabRef::session(id), None, None, true);
        }
        l
    }

    fn open(l: &mut Layout, rel: &str, mode: FileMode, preview: bool) {
        l.open_file(OpenFile {
            session_id: "a".into(),
            rel: rel.into(),
            mode,
            path: None,
            rev: None,
            preview,
        });
    }

    fn tabs_of(l: &Layout, n: usize) -> Vec<String> {
        l.groups[&l.group_ids()[n]].tabs.clone()
    }

    #[test]
    fn the_first_tab_creates_the_first_group() {
        let l = with(&["a"]);
        assert_eq!(l.group_ids().len(), 1);
        assert_eq!(l.active_session(), Some("a"));
    }

    #[test]
    fn dropping_on_an_edge_splits_and_both_stay_visible() {
        let mut l = with(&["a", "b"]);
        let g = l.focused.clone().unwrap();
        l.drop_on_edge("s:b", &g, Edge::Right, 0.5);
        assert_eq!(tabs_of(&l, 0), ["s:a"]);
        assert_eq!(tabs_of(&l, 1), ["s:b"]);
        assert!(l.is_shown("s:a") && l.is_shown("s:b"));
        l.toggle_zoom(None);
        assert!(!l.is_shown("s:a") && l.is_shown("s:b"));
    }

    #[test]
    fn a_group_cannot_be_split_off_its_only_tab() {
        let mut l = with(&["a"]);
        let before = l.clone();
        let g = l.focused.clone().unwrap();
        l.drop_on_edge("s:a", &g, Edge::Left, 0.5);
        l.drop_on_root("s:a", Edge::Left, 0.5);
        assert_eq!(l, before);
    }

    #[test]
    fn emptying_a_group_closes_it() {
        let mut l = with(&["a", "b"]);
        let g = l.focused.clone().unwrap();
        l.drop_on_edge("s:b", &g, Edge::Bottom, 0.5);
        l.move_tab("s:b", &g, None);
        assert_eq!(l.group_ids().len(), 1);
        assert_eq!(tabs_of(&l, 0), ["s:a", "s:b"]);
    }

    #[test]
    fn reorders_and_closes_to_the_neighbour() {
        let mut l = with(&["a", "b", "c"]);
        let g = l.focused.clone().unwrap();
        l.move_tab("s:c", &g, Some(0));
        assert_eq!(tabs_of(&l, 0), ["s:c", "s:a", "s:b"]);
        l.close_tab("s:c");
        assert_eq!(l.groups[&g].active, "s:a");
        assert!(!l.tabs.contains_key("s:c"));
    }

    #[test]
    fn files_open_to_the_right_and_join_each_other() {
        let mut l = with(&["a"]);
        open(&mut l, "x.ts", FileMode::File, false);
        assert_eq!(l.group_ids().len(), 2);
        open(&mut l, "y.ts", FileMode::Diff, false);
        assert_eq!(tabs_of(&l, 1), ["f:a:x.ts", "f:a:y.ts"]);
        open(&mut l, "x.ts", FileMode::Diff, false);
        assert_eq!(tabs_of(&l, 1).len(), 2);
        assert!(matches!(&l.tabs["f:a:x.ts"], TabRef::File(f) if f.mode == FileMode::Diff));
    }

    #[test]
    fn a_preview_is_replaced_by_the_next() {
        let mut l = with(&["a"]);
        open(&mut l, "x.ts", FileMode::Diff, true);
        open(&mut l, "y.ts", FileMode::Diff, true);
        assert_eq!(tabs_of(&l, 1), ["f:a:y.ts"]);
        assert!(!l.tabs.contains_key("f:a:x.ts"));
        l.keep("f:a:y.ts");
        open(&mut l, "z.ts", FileMode::Diff, true);
        assert_eq!(tabs_of(&l, 1), ["f:a:y.ts", "f:a:z.ts"]);
    }

    #[test]
    fn an_empty_group_waits_for_its_tab_or_is_pruned() {
        let mut l = with(&["a"]);
        l.open_empty_group(Edge::Right);
        l.insert_tab(TabRef::session("b"), None, None, true);
        assert_eq!(tabs_of(&l, 1), ["s:b"]);
        l.open_empty_group(Edge::Bottom);
        l.prune_empty();
        assert_eq!(l.group_ids().len(), 2);
    }

    #[test]
    fn keeps_the_saved_form() {
        let mut l = with(&["a"]);
        open(&mut l, "x.md", FileMode::File, false);
        let json = serde_json::to_string(&l).unwrap();
        assert!(json.contains(r#""sessionId":"a""#) && json.contains(r#""kind":"file""#));
        assert_eq!(serde_json::from_str::<Layout>(&json).unwrap(), l);
    }
}
