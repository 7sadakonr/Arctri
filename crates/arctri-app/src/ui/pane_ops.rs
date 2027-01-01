//! What the panes and their tab menus ask of the store.
use crate::layout::{session_key, Edge, Siblings, TabRef};
use crate::store::{Launch, Store};
use arctri_core::types::{SessionInfo, SessionKind};
use gpui::{Context, Window};
use serde_json::json;

/// What opens a tab like this one: the same shell or agent in the same folder.
fn like(info: &SessionInfo) -> Launch {
    Launch {
        profile: Some(info.profile_id.clone()),
        cwd: info.cwd.as_ref().and_then(|c| serde_json::to_value(c).ok()),
        command: None,
        agent: (info.kind == SessionKind::Agent)
            .then_some(info.agent_id)
            .flatten()
            .map(|id| json!({ "adapterId": id, "options": {} })),
        beside: Some(info.id.clone()),
    }
}

impl Store {
    /// Splits the focused pane at an edge. With several tabs the front one moves to the new pane; with only one, a
    /// tab like it opens beside it.
    pub fn split(&mut self, edge: Edge, window: &mut Window, cx: &mut Context<Self>) {
        let Some(group) = self.layout.focused_group().cloned() else {
            return;
        };
        if group.tabs.len() > 1 {
            self.arrange(
                |l| l.drop_on_edge(&group.active, &group.id, edge, 0.5),
                window,
                cx,
            );
            return;
        }
        let launch = self.active_tab().map(|t| like(&t.info)).unwrap_or_default();
        self.layout.open_empty_group(edge);
        self.sync(window, cx);
        self.open(launch, window, cx);
    }

    /// A new tab like the one in front of this pane.
    pub fn open_similar(&mut self, group: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.arrange(|l| l.focus_group(group), window, cx);
        let launch = self.active_tab().map(|t| like(&t.info)).unwrap_or_default();
        self.open(launch, window, cx);
    }

    pub fn duplicate(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(launch) = self
            .tabs
            .iter()
            .find(|t| t.info.id == id)
            .map(|t| like(&t.info))
        {
            self.open(launch, window, cx);
        }
    }

    pub fn restart(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.duplicate(id, window, cx);
        self.close_tab(id, window, cx);
    }

    /// Pinned tabs stay together at the left of their pane.
    pub fn toggle_pin(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.pinned.remove(id) {
            self.pinned.insert(id.to_string());
        }
        let key = session_key(id);
        let Some(group) = self.layout.group_of(&key).cloned() else {
            return;
        };
        let pinned = |k: &String| matches!(self.layout.tabs.get(k), Some(TabRef::Session { session_id, .. }) if self.pinned.contains(session_id));
        // before the first tab that is not pinned
        let at = group
            .tabs
            .iter()
            .position(|k| *k != key && !pinned(k))
            .unwrap_or(group.tabs.len());
        self.arrange(|l| l.move_tab(&key, &group.id, Some(at)), window, cx);
    }

    /// Closes the other tabs of a tab's pane, or those to its right. Pinned ones stay.
    pub fn close_siblings(
        &mut self,
        key: &str,
        which: Siblings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for key in self.layout.siblings_of(key, which) {
            let pinned = matches!(self.layout.tabs.get(&key), Some(TabRef::Session { session_id, .. }) if self.pinned.contains(session_id));
            if !pinned {
                self.close_key(&key, window, cx);
            }
        }
    }

    pub fn rename(&mut self, id: &str, title: &str, cx: &mut Context<Self>) {
        self.backend
            .send("session:rename", json!({ "id": id, "title": title }));
        cx.notify();
    }
}
