//! The file tree: the files below the tab's folder, with a dot on those holding edits that are not saved.
use super::super::components::{file_image, icon};
use super::super::files::{self, Row};
use super::super::theme::{self, palette, sz};
use super::tree_input::FileDrag;
use super::{widgets, Edit, SidePanel};
use crate::i18n::t;
use crate::layout::{FileMode, OpenFile};
use gpui::{
    div, prelude::*, uniform_list, AnyElement, ClipboardItem, Context, DragMoveEvent, ElementId,
    MouseButton, SharedString, WeakEntity, Window,
};
use gpui_component::input::Input;
use gpui_component::menu::{ContextMenuExt, PopupMenu, PopupMenuItem};
use gpui_component::Sizable as _;
use serde_json::json;
use std::collections::HashSet;

const ROW_H: f32 = 26.0;

/// A line of the tree as drawn: a listed entry, or the field a name is typed in.
pub(super) enum Line {
    Entry(Row),
    Name { depth: usize, is_dir: bool },
}

fn lines(rows: Vec<Row>, edit: Option<&Edit>) -> Vec<Line> {
    match edit {
        Some(Edit::Rename(path)) => rows
            .into_iter()
            .map(|r| {
                if &r.path == path {
                    Line::Name {
                        depth: r.depth,
                        is_dir: r.is_dir,
                    }
                } else {
                    Line::Entry(r)
                }
            })
            .collect(),
        Some(Edit::Create { parent, is_dir }) => {
            let at = rows.iter().position(|r| &r.path == parent);
            let depth = at.map_or(0, |i| rows[i].depth + 1);
            let at = at.map_or(0, |i| i + 1);
            let mut out: Vec<Line> = rows.into_iter().map(Line::Entry).collect();
            out.insert(
                at.min(out.len()),
                Line::Name {
                    depth,
                    is_dir: *is_dir,
                },
            );
            out
        }
        None => rows.into_iter().map(Line::Entry).collect(),
    }
}

impl SidePanel {
    pub(super) fn tree_lines(&self, cx: &Context<Self>) -> Vec<Line> {
        let (Some(tab), Some(data)) = (&self.tab, self.data()) else {
            return Vec::new();
        };
        let filter = self.filter.read(cx).value();
        let mut rows = files::rows(&data.tree, &data.expanded, &filter, tab.sep);
        if self.hide_dotfiles {
            rows.retain(|r| !r.path.split(tab.sep).any(|part| part.starts_with('.')));
        }
        lines(rows, self.edit.as_ref())
    }

    pub(super) fn shown_paths(&self, cx: &Context<Self>) -> Vec<String> {
        self.tree_lines(cx)
            .into_iter()
            .filter_map(|line| match line {
                Line::Entry(row) => Some(row.path),
                Line::Name { .. } => None,
            })
            .collect()
    }

