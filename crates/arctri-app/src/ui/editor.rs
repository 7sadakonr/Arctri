//! The command bar of a shell at its prompt, with completion and history: `src/renderer/features/editor`.
use super::components::{chip, icon};
use super::theme::{self, palette, sz};
use crate::backend::Backend;
use crate::i18n::t;
use arctri_core::types::SessionInfo;
use gpui::{
    deferred, div, prelude::*, Context, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent,
    MouseButton, ScrollHandle, SharedString, Subscription, TextRun, Window,
};
use gpui_component::input::{
    Backspace, Copy, Enter, Escape, IndentInline, InputEvent, MoveDown, MoveEnd, MoveRight,
    MoveToEnd, MoveToStart, MoveUp, Textarea, TextareaState,
};
use gpui_component::Sizable;
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

const TEXT: f32 = 13.0;

pub enum EditorEvent {
    /// Move the block selection up (-1) or down (1).
    Step(isize),
    /// Open or fold the selected block.
    Toggle,
    Clear,
    Submitted,
    /// Copy with nothing selected in the line: the selection in the blocks is meant.
    Copy,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Item {
    label: String,
    insert_text: String,
    /// UTF-16 range of the line.
    replace: [usize; 2],
    kind: String,
    detail: Option<String>,
}

#[derive(Default)]
struct History {
    list: Vec<String>,
    /// The entry shown; `None` is what was typed.
    index: Option<usize>,
    draft: String,
    loaded: bool,
}

pub struct CommandEditor {
    id: String,
    backend: Backend,
    state: Entity<TextareaState>,
    cwd: SharedString,
    branch: Option<SharedString>,
    items: Vec<Item>,
    selected: Option<usize>,
    /// The whole line history predicts.
    ghost: String,
    history: History,
    /// Counts the lines typed: an answer for an older one is dropped.
    seq: i64,
    /// The next change of the text is our own and asks for no completion.
    quiet: bool,
    /// Why the last command was not sent.
    notice: Option<&'static str>,
    scroll: ScrollHandle,
    _changes: Subscription,
}

impl EventEmitter<EditorEvent> for CommandEditor {}

impl Focusable for CommandEditor {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.state.read(cx).focus_handle(cx)
    }
}

/// The grey text after the caret: what is left of the predicted line, while the typed text still matches it.
pub fn visible_ghost<'a>(text: &str, full: &'a str, caret_at_end: bool) -> &'a str {
    if full.is_empty() || !caret_at_end || text.contains('\n') || full.len() <= text.len() {
        return "";
    }
    full.strip_prefix(text).unwrap_or("")
}

fn is_thai_mark(c: char) -> bool {
    matches!(c, '\u{e31}' | '\u{e34}'..='\u{e3a}' | '\u{e47}'..='\u{e4e}')
}

/// Backspace after a Thai consonant with its vowel or tone mark takes the mark only, so only the mistake is retyped.
/// Returns the part of the cluster that stays, for the text before the caret.
pub fn thai_keeps(before: &str) -> Option<String> {
    let mut marks: Vec<char> = Vec::new();
    for c in before.chars().rev() {
        if is_thai_mark(c) {
            marks.push(c);
            continue;
        }
        if marks.is_empty() || !('\u{e01}'..='\u{e46}').contains(&c) {
            return None;
        }
        // all but the mark typed last
        let mut keeps = String::from(c);
        keeps.extend(marks.iter().skip(1).rev());
        return Some(keeps);
    }
    None
}

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// The byte offset of a UTF-16 offset.
fn byte_at(s: &str, utf16: usize) -> usize {
    let mut seen = 0;
    for (at, c) in s.char_indices() {
        if seen >= utf16 {
            return at;
        }
        seen += c.len_utf16();
    }
    s.len()
}

/// The line with `item` accepted: what stands before the caret and after it.
fn apply(line: &str, insert: &str, replace: [usize; 2]) -> (String, String) {
    let (start, end) = (byte_at(line, replace[0]), byte_at(line, replace[1]));
    (
        format!("{}{insert}", &line[..start]),
        line[end.max(start)..].to_string(),
    )
}

