//! Picking several rows of the file tree and cutting, copying, pasting and deleting them.
use super::super::files;
use super::super::theme::sz;
use super::SidePanel;
use crate::i18n::{t, tf};
use crate::layout::{FileMode, OpenFile, TabRef};
use gpui::{prelude::*, Context, KeyDownEvent, PromptLevel, Window};
use serde::Deserialize;
use serde_json::json;

/// What was cut or copied, until it is pasted.
pub(super) struct Clip {
    session: String,
    paths: Vec<String>,
    cut: bool,
}

#[derive(Deserialize)]
struct Done {
    from: String,
    #[serde(default)]
    to: Option<String>,
}

#[derive(Deserialize)]
struct Transferred {
    #[serde(default)]
    results: Vec<Done>,
}

impl SidePanel {
    /// What a menu or a key acts on: the picked rows when `path` is one of them, else just `path`. A row inside a
    /// picked folder goes with the folder.
    pub(super) fn acting(&self, path: &str) -> Vec<String> {
        let sep = self.tab.as_ref().map_or('/', |t| t.sep);
        if !self.picked.contains(path) {
            return vec![path.to_string()];
        }
        let mut out: Vec<String> = self
            .picked
            .iter()
            .filter(|p| {
                !self
                    .picked
                    .iter()
                    .any(|o| o != *p && files::is_under(p, o, sep))
            })
            .cloned()
            .collect();
        out.sort();
        out
    }

    pub(super) fn keep_clip(&mut self, path: &str, cut: bool, cx: &mut Context<Self>) {
        let Some(tab) = &self.tab else {
            return;
        };
        self.clip = Some(Clip {
            session: tab.id.clone(),
            paths: self.acting(path),
            cut,
        });
        cx.notify();
    }

    pub(super) fn can_paste(&self) -> bool {
        match (&self.clip, &self.tab) {
            (Some(clip), Some(tab)) => clip.session == tab.id,
            _ => false,
        }
    }