    pub(super) fn files_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let data = self.data();
        let failed = data.is_some_and(|d| d.root_failed);
        let loading = data.is_none_or(|d| !d.tree.contains_key(""));
        let count = self.tree_lines(cx).len();
        let panel = cx.entity().downgrade();
        let body = if failed {
            widgets::message(t(cx, "files.loadFailed"), cx).into_any_element()
        } else if loading {
            widgets::message("…", cx).into_any_element()
        } else if count == 0 {
            widgets::message(t(cx, "files.empty"), cx).into_any_element()
        } else {
            uniform_list(
                "tree",
                count,
                cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                    let unsaved = this
                        .tab
                        .as_ref()
                        .map(|tab| this.store.read(cx).unsaved_in(&tab.cwd, cx))
                        .unwrap_or_default();
                    let lines = this.tree_lines(cx);
                    lines
                        .into_iter()
                        .skip(range.start)
                        .take(range.len())
                        .map(|line| match line {
                            Line::Entry(row) => this.tree_row(row, &unsaved, cx),
                            Line::Name { depth, is_dir } => this.name_row(depth, is_dir, cx),
                        })
                        .collect()
                }),
            )
            .track_scroll(&self.tree_scroll)
            .size_full()
            .px(sz(6.0))
            .into_any_element()
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div().px(sz(8.0)).pb(sz(8.0)).flex_none().child(
                    Input::new(&self.filter)
                        .small()
                        .prefix(icon("search", 13.0, p.subtle))
                        .cleanable(true),
                ),
            )
            .child(
                div()
                    .id("tree-area")
                    .key_context("ArctriTree")
                    .track_focus(&self.tree_focus)
                    .on_key_down(cx.listener(Self::tree_key))
                    // dropped on no row: into the folder of the tab
                    .on_drop(cx.listener(|this, drag: &FileDrag, window, cx| {
                        this.drop_files(drag, String::new(), window, cx)
                    }))
                    .flex_1()
                    .min_h_0()
                    .pb(sz(6.0))
                    .child(body)
                    .context_menu(move |menu, _, cx| {
                        let state = panel.upgrade().map(|p| {
                            let p = p.read(cx);
                            (p.can_paste(), p.hide_dotfiles)
                        });
                        root_menu(menu, panel.clone(), state.unwrap_or_default(), cx)
                    }),
            )
            .into_any_element()
    }

    fn tree_row(
        &mut self,
        row: Row,
        unsaved: &HashSet<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        let selected = self.picked.contains(&row.path)
            || self
                .data()
                .is_some_and(|d| d.selected.as_ref() == Some(&row.path));
        let cut = self
            .tab
            .as_ref()
            .zip(self.clip.as_ref())
            .is_some_and(|(tab, clip)| clip.is_cut(&tab.id, &row.path));
        let edited = !row.is_dir && unsaved.contains(&row.path.replace('\\', "/"));
        let dim = row.name.starts_with('.');
        let color = if dim { p.subtle } else { p.fg };
        let panel = cx.entity().downgrade();
        let menu_row = row.clone();
        let click_row = row.clone();
        let middle_row = row.clone();
        let hover_row = row.clone();
        let into = self.drop_dir(&row);
        let drag = self.drag_of(&row.path);
        let chevron = if row.open {
            "chevron-down"
        } else {
            "chevron-right"
        };
        div()
            .id(ElementId::Name(SharedString::from(row.path.clone())))
            .debug_selector({
                let path = row.path.clone();
                move || format!("row-{path}")
            })
            .h(sz(ROW_H))
            .w_full()
            .pl(sz(4.0 + 13.0 * row.depth as f32))
            .pr(sz(8.0))
            .flex()
            .items_center()
            .gap(sz(6.0))
            .rounded(sz(theme::RADIUS_XS))
            .cursor_pointer()
            .when(selected, |s| s.bg(p.surface))
            .hover(|s| s.bg(p.hover))
            .when(cut, super::clipboard::faded)
            .when_some(drag, |s, drag| {
                s.on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
            })
            .drag_over::<FileDrag>({
                let panel = cx.entity().downgrade();
                let (into, is_dir) = (into.clone(), row.is_dir);
                move |style, drag, _, cx| {
                    let takes = panel
                        .upgrade()
                        .is_some_and(|p| p.read(cx).can_take(drag, &into));
                    if takes && is_dir {
                        style.bg(p.border_strong)
                    } else {
                        style
                    }
                }
            })
            .on_drop(cx.listener(move |this, drag: &FileDrag, window, cx| {
                this.drop_files(drag, into.clone(), window, cx)
            }))
            .when(row.is_dir, |s| {
                s.on_drag_move(
                    cx.listener(move |this, event: &DragMoveEvent<FileDrag>, _, cx| {
                        this.hover_folder(event, &hover_row, cx)
                    }),
                )
            })
            .child(
                div()
                    .w(sz(11.0))
                    .flex_none()
                    .when(row.is_dir, |s| s.child(icon(chevron, 11.0, p.subtle))),
            )
            .child(file_image(&row.name, row.is_dir, row.open, 14.0).when(dim, |s| s.opacity(0.55)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(color)
                    .child(row.name.clone()),
            )
            .when(edited, |s| {
                s.child(div().size(sz(6.0)).flex_none().rounded_full().bg(p.fg))
            })
            .on_click(
                cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                    window.focus(&this.tree_focus, cx);
                    let mods = event.modifiers();
                    this.click_row(&click_row, event.click_count(), mods, window, cx);
                }),
            )
            // a middle click opens a file, as a plain click does
            .when(!row.is_dir, |s| {
                s.on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, _: &gpui::MouseDownEvent, window, cx| {
                        window.focus(&this.tree_focus, cx);
                        this.click_row(&middle_row, 1, Default::default(), window, cx);
                    }),
                )
            })
            .context_menu(move |menu, _, cx| {
                let paste = panel.upgrade().is_some_and(|p| p.read(cx).can_paste());
                row_menu(menu, panel.clone(), menu_row.clone(), paste, cx)
            })
            .into_any_element()
    }

    fn name_row(&mut self, depth: usize, is_dir: bool, cx: &mut Context<Self>) -> AnyElement {
        div()
            .on_action(
                cx.listener(|this, _: &gpui_component::input::Escape, window, cx| {
                    this.notice = None;
                    this.end_edit(window, cx);
                }),
            )
            .h(sz(ROW_H))
            .w_full()
            .pl(sz(21.0 + 13.0 * depth as f32))
            .flex()
            .items_center()
            .gap(sz(6.0))
            .child(file_image("", is_dir, false, 14.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&self.name).h(sz(22.0))),
            )
            .into_any_element()
    }

    fn click_row(
        &mut self,
        row: &Row,
        clicks: usize,
        mods: gpui::Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = row.path.clone();
        if mods.shift {
            let shown = self.shown_paths(cx);
            let anchor = self.anchor.clone().unwrap_or_else(|| path.clone());
            let find = |p: &str| shown.iter().position(|s| s == p);
            if let (Some(a), Some(b)) = (find(&anchor), find(&path)) {
                self.picked = shown[a.min(b)..=a.max(b)].iter().cloned().collect();
            }
        } else if mods.secondary(cx) {
            // the row that was selected alone is part of what is being picked
            if self.picked.is_empty() {
                self.picked
                    .extend(self.data().and_then(|d| d.selected.clone()));
            }
            if !self.picked.remove(&path) {
                self.picked.insert(path.clone());
            }
        } else {
            self.picked.clear();
            self.anchor = Some(path.clone());
        }
        if let Some(data) = self.data_mut() {
            data.selected = Some(path.clone());
        }
        if mods.shift || mods.secondary(cx) {
            // picking does not open anything
        } else if row.is_dir {
            self.toggle_dir(path, cx);
        } else if mods.alt {
            self.insert_path(&path, cx);
        } else if clicks == 1 {
            self.open_file(&path, window, cx);
            // the keys that follow are for the tree (arrows, F2, ⌘C); a double click goes into the file
            let tree = self.tree_focus.clone();
            window.defer(cx, move |window, cx| window.focus(&tree, cx));
        }
        cx.notify();
    }

    pub(super) fn toggle_dir(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(data) = self.data_mut() else {
            return;
        };
        if !data.expanded.remove(&path) {
            data.expanded.insert(path);
        }
        self.reload_tree(cx);
    }

    pub(super) fn open_file(&mut self, rel: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_tab(rel.to_string(), FileMode::File, None, false, window, cx);
    }

    /// Opens a tab in the store. `rev` shows the file as that commit changed it.
    pub(super) fn open_tab(
        &mut self,
        path: String,
        mode: FileMode,
        rev: Option<String>,
        preview: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session_id) = self.tab.as_ref().map(|t| t.id.clone()) else {
            return;
        };
        let file = OpenFile {
            session_id,
            rel: rev
                .as_ref()
                .map_or_else(|| path.clone(), |r| format!("{r}:{path}")),
            mode,
            path: rev.is_some().then_some(path),
            rev,
            preview,
        };
        let key = crate::layout::file_key(&file.session_id, &file.rel);
        self.store.update(cx, |s, cx| {
            s.open_file(file, window, cx);
            if !preview {
                s.layout.keep(&key);
                cx.notify();
            }
        });
    }

    pub(super) fn start_edit(&mut self, edit: Edit, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tab.clone() else {
            return;
        };
        let text = match &edit {
            Edit::Rename(path) => path.rsplit(tab.sep).next().unwrap_or(path).to_string(),
            Edit::Create { parent, .. } => {
                if !parent.is_empty() {
                    if let Some(data) = self.data_mut() {
                        data.expanded.insert(parent.clone());
                    }
                    self.load_dir(parent.clone(), cx);
                }
                String::new()
            }
        };
        self.filter.update(cx, |i, cx| i.set_value("", window, cx));
        self.edit = Some(edit);
        self.name.update(cx, |input, cx| {
            input.set_value(text, window, cx);
        });
        // the menu that started this takes the focus back as it closes
        let name = self.name.clone();
        window.defer(cx, move |window, cx| {
            name.update(cx, |input, cx| input.focus(window, cx));
        });
        cx.notify();
    }

    pub(super) fn commit_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.name.read(cx).value().trim().to_string();
        let Some(tab) = self.tab.clone() else {
            return;
        };
        let (from, parent, is_dir) = match &self.edit {
            None => return,
            Some(Edit::Rename(from)) => (
                Some(from.clone()),
                files::parent_of(from, tab.sep).to_string(),
                false,
            ),
            Some(Edit::Create { parent, is_dir }) => (None, parent.clone(), *is_dir),
        };
        cx.notify();
        if typed.is_empty() {
            self.edit = None;
            return;
        }
        if typed == "." || typed == ".." || typed.contains(['/', '\\']) {
            return self.invalid_name(cx);
        }
        let to = files::join(&parent, &typed, tab.sep);
        if from.as_ref() == Some(&to) {
            self.end_edit(window, cx);
            return;
        }
        let (channel, payload) = match &from {
            Some(from) => (
                "fs:rename",
                json!({ "sessionId": tab.id, "from": from, "to": to }),
            ),
            None => {
                let kind = if is_dir { "dir" } else { "file" };
                (
                    "fs:create",
                    json!({ "sessionId": tab.id, "rel": to, "kind": kind }),
                )
            }
        };
        let asked = self.store.read(cx).backend.call(channel, payload);
        cx.spawn_in(window, async move |this, cx| {
            let done = asked.await.ok().and_then(Result::ok);
            let _ = this.update_in(cx, |this, window, cx| {
                cx.notify();
                if !done.as_ref().is_some_and(|d| d["ok"] == true) {
                    // the field stays, so the name can be put right
                    let exists = done.is_some_and(|d| d["error"] == "exists");
                    let key = if exists {
                        "files.exists"
                    } else {
                        "files.opFailed"
                    };
                    this.notice = Some(t(cx, key));
                    return;
                }
                this.notice = None;
                this.end_edit(window, cx);
                if let Some(from) = &from {
                    this.follow_move(&tab.id, from, &to, window, cx);
                }
                this.picked.clear();
                this.anchor = Some(to.clone());
                if let Some(data) = this.data_mut() {
                    data.selected = Some(to.clone());
                }
                this.load_dir(parent, cx);
                if from.is_none() && !is_dir {
                    this.open_file(&to, window, cx);
                }
            });
        })
        .detach();
    }

    /// The name field is gone and the keyboard is back on the tree.
    fn end_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.edit = None;
        window.focus(&self.tree_focus, cx);
        cx.notify();
    }

    fn collapse_all(&mut self, cx: &mut Context<Self>) {
        if let Some(data) = self.data_mut() {
            data.expanded.retain(String::is_empty);
        }
        self.reload_tree(cx);
        cx.notify();
    }

    /// Types the path at the terminal's cursor, quoted when it needs to be.
    fn insert_path(&mut self, rel: &str, cx: &mut Context<Self>) {
        let Some(tab) = &self.tab else {
            return;
        };
        // an agent reads "@path" as a reference to the file
        let agent = self
            .store
            .read(cx)
            .tabs
            .iter()
            .find(|t| t.info.id == tab.id && t.info.agent_in_tab().is_some())
            .map(|t| t.view.clone());
        if let Some(view) = agent {
            let special = |c: char| c.is_whitespace() || "\"'`$()&;|<>".contains(c);
            let text = if rel.contains(special) {
                format!("@\"{}\" ", rel.replace('"', "\\\""))
            } else {
                format!("@{rel} ")
            };
            view.update(cx, |view, cx| view.paste_now(&text, cx));
            return;
        }
        let text = if rel.contains([' ', '(', ')', '\'']) {
            format!("\"{rel}\" ")
        } else {
            format!("{rel} ")
        };
        self.store
            .read(cx)
            .backend
            .send("session:write", json!({ "id": tab.id, "data": text }));
    }

    fn copy_path(&mut self, rel: &str, absolute: bool, cx: &mut Context<Self>) {
        let Some(tab) = &self.tab else {
            return;
        };
        let text = if absolute {
            files::join(tab.cwd.trim_end_matches(tab.sep), rel, tab.sep)
        } else {
            rel.to_string()
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }
}

