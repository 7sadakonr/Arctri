//! A workspace is separate from the others, like a group of browser tabs: it has its own grid of tabs and panes and
//! its own right-hand panel. `Store::layout` is the grid on screen; the others wait on the shelf.

use crate::layout::{self, Layout, TabRef};
use crate::store::Store;
use gpui::{Context, Window};
use serde_json::json;

impl Store {
    /// The grid on screen, then the others.
    pub(crate) fn grids(&self) -> impl Iterator<Item = &Layout> {
        std::iter::once(&self.layout).chain(self.shelf.values())
    }

    pub(crate) fn grids_mut(&mut self) -> impl Iterator<Item = &mut Layout> {
        std::iter::once(&mut self.layout).chain(self.shelf.values_mut())
    }

    /// The grid of a workspace, made empty when it has none.
    pub(crate) fn grid_of(&mut self, space: &str) -> &mut Layout {
        if self.here.as_deref() == Some(space) {
            &mut self.layout
        } else {
            self.shelf.entry(space.to_string()).or_default()
        }
    }

    /// Whether a session's terminal is in the grid of this workspace.
    pub fn is_in(&self, id: &str, space: &str) -> bool {
        let grid = if self.here.as_deref() == Some(space) {
            Some(&self.layout)
        } else {
            self.shelf.get(space)
        };
        grid.is_some_and(|g| g.tabs.contains_key(&layout::session_key(id)))
    }

    /// Every tab of a session, in whichever grid.
    pub(crate) fn keys_of(&self, id: &str) -> Vec<String> {
        self.grids().flat_map(|g| g.keys_of_session(id)).collect()
    }

    /// Takes a session's tabs out of the grids.
    pub(crate) fn lift(&mut self, id: &str) -> Vec<TabRef> {
        let mut out = Vec::new();
        for grid in self.grids_mut() {
            for key in grid.keys_of_session(id) {
                out.extend(grid.tabs.get(&key).cloned());
                grid.close_tab(&key);
            }
        }
        out
    }

    /// Puts another workspace's grid and panel on screen. [`Store::sync`] has to follow.
    pub(crate) fn swap_to(&mut self, space: &str, cx: &mut Context<Self>) {
        if self.here.as_deref() == Some(space) {
            return;
        }
        let next = self.shelf.remove(space).unwrap_or_default();
        let before = std::mem::replace(&mut self.layout, next);
        let open = self.prefs.sidebar_open;
        match self.here.replace(space.to_string()) {
            Some(old) => {
                self.panels.insert(old.clone(), open);
                self.shelf.insert(old, before);
            }
            // tabs that have no workspace yet come along
            None => {
                for tab in before.tabs.into_values() {
                    self.layout.insert_tab(tab, None, None, false);
                }
            }
        }
        if let Some(&wanted) = self.panels.get(space) {
            if wanted != open {
                self.prefs.sidebar_open = wanted;
                self.set_prefs(json!({ "sidebarOpen": wanted }), cx);
            }
        }
    }

    pub fn show_space(&mut self, space: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.here.as_deref() != Some(space) {
            self.swap_to(space, cx);
            self.sync(window, cx);
        }
    }

    /// Moves a session's tabs into the grid of its workspace, and goes there with it when it is the one in front.
    pub fn place(&mut self, id: &str, space: &str, window: &mut Window, cx: &mut Context<Self>) {
        let front = self.layout.active_session() == Some(id);
        // the first workspace the window hears of names the grid on screen
        if self.here.is_none() && front {
            self.here = Some(space.to_string());
            for tab in self
                .shelf
                .remove(space)
                .unwrap_or_default()
                .tabs
                .into_values()
            {
                self.layout.insert_tab(tab, None, None, false);
            }
            return self.sync(window, cx);
        }
        if self.is_in(id, space) {
            return;
        }
        let moved = self.lift(id);
        if moved.is_empty() {
            return;
        }
        if front {
            self.swap_to(space, cx);
        }
        let grid = self.grid_of(space);
        for tab in moved {
            grid.insert_tab(tab, None, None, false);
        }
        if front {
            grid.reveal(&layout::session_key(id));
        }
        self.sync(window, cx);
    }
}