    /// Puts what was cut or copied into the folder `into` (the root when empty).
    pub(super) fn paste(&mut self, into: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_paste() {
            return;
        }
        let (Some(clip), Some(tab)) = (self.clip.take(), self.tab.clone()) else {
            return;
        };
        let channel = if clip.cut { "fs:move" } else { "fs:copy" };
        let payload = json!({ "sessionId": tab.id, "from": clip.paths, "toDir": into });
        if !clip.cut {
            // a copy can be pasted again
            self.clip = Some(Clip {
                paths: clip.paths.clone(),
                session: clip.session,
                cut: false,
            });
        }
        let asked = self.store.read(cx).backend.call(channel, payload);
        let moving = clip.cut;
        cx.spawn_in(window, async move |this, cx| {
            let answer = asked
                .await
                .ok()
                .and_then(Result::ok)
                .and_then(|v| serde_json::from_value::<Transferred>(v).ok());
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(answer) = answer else {
                    this.notice = Some(t(cx, "files.opFailed"));
                    cx.notify();
                    return;
                };
                let mut failed = 0;
                for done in answer.results {
                    match done.to {
                        Some(to) if moving => {
                            this.follow_move(&tab.id, &done.from, &to, window, cx)
                        }
                        Some(_) => {}
                        None => failed += 1,
                    }
                }
                if failed > 0 {
                    let count = failed.to_string();
                    this.notice = Some(tf(cx, "files.partialFailed", &[("count", &count)]));
                }
                this.picked.clear();
                this.reload_tree(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Open tabs of a file that was renamed or moved follow it. One with unsaved edits stays as it is, so that
    /// nothing typed is lost.
    pub(super) fn follow_move(
        &mut self,
        session: &str,
        old: &str,
        new: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sep = self.tab.as_ref().map_or('/', |t| t.sep);
        self.store.update(cx, |s, cx| {
            let moved: Vec<(String, String)> = s
                .layout
                .tabs
                .values()
                .filter_map(|tab| match tab {
                    TabRef::File(f)
                        if f.session_id == session
                            && f.rev.is_none()
                            && f.mode == FileMode::File
                            && files::is_under(f.file_path(), old, sep) =>
                    {
                        let next = format!("{new}{}", &f.file_path()[old.len()..]);
                        Some((f.key.clone(), next))
                    }
                    _ => None,
                })
                .collect();
            for (key, rel) in moved {
                if s.files.get(&key).is_some_and(|f| f.read(cx).is_dirty()) {
                    continue;
                }
                s.open_file(
                    OpenFile {
                        session_id: session.to_string(),
                        rel,
                        mode: FileMode::File,
                        path: None,
                        rev: None,
                        preview: false,
                    },
                    window,
                    cx,
                );
                s.close_key(&key, window, cx);
            }
        });
    }

    pub(super) fn delete_picked(
        &mut self,
        paths: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tab.clone() else {
            return;
        };
        let title = match &paths[..] {
            [] => return,
            [one] => tf(
                cx,
                "files.deleteTitle",
                &[("name", one.rsplit(tab.sep).next().unwrap_or(one))],
            ),
            many => tf(
                cx,
                "files.deleteMany",
                &[("count", &many.len().to_string())],
            ),
        };
        let answer = window.prompt(
            PromptLevel::Warning,
            &title,
            Some(&t(cx, "files.deleteTrash")),
            &[
                gpui::PromptButton::ok(t(cx, "files.delete")),
                gpui::PromptButton::cancel(t(cx, "common.cancel")),
            ],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                for path in paths {
                    let parent = files::parent_of(&path, tab.sep).to_string();
                    if let Some(data) = this.data_mut() {
                        data.expanded
                            .retain(|d| !files::is_under(d, &path, tab.sep));
                    }
                    let payload = json!({ "sessionId": tab.id, "rel": path });
                    this.file_action("fs:delete", payload, parent, cx);
                }
                this.picked.clear();
            });
        })
        .detach();
    }

    /// F2 renames, Delete (⌘⌫) deletes, ⌘X ⌘C ⌘V cut, copy and paste, ⌘A picks everything shown.
    pub(super) fn tree_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.edit.is_some() {
            return;
        }
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        let primary = if cfg!(target_os = "macos") {
            mods.platform
        } else {
            mods.control
        };
        let selected = self.data().and_then(|d| d.selected.clone());
        match (key, primary, selected) {
            ("f2", _, Some(path)) => self.start_edit(super::Edit::Rename(path), window, cx),
            ("delete", _, Some(path)) | ("backspace", true, Some(path)) => {
                let paths = self.acting(&path);
                self.delete_picked(paths, window, cx);
            }
            ("x", true, Some(path)) => self.keep_clip(&path, true, cx),
            ("c", true, Some(path)) => self.keep_clip(&path, false, cx),
            ("v", true, selected) => {
                let into = self.folder_of(selected);
                self.paste(into, window, cx);
            }
            ("a", true, _) => {
                self.picked = self.shown_paths(cx).into_iter().collect();
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    /// The folder a paste or a new file goes to: the selected folder, or the one the selected file is in.
    fn folder_of(&self, selected: Option<String>) -> String {
        let (Some(path), Some(tab), Some(data)) = (selected, &self.tab, self.data()) else {
            return String::new();
        };
        if data.tree.contains_key(&path) || data.expanded.contains(&path) {
            path
        } else {
            files::parent_of(&path, tab.sep).to_string()
        }
    }
}

/// How faint a row that is waiting to be moved is drawn.
pub(super) fn faded<E: Styled>(row: E) -> E {
    row.opacity(0.5).rounded(sz(4.0))
}

impl Clip {
    pub(super) fn is_cut(&self, session: &str, path: &str) -> bool {
        self.cut && self.session == session && self.paths.iter().any(|p| p == path)
    }
}