/// A menu entry that acts on the panel.
fn item(
    label: &'static str,
    panel: &WeakEntity<SidePanel>,
    cx: &gpui::App,
    act: impl Fn(&mut SidePanel, &mut Window, &mut Context<SidePanel>) + 'static,
) -> PopupMenuItem {
    let panel = panel.clone();
    PopupMenuItem::new(t(cx, label)).on_click(move |_, window, cx| {
        let _ = panel.update(cx, |this, cx| act(this, window, cx));
    })
}

fn create_items(
    menu: PopupMenu,
    panel: &WeakEntity<SidePanel>,
    parent: String,
    cx: &gpui::App,
) -> PopupMenu {
    let in_file = parent.clone();
    menu.item(item("files.newFile", panel, cx, move |this, window, cx| {
        let edit = Edit::Create {
            parent: in_file.clone(),
            is_dir: false,
        };
        this.start_edit(edit, window, cx);
    }))
    .item(item(
        "files.newFolder",
        panel,
        cx,
        move |this, window, cx| {
            let edit = Edit::Create {
                parent: parent.clone(),
                is_dir: true,
            };
            this.start_edit(edit, window, cx);
        },
    ))
}

fn root_menu(
    menu: PopupMenu,
    panel: WeakEntity<SidePanel>,
    (can_paste, hidden): (bool, bool),
    cx: &gpui::App,
) -> PopupMenu {
    let mut menu = create_items(menu, &panel, String::new(), cx);
    if can_paste {
        menu = menu.item(item("files.paste", &panel, cx, |this, window, cx| {
            this.paste(String::new(), window, cx)
        }));
    }
    let dotfiles = if hidden {
        "files.showDotfiles"
    } else {
        "files.hideDotfiles"
    };
    menu.separator()
        .item(item(dotfiles, &panel, cx, |this, _, cx| {
            this.hide_dotfiles = !this.hide_dotfiles;
            cx.notify();
        }))
        .item(item("files.refresh", &panel, cx, |this, _, cx| {
            this.refresh(cx)
        }))
        .item(item("files.collapseAll", &panel, cx, |this, _, cx| {
            this.collapse_all(cx)
        }))
}

