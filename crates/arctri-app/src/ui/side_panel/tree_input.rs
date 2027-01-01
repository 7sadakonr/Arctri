//! Walking the file tree with the arrow keys, and dragging its rows into folders.
use super::super::files::{self, Row};
use super::super::theme::{self, palette, sz};
use super::SidePanel;
use crate::i18n::{t, tf};
use gpui::{div, prelude::*, Context, DragMoveEvent, ScrollStrategy, SharedString, Window};
use std::time::Duration;

/// How long a drag rests on a closed folder before it opens.
const OPEN_ON_HOVER: Duration = Duration::from_millis(600);

/// Rows of the tree being dragged, and the chip that follows the pointer.
#[derive(Clone)]
pub(super) struct FileDrag {
    pub session: String,
    pub paths: Vec<String>,
}

impl Render for FileDrag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let name = match &self.paths[..] {
            [one] => files::base(one).to_string(),
            many => tf(cx, "files.dragMany", &[("count", &many.len().to_string())]).to_string(),
        };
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
            .child(SharedString::from(name))
    }
}

impl SidePanel {
    fn tree_rows(&self, cx: &Context<Self>) -> Vec<Row> {
        self.tree_lines(cx)
            .into_iter()
            .filter_map(|line| match line {
                super::files::Line::Entry(row) => Some(row),
                super::files::Line::Name { .. } => None,
            })
            .collect()
    }

    /// Makes `path` the selected row and brings it into view. `extend` picks everything from the anchor to it.
    fn select_row(&mut self, rows: &[Row], at: usize, extend: bool, cx: &mut Context<Self>) {
        let Some(row) = rows.get(at) else {
            return;
        };
        let path = row.path.clone();
        if extend {
            let anchor = self
                .anchor
                .clone()
                .or_else(|| self.data().and_then(|d| d.selected.clone()))
                .unwrap_or_else(|| path.clone());
            if let Some(from) = rows.iter().position(|r| r.path == anchor) {
                self.picked = rows[from.min(at)..=from.max(at)]
                    .iter()
                    .map(|r| r.path.clone())
                    .collect();
            }
            self.anchor = Some(anchor);
        } else {
            self.picked.clear();
            self.anchor = Some(path.clone());
        }
        if let Some(data) = self.data_mut() {
            data.selected = Some(path);
        }
        self.tree_scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// The arrows, Enter and Escape of the tree. False for any other key.
    pub(super) fn walk_tree(
        &mut self,
        key: &str,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !matches!(key, "up" | "down" | "left" | "right" | "enter" | "escape") {
            return false;
        }
        let rows = self.tree_rows(cx);
        let selected = self.data().and_then(|d| d.selected.clone());
        let at = selected.and_then(|s| rows.iter().position(|r| r.path == s));
        let row = at.map(|i| rows[i].clone());
        match (key, at, row) {
            ("down", at, _) => {
                let next = at.map_or(0, |i| (i + 1).min(rows.len().saturating_sub(1)));
                self.select_row(&rows, next, shift, cx);
            }
            ("up", at, _) => {
                let next = at.map_or(0, |i| i.saturating_sub(1));
                self.select_row(&rows, next, shift, cx);
            }
            ("right", Some(i), Some(row)) if row.is_dir => {
                if !row.open {
                    self.toggle_dir(row.path, cx);
                } else if rows.get(i + 1).is_some_and(|next| next.depth > row.depth) {
                    self.select_row(&rows, i + 1, false, cx);
                }
            }
            ("left", Some(i), Some(row)) => {
                if row.is_dir && row.open {
                    self.toggle_dir(row.path, cx);
                } else if let Some(up) = rows[..i].iter().rposition(|r| r.depth < row.depth) {
                    self.select_row(&rows, up, false, cx);
                }
            }
            ("enter", _, Some(row)) if row.is_dir => self.toggle_dir(row.path, cx),
            ("enter", _, Some(row)) => self.open_file(&row.path, window, cx),
            ("escape", _, _) if !self.picked.is_empty() || self.clip.is_some() => {
                self.picked.clear();
                self.clip = None;
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    /// What dragging the row `path` carries: the picked rows when it is one of them.
    pub(super) fn drag_of(&self, path: &str) -> Option<FileDrag> {
        Some(FileDrag {
            session: self.tab.as_ref()?.id.clone(),
            paths: self.acting(path),
        })
    }

    /// A folder cannot take itself or what it lies in.
    pub(super) fn can_take(&self, drag: &FileDrag, into: &str) -> bool {
        let Some(tab) = &self.tab else {
            return false;
        };
        drag.session == tab.id && !drag.paths.iter().any(|p| files::is_under(into, p, tab.sep))
    }

    /// Where a drop on this row goes: the folder itself, or the one the file is in.
    pub(super) fn drop_dir(&self, row: &Row) -> String {
        let sep = self.tab.as_ref().map_or('/', |t| t.sep);
        if row.is_dir {
            row.path.clone()
        } else {
            files::parent_of(&row.path, sep).to_string()
        }
    }

    /// Dragged rows are moved; with Alt (Option) held they are copied.
    pub(super) fn drop_files(
        &mut self,
        drag: &FileDrag,
        into: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.hover_open = None;
        if !self.can_take(drag, &into) {
            return;
        }
        let moving = !window.modifiers().alt;
        self.transfer(drag.paths.clone(), into, moving, window, cx);
    }

    /// A closed folder that is held over for a moment opens, so the way down to the target can be followed.
    pub(super) fn hover_folder(
        &mut self,
        event: &DragMoveEvent<FileDrag>,
        row: &Row,
        cx: &mut Context<Self>,
    ) {
        let over = event.bounds.contains(&event.event.position);
        let waiting = self
            .hover_open
            .as_ref()
            .is_some_and(|(p, _)| *p == row.path);
        if !over {
            if waiting {
                self.hover_open = None;
            }
            return;
        }
        if waiting || row.open {
            return;
        }
        let path = row.path.clone();
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(OPEN_ON_HOVER).await;
            let _ = this.update(cx, |this, cx| {
                let Some((path, _)) = this.hover_open.take() else {
                    return;
                };
                if cx.has_active_drag() && this.data().is_some_and(|d| !d.expanded.contains(&path))
                {
                    this.toggle_dir(path, cx);
                    cx.notify();
                }
            });
        });
        self.hover_open = Some((path, task));
    }

    pub(super) fn invalid_name(&mut self, cx: &mut Context<Self>) {
        self.notice = Some(t(cx, "files.invalidName"));
        cx.notify();
    }
}