impl CommandEditor {
    pub fn new(id: String, backend: Backend, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 8)
                .submit_on_enter(true)
        });
        let changes = cx.subscribe_in(&state, window, |editor, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                editor.changed(cx);
            }
        });
        Self {
            id,
            backend,
            state,
            cwd: SharedString::default(),
            branch: None,
            items: Vec::new(),
            selected: None,
            ghost: String::new(),
            history: History::default(),
            seq: 0,
            quiet: false,
            notice: None,
            scroll: ScrollHandle::new(),
            _changes: changes,
        }
    }

    pub fn set_info(&mut self, info: &SessionInfo, cx: &mut Context<Self>) {
        let path = info.cwd.as_ref().map_or("", |c| c.path());
        let trimmed = path.trim_end_matches(['/', '\\']);
        let leaf = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
        self.cwd = if leaf.is_empty() { path } else { leaf }.to_string().into();
        self.branch = info.git_branch.clone().map(Into::into);
        cx.notify();
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus_handle(cx).is_focused(window) {
            self.state.update(cx, |state, cx| state.focus(window, cx));
        }
    }

    /// Types `text` at the caret.
    pub fn insert(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = text.to_string();
        self.state.update(cx, |state, cx| {
            state.insert(text, window, cx);
            state.focus(window, cx);
        });
    }

    fn text(&self, cx: &gpui::App) -> String {
        self.state.read(cx).value().to_string()
    }

    /// Replaces the line, leaving the caret between the two parts.
    fn set_text(&mut self, before: &str, after: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.quiet = !before.is_empty();
        let (before, after) = (before.to_string(), after.to_string());
        self.state.update(cx, |state, cx| {
            // a new value leaves the caret at the start, so what goes before it is typed in
            state.set_value(after, window, cx);
            if !before.is_empty() {
                state.insert(before, window, cx);
            }
        });
    }

    fn dismiss(&mut self) {
        self.seq += 1;
        self.items.clear();
        self.selected = None;
        self.ghost.clear();
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.quiet) {
            return;
        }
        self.history.index = None;
        self.notice = None;
        self.query(cx);
    }

    fn query(&mut self, cx: &mut Context<Self>) {
        self.seq += 1;
        let line = self.text(cx);
        if line.trim().is_empty() {
            self.dismiss();
            cx.notify();
            return;
        }
        let seq = self.seq;
        let cursor = utf16_len(&line[..self.state.read(cx).cursor().min(line.len())]);
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(30))
                .await;
            let Ok(Some(answer)) = this.update(cx, |editor, _| {
                (editor.seq == seq).then(|| {
                    editor.backend.call(
                        "completion:query",
                        json!({ "requestId": seq, "sessionId": editor.id, "line": line, "cursor": cursor }),
                    )
                })
            }) else {
                return;
            };
            let Ok(Ok(found)) = answer.await else {
                return;
            };
            let _ = this.update(cx, |editor, cx| {
                // a newer keystroke superseded this request
                if editor.seq != seq {
                    return;
                }
                editor.answer(&line, cursor, found);
                cx.notify();
            });
        })
        .detach();
    }

    fn answer(&mut self, line: &str, cursor: usize, found: Value) {
        // keep the highlighted row when it is still offered, so the list does not jump back while typing
        let keep = self
            .selected
            .and_then(|i| self.items.get(i))
            .map(|i| i.insert_text.clone());
        self.items = serde_json::from_value(found["items"].clone()).unwrap_or_default();
        self.selected = keep.and_then(|k| self.items.iter().position(|i| i.insert_text == k));
        self.ghost = found["ghost"]
            .as_str()
            .filter(|g| cursor == utf16_len(line) && !line.contains('\n') && g.starts_with(line))
            .unwrap_or_default()
            .to_string();
    }

    fn accept(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.items.get(ix).cloned() else {
            return;
        };
        let (before, after) = apply(&self.text(cx), &item.insert_text, item.replace);
        self.dismiss();
        self.set_text(&before, &after, window, cx);
        // paths keep suggesting inside the folder that was just completed
        if item.kind == "dir" {
            cx.defer_in(window, |editor, _, cx| editor.query(cx));
        }
        cx.notify();
    }

    fn take_ghost(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let text = self.text(cx);
        let at_end = self.state.read(cx).cursor() == text.len();
        if visible_ghost(&text, &self.ghost, at_end).is_empty() {
            return false;
        }
        let full = std::mem::take(&mut self.ghost);
        self.set_text(&full, "", window, cx);
        cx.defer_in(window, |editor, _, cx| editor.query(cx));
        true
    }

    /// Submits `command`; `clear` empties the line once the shell has it.
    pub fn send(
        &mut self,
        command: String,
        clear: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // a completion still on its way belongs to the line being sent: it must not open over the empty input
        self.dismiss();
        let answer = self.backend.call(
            "session:submit",
            json!({ "id": self.id, "command": command }),
        );
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let _ = this.update_in(cx, |editor, window, cx| {
                let result = match answer {
                    Ok(Ok(value)) if value["ok"] == true => Ok(()),
                    Ok(Ok(value)) if value["reason"] == "not-at-prompt" => Err("editor.notReady"),
                    _ => Err("editor.sendFailed"),
                };
                match result {
                    Ok(()) => {
                        editor.notice = None;
                        editor.history = History::default();
                        if clear {
                            editor.set_text("", "", window, cx);
                        }
                        cx.emit(EditorEvent::Submitted);
                    }
                    Err(key) => editor.notice = Some(key),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let command = self.text(cx).trim_end().to_string();
        if command.trim().is_empty() {
            cx.emit(EditorEvent::Toggle);
        } else {
            self.send(command, true, window, cx);
        }
    }

    fn walk_history(&mut self, older: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.history.loaded {
            let answer = self.backend.call(
                "history:search",
                json!({ "sessionId": self.id, "prefix": "", "limit": 200 }),
            );
            cx.spawn_in(window, async move |this, cx| {
                let Ok(Ok(rows)) = answer.await else {
                    return;
                };
                let _ = this.update_in(cx, |editor, window, cx| {
                    editor.history.list = rows
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|r| r["command"].as_str().map(str::to_string))
                        .collect();
                    editor.history.loaded = true;
                    editor.walk_history(older, window, cx);
                });
            })
            .detach();
            return;
        }
        let at = self.history.index;
        let next = if older {
            if at.is_none() {
                self.history.draft = self.text(cx);
            }
            let last = self.history.list.len().checked_sub(1);
            match (at, last) {
                (_, None) => return,
                (None, _) => Some(0),
                (Some(i), Some(last)) if i < last => Some(i + 1),
                _ => return,
            }
        } else {
            match at {
                None => return,
                Some(i) => i.checked_sub(1),
            }
        };
        let text = match next {
            Some(i) => self.history.list[i].clone(),
            None => self.history.draft.clone(),
        };
        self.dismiss();
        self.history.index = next;
        self.set_text(&text, "", window, cx);
        cx.notify();
    }

    fn move_selection(&mut self, step: isize) {
        let len = self.items.len() as isize;
        let next = match self.selected {
            None if step < 0 => len - 1,
            None => 0,
            Some(i) => (i as isize + step).rem_euclid(len),
        };
        self.selected = Some(next as usize);
        self.scroll.scroll_to_item(next as usize);
    }

    fn popup(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let rows = self.items.iter().enumerate().map(|(i, item)| {
            let chosen = self.selected == Some(i);
            div()
                .id(("suggestion", i))
                .h(sz(28.0))
                .flex_none()
                .px(sz(10.0))
                .flex()
                .items_center()
                .gap(sz(16.0))
                .rounded(sz(theme::RADIUS_SM))
                .cursor_pointer()
                .when(chosen, |s| s.bg(p.hover))
                .hover(|s| s.bg(p.hover))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(theme::FONT_MONO)
                        .text_size(sz(12.5))
                        .text_color(if chosen { p.fg } else { p.muted })
                        .child(SharedString::from(item.label.clone())),
                )
                .children(item.detail.clone().map(|d| {
                    div()
                        .max_w(sz(160.0))
                        .truncate()
                        .text_size(sz(10.5))
                        .text_color(p.subtle)
                        .child(SharedString::from(d))
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |editor, _, window, cx| {
                        cx.stop_propagation();
                        window.prevent_default();
                        editor.accept(i, window, cx);
                    }),
                )
        });
        deferred(
            div()
                .id("suggestions")
                .occlude()
                .absolute()
                .bottom_full()
                .left(sz(10.0))
                .mb(sz(2.0))
                .w(sz(400.0))
                .max_w_full()
                .max_h(sz(240.0))
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .flex()
                .flex_col()
                .p(sz(4.0))
                .rounded(sz(theme::RADIUS_MD))
                .border_1()
                .border_color(p.border_strong)
                .bg(p.surface)
                .shadow_lg()
                .children(rows),
        )
    }
}

impl Render for CommandEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let text = self.text(cx);
        let at_end = self.state.read(cx).cursor() == text.len();
        let ghost = visible_ghost(&text, &self.ghost, at_end).to_string();
        // where the typed text ends, so the prediction follows it
        let size = sz(TEXT).to_pixels(window.rem_size());
        let width = (!ghost.is_empty()).then(|| {
            let run = TextRun {
                len: text.len(),
                font: gpui::font(theme::FONT_MONO),
                color: p.fg,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            window
                .text_system()
                .shape_line(text.clone().into(), size, &[run], None)
                .width
        });
        let label = |s: SharedString| div().flex_none().text_color(p.muted).child(s);
        div()
            .relative()
            .flex_none()
            .mx(sz(10.0))
            .mb(sz(10.0))
            .capture_action(cx.listener(|editor, action: &Enter, window, cx| {
                if action.shift {
                    return; // a new line
                }
                cx.stop_propagation();
                match editor.selected {
                    Some(i) if i < editor.items.len() => editor.accept(i, window, cx),
                    _ => editor.submit(window, cx),
                }
            }))
            .capture_action(cx.listener(|editor, _: &IndentInline, window, cx| {
                cx.stop_propagation();
                if !editor.items.is_empty() {
                    editor.accept(editor.selected.unwrap_or(0), window, cx);
                } else {
                    editor.take_ghost(window, cx);
                }
            }))
            .capture_action(cx.listener(|editor, _: &Escape, _, cx| {
                if !editor.items.is_empty() || !editor.ghost.is_empty() {
                    cx.stop_propagation();
                    editor.dismiss();
                    cx.notify();
                }
            }))
            .capture_action(cx.listener(|editor, _: &MoveUp, window, cx| {
                if !editor.items.is_empty() {
                    editor.move_selection(-1);
                } else {
                    let text = editor.text(cx);
                    let caret = editor.state.read(cx).cursor().min(text.len());
                    if text[..caret].contains('\n') {
                        return;
                    }
                    editor.walk_history(true, window, cx);
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .capture_action(cx.listener(|editor, _: &MoveDown, window, cx| {
                if !editor.items.is_empty() {
                    editor.move_selection(1);
                } else {
                    let text = editor.text(cx);
                    let caret = editor.state.read(cx).cursor().min(text.len());
                    if text[caret..].contains('\n') {
                        return;
                    }
                    editor.walk_history(false, window, cx);
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .capture_action(cx.listener(|editor, _: &MoveRight, window, cx| {
                if editor.take_ghost(window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|editor, _: &MoveEnd, window, cx| {
                if editor.take_ghost(window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|editor, _: &Backspace, window, cx| {
                let text = editor.text(cx);
                let caret = editor.state.read(cx).cursor().min(text.len());
                // the input deletes the whole cluster; what should stay is typed back
                if let Some(keeps) = thai_keeps(&text[..caret]) {
                    cx.defer_in(window, move |editor, window, cx| {
                        editor
                            .state
                            .update(cx, |state, cx| state.insert(keeps, window, cx));
                    });
                }
            }))
            .capture_action(cx.listener(|editor, _: &Copy, _, cx| {
                if editor.state.read(cx).selected_range().is_empty() {
                    cx.stop_propagation();
                    cx.emit(EditorEvent::Copy);
                }
            }))
            // Cmd+Up and Cmd+Down (Ctrl elsewhere) walk the blocks
            .capture_action(cx.listener(|_, _: &MoveToStart, _, cx| {
                cx.stop_propagation();
                cx.emit(EditorEvent::Step(-1));
            }))
            .capture_action(cx.listener(|_, _: &MoveToEnd, _, cx| {
                cx.stop_propagation();
                cx.emit(EditorEvent::Step(1));
            }))
            .capture_key_down(cx.listener(|editor, e: &KeyDownEvent, window, cx| {
                let k = &e.keystroke;
                if !k.modifiers.control || k.modifiers.shift || k.modifiers.platform {
                    return;
                }
                match k.key.as_str() {
                    "c" if editor.state.read(cx).selected_range().is_empty() => {
                        editor.dismiss();
                        editor.set_text("", "", window, cx);
                    }
                    "l" => cx.emit(EditorEvent::Clear),
                    _ => return,
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .when(!self.items.is_empty(), |s| s.child(self.popup(cx)))
            .children(self.notice.map(|key| {
                div()
                    .px(sz(4.0))
                    .pb(sz(4.0))
                    .text_size(sz(11.5))
                    .text_color(p.warn)
                    .child(t(cx, key))
            }))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(sz(8.0))
                    .px(sz(12.0))
                    .py(sz(9.0))
                    .rounded(sz(theme::RADIUS_MD))
                    .border_1()
                    .border_color(p.border_strong)
                    .bg(p.surface)
                    .font_family(theme::FONT_MONO)
                    .text_size(sz(TEXT))
                    .line_height(sz(20.0))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|editor, _, window, cx| editor.focus(window, cx)),
                    )
                    .child(label(self.cwd.clone()))
                    .children(self.branch.clone().map(|branch| {
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(sz(4.0))
                            .child(icon("git-branch", 12.0, p.subtle))
                            .child(
                                div()
                                    .max_w(sz(220.0))
                                    .truncate()
                                    .text_color(p.subtle)
                                    .child(branch),
                            )
                    }))
                    .child(div().flex_none().child("❯"))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w(sz(96.0))
                            // the input insets its text by 4px of its own
                            .ml(gpui::px(-4.0))
                            .child(
                                Textarea::new(&self.state)
                                    .appearance(false)
                                    .xsmall()
                                    .aria_label(t(cx, "editor.label"))
                                    .p_0()
                                    .font_family(theme::FONT_MONO)
                                    .text_size(sz(TEXT))
                                    .line_height(sz(20.0)),
                            )
                            .children(width.map(|width| {
                                div()
                                    .absolute()
                                    .top_0()
                                    .left(width + gpui::px(4.0))
                                    .whitespace_nowrap()
                                    .text_color(p.subtle)
                                    .child(SharedString::from(ghost.clone()))
                            })),
                    )
                    .when(!ghost.is_empty() || !self.items.is_empty(), |s| {
                        s.child(chip("Tab", cx))
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ghost_shrinks_as_the_typed_text_matches_it() {
        assert_eq!(visible_ghost("git", "git status", true), " status");
        assert_eq!(visible_ghost("git s", "git status", true), "tatus");
        assert_eq!(visible_ghost("git status", "git status", true), "");
        assert_eq!(visible_ghost("git x", "git status", true), "");
        assert_eq!(visible_ghost("git", "git status", false), "");
        assert_eq!(visible_ghost("a\nb", "a\nb c", true), "");
        assert_eq!(visible_ghost("git", "", true), "");
    }

    #[test]
    fn backspace_takes_one_thai_mark_at_a_time() {
        assert_eq!(thai_keeps("echo ที่").as_deref(), Some("ที"));
        assert_eq!(thai_keeps("ดี").as_deref(), Some("ด"));
        assert_eq!(thai_keeps("กา"), None);
        assert_eq!(thai_keeps("ก"), None);
        assert_eq!(thai_keeps("abc"), None);
    }

    #[test]
    fn a_completion_replaces_its_utf16_range_and_keeps_the_rest() {
        assert_eq!(
            apply("cd ง sr x", "src/", [5, 7]),
            ("cd ง src/".to_string(), " x".to_string())
        );
    }
}