fn row_menu(
    mut menu: PopupMenu,
    panel: WeakEntity<SidePanel>,
    row: Row,
    can_paste: bool,
    cx: &gpui::App,
) -> PopupMenu {
    if row.is_dir {
        menu = create_items(menu, &panel, row.path.clone(), cx).separator();
    } else {
        let path = row.path.clone();
        menu = menu.item(item("files.open", &panel, cx, move |this, window, cx| {
            this.open_file(&path, window, cx)
        }));
    }
    let (insert, full, rel, reveal) = (
        row.path.clone(),
        row.path.clone(),
        row.path.clone(),
        row.path.clone(),
    );
    let (rename, delete) = (row.path.clone(), row.path.clone());
    let (cut, copy) = (row.path.clone(), row.path.clone());
    let into = row.is_dir.then(|| row.path.clone());
    menu = menu
        .item(item("files.insertPath", &panel, cx, move |this, _, cx| {
            for path in this.acting(&insert) {
                this.insert_path(&path, cx)
            }
        }))
        .item(item("files.copyPath", &panel, cx, move |this, _, cx| {
            this.copy_path(&full, true, cx)
        }))
        .item(item("files.copyRelPath", &panel, cx, move |this, _, cx| {
            this.copy_path(&rel, false, cx)
        }))
        .item(item("files.reveal", &panel, cx, move |this, _, cx| {
            if let Some(tab) = &this.tab {
                this.store
                    .read(cx)
                    .backend
                    .send("fs:reveal", json!({ "sessionId": tab.id, "rel": reveal }));
            }
        }))
        .separator()
        .item(item("files.cut", &panel, cx, move |this, _, cx| {
            this.keep_clip(&cut, true, cx)
        }))
        .item(item("files.copy", &panel, cx, move |this, _, cx| {
            this.keep_clip(&copy, false, cx)
        }));
    if let Some(into) = into.filter(|_| can_paste) {
        menu = menu.item(item("files.paste", &panel, cx, move |this, window, cx| {
            this.paste(into.clone(), window, cx)
        }));
    }
    menu.separator()
        .item(item("files.rename", &panel, cx, move |this, window, cx| {
            this.start_edit(Edit::Rename(rename.clone()), window, cx)
        }))
        .item(item("files.delete", &panel, cx, move |this, window, cx| {
            let paths = this.acting(&delete);
            this.delete_picked(paths, window, cx)
        }))
}
