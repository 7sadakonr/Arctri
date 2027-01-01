//! A file (or a diff of it) in a tab: text in an editor, Markdown, a picture, a PDF or the changes against git.
pub mod diff;
mod images;
pub mod kind;
mod markdown;
pub mod pdf;
mod render;
mod rich;
pub mod shell;
pub mod watch;

use super::git::{self, Changes};
use crate::backend::Backend;
use crate::i18n::t;
use crate::layout::{FileMode, FileTab, OpenFile};
use crate::store::{CoreEvent, Store};
use base64::Engine as _;
use gpui::{
    actions, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, KeyBinding,
    SharedString, Task, Window,
};
use gpui_component::diff::{DiffFile, DiffMode, DiffState};
use gpui_component::input::{EditorState, InputEvent, Position, Rope};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

actions!(
    viewer,
    [
        Save,
        ToggleMdMode,
        Find,
        Copy,
        PageUp,
        PageDown,
        ZoomIn,
        ZoomOut,
        ZoomReset
    ]
);

pub fn bind_keys(cx: &mut App) {
    let m = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    // bindings want a 'static string; they are made once
    let chord = |key: &str| -> &'static str { format!("{m}-{key}").leak() };
    cx.bind_keys([
        KeyBinding::new(chord("s"), Save, Some("FileView")),
        KeyBinding::new(chord("shift-v"), ToggleMdMode, Some("FileView")),
        KeyBinding::new("escape", gpui_component::input::Escape, Some("FileView")),
        KeyBinding::new(chord("f"), Find, Some("PdfView")),
        KeyBinding::new(chord("c"), Copy, Some("PdfView")),
        KeyBinding::new("pageup", PageUp, Some("PdfView")),
        KeyBinding::new("pagedown", PageDown, Some("PdfView")),
        KeyBinding::new(chord("="), ZoomIn, Some("PdfView")),
        KeyBinding::new(chord("-"), ZoomOut, Some("PdfView")),
        KeyBinding::new(chord("0"), ZoomReset, Some("PdfView")),
    ]);
}

fn tip(text: SharedString) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    move |window, cx| gpui_component::tooltip::Tooltip::new(text.clone()).build(window, cx)
}

pub enum FileEvent {
    /// The unsaved state changed, so the tab has to be drawn again (and a preview tab is now kept).
    Dirty,
}

/// Highlighting and wrapping are left out beyond these, so a huge or minified file cannot freeze the window.
const HIGHLIGHT_BYTES: usize = 1024 * 1024;
const LONG_LINE: usize = 20_000;

#[derive(Clone, Copy, PartialEq)]
enum Shape {
    Text,
    Diff,
    Image,
    Pdf,
}

#[derive(Clone, Copy, PartialEq)]
enum MdMode {
    Preview,
    Split,
    Source,
}

struct Text {
    state: Entity<EditorState>,
    /// What is on disk, as the editor holds it.
    saved: Rope,
    crlf: bool,
    bom: bool,
    /// Not UTF-8: saving would destroy what could not be read.
    read_only: bool,
    long_lines: bool,
    _changes: gpui::Subscription,
}

struct Diffed {
    state: Entity<DiffState>,
    patch: String,
    unchanged: bool,
    added: bool,
}

pub struct FileView {
    store: Entity<Store>,
    pub tab: FileTab,
    pub focus_handle: FocusHandle,
    /// The session's folder when the file was read: the path means something else in another.
    cwd: String,
    text: Option<Text>,
    diff: Option<Diffed>,
    picture: Option<images::Picture>,
    pdf: Option<Entity<pdf::PdfView>>,
    preview: Option<markdown::Preview>,
    /// Why there is nothing to show (a string key).
    problem: Option<&'static str>,
    loading: bool,
    /// Counts the readings: an older answer is dropped.
    reading: u64,
    /// Modification time of what was last read, 0 when unknown.
    mtime: i64,
    dirty: bool,
    saving: bool,
    stale: bool,
    notice: Option<&'static str>,
    md_mode: MdMode,
    wrap: bool,
    side_by_side: bool,
    actual_size: bool,
    outline: bool,
    /// Lines added and deleted against HEAD, when the file differs.
    changes: Option<(u64, u64)>,
    /// The line and column (from 1) to put the cursor on once the text is there.
    jump: Option<(u32, u32)>,
    preview_task: Option<Task<()>>,
    poll_task: Option<Task<()>>,
}

impl EventEmitter<FileEvent> for FileView {}

fn session_cwd(store: &Store, session: &str) -> String {
    store
        .tabs
        .iter()
        .find(|t| t.info.id == session)
        .and_then(|t| t.info.cwd.as_ref())
        .map(|c| c.path().to_string())
        .unwrap_or_default()
}

fn error_key(error: &str) -> &'static str {
    match error {
        "binary" => "viewer.binary",
        "too-large" => "viewer.tooLarge",
        "not-found" => "viewer.notFound",
        _ => "viewer.failed",
    }
}

async fn ask(backend: &Backend, channel: &'static str, payload: Value) -> Value {
    match backend.call(channel, payload).await {
        Ok(Ok(value)) => value,
        _ => json!({ "ok": false }),
    }
}

fn unbase64(value: &Value) -> Option<Vec<u8>> {
    base64::engine::general_purpose::STANDARD
        .decode(value.as_str()?)
        .ok()
}

/// One side of a diff: `Ok(None)` when the file is not there.
async fn side(
    backend: &Backend,
    session: &str,
    path: &str,
    rev: Option<String>,
) -> Result<Option<String>, &'static str> {
    let text = match rev {
        Some(rev) => ask(
            backend,
            "git:revText",
            json!({ "sessionId": session, "rel": path, "rev": rev }),
        )
        .await
        .as_str()
        .map(str::to_string),
        None => {
            let read = ask(
                backend,
                "fs:read",
                json!({ "sessionId": session, "rel": path }),
            )
            .await;
            match read["ok"] == true {
                true => read["text"].as_str().map(str::to_string),
                false if read["error"] == "not-found" => None,
                false => return Err(error_key(read["error"].as_str().unwrap_or_default())),
            }
        }
    };
    match text {
        Some(t) if t.len() > diff::MAX_BYTES => Err("viewer.tooLarge"),
        Some(t) if t.contains('\0') => Err("viewer.binary"),
        other => Ok(other),
    }
}

impl FileView {
    pub fn new(
        store: Entity<Store>,
        tab: FileTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        // the keyboard given to the tab goes on to what takes typing in it
        cx.on_focus(&focus_handle, window, |this, window, cx| {
            this.focus_content(window, cx)
        })
        .detach();
        cx.subscribe_in(&store, window, |this, _, event: &CoreEvent, window, cx| {
            this.on_core(event, window, cx)
        })
        .detach();
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.check_disk(window, cx);
            }
        })
        .detach();
        cx.on_release(|this, cx| this.release(cx)).detach();
        let mut view = Self {
            store,
            tab,
            focus_handle,
            cwd: String::new(),
            text: None,
            diff: None,
            picture: None,
            pdf: None,
            preview: None,
            problem: None,
            loading: false,
            reading: 0,
            mtime: 0,
            dirty: false,
            saving: false,
            stale: false,
            notice: None,
            md_mode: MdMode::Preview,
            wrap: true,
            side_by_side: false,
            actual_size: false,
            outline: false,
            changes: None,
            jump: None,
            preview_task: None,
            poll_task: None,
        };
        // the store is opening this tab: it can only be read once that is done
        view.loading = true;
        cx.defer_in(window, |this, window, cx| this.start(window, cx));
        view
    }

    /// The first reading. A tab brought back after a restart can be here before its shell has said which folder it
    /// is in, and the core refuses to read until then.
    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cwd = session_cwd(self.store.read(cx), &self.tab.session_id);
        if self.cwd.is_empty() {
            return;
        }
        self.load(window, cx);
        self.watch(window, cx);
        self.load_changes(cx);
    }

    /// The same tab was asked for again, perhaps as a diff or at another commit.
    pub fn show(&mut self, tab: FileTab, window: &mut Window, cx: &mut Context<Self>) {
        let same = tab.mode == self.tab.mode && tab.rev == self.tab.rev;
        self.tab = tab;
        if !same {
            cx.defer_in(window, |this, window, cx| this.switched(window, cx));
        }
        cx.notify();
    }

    /// Puts the cursor on a line and column (from 1), as soon as the text has been read.
    pub fn go_to(&mut self, at: (u32, u32), window: &mut Window, cx: &mut Context<Self>) {
        self.jump = Some(at);
        // a line number means the source, not the rendered page
        if kind::is_markdown(self.tab.file_path()) && self.md_mode == MdMode::Preview {
            self.md_mode = MdMode::Source;
        }
        if !self.loading {
            self.apply_jump(window, cx);
        }
        cx.notify();
    }

    fn apply_jump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = &self.text else {
            return;
        };
        let Some((line, column)) = self.jump.take() else {
            return;
        };
        text.state.update(cx, |state, cx| {
            let at = Position::new(line.saturating_sub(1), column.saturating_sub(1));
            state.set_cursor_position(at, window, cx);
        });
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    fn switched(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.problem = None;
        self.notice = None;
        self.outline = false;
        self.load(window, cx);
        self.focus_content(window, cx);
    }

    fn set_mode(&mut self, mode: FileMode, window: &mut Window, cx: &mut Context<Self>) {
        self.tab.mode = mode;
        let key = self.tab.key.clone();
        self.store.update(cx, |s, cx| {
            let found = s.grids_mut().find_map(|g| g.tabs.get_mut(&key));
            if let Some(crate::layout::TabRef::File(tab)) = found {
                tab.mode = mode;
                tab.preview &= mode != FileMode::File;
                cx.notify();
            }
        });
        self.switched(window, cx);
    }

    fn shape(&self) -> Shape {
        let path = self.tab.file_path();
        if self.tab.rev.is_some() {
            Shape::Diff
        } else if kind::image_format(path).is_some() {
            Shape::Image
        } else if kind::is_pdf(path) {
            Shape::Pdf
        } else if self.tab.mode == FileMode::Diff {
            Shape::Diff
        } else {
            Shape::Text
        }
    }

    fn is_markdown(&self) -> bool {
        self.shape() == Shape::Text && kind::is_markdown(self.tab.file_path())
    }

    /// The terminal's folder is not the one the file was read from.
    fn moved(&self, cx: &App) -> bool {
        session_cwd(self.store.read(cx), &self.tab.session_id) != self.cwd
    }

    fn payload(&self) -> Value {
        json!({ "sessionId": self.tab.session_id, "rel": self.tab.file_path() })
    }

    fn backend(&self, cx: &App) -> Backend {
        self.store.read(cx).backend.clone()
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.moved(cx) {
            self.notice = Some("viewer.movedFolder");
            cx.notify();
            return;
        }
        self.reading += 1;
        self.loading = true;
        match self.shape() {
            Shape::Text => self.load_text(window, cx),
            Shape::Diff => self.load_diff(cx),
            Shape::Image => self.load_image(cx),
            Shape::Pdf => self.load_pdf(window, cx),
        }
        cx.notify();
    }

    /// Ends a reading with a message in place of the content.
    fn refuse(&mut self, key: &'static str, cx: &mut Context<Self>) {
        self.loading = false;
        self.problem = Some(key);
        cx.notify();
    }

    fn load_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (backend, payload, reading) = (self.backend(cx), self.payload(), self.reading);
        cx.spawn_in(window, async move |this, cx| {
            let read = ask(&backend, "fs:read", payload).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.reading != reading {
                    return;
                }
                let text = read["text"].as_str().filter(|_| read["ok"] == true);
                let Some(text) = text else {
                    // the editor stays when there is something in it that is not on disk
                    if this.dirty {
                        this.loading = false;
                        this.stale = true;
                        cx.notify();
                    } else {
                        this.drop_text(cx);
                        this.refuse(error_key(read["error"].as_str().unwrap_or_default()), cx);
                    }
                    return;
                };
                this.loading = false;
                this.problem = None;
                if this.dirty {
                    // typed while it was being read
                    this.stale = read["mtimeMs"].as_i64() != Some(this.mtime);
                } else {
                    this.mtime = read["mtimeMs"].as_i64().unwrap_or(0);
                    this.stale = false;
                    this.set_text(text, read["eol"] == "crlf", read["bom"] == true, window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn set_text(
        &mut self,
        text: &str,
        crlf: bool,
        bom: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let read_only = text.contains('\u{fffd}');
        let long_lines = text.lines().any(|l| l.len() > LONG_LINE);
        let fresh = self.text.is_none();
        if let Some(known) = &mut self.text {
            // a reload keeps the place
            known.state.update(cx, |state, cx| {
                if state.text() == text {
                    return;
                }
                let (scroll, selection) = (state.scroll_offset(), state.selected_range());
                state.set_value(text.to_string(), window, cx);
                let end = state.text().len();
                state.set_selected_range(selection.start.min(end)..selection.end.min(end), cx);
                state.set_scroll_offset(scroll, cx);
            });
            (known.saved, known.crlf, known.bom) = (known.state.read(cx).text().clone(), crlf, bom);
            (known.read_only, known.long_lines) = (read_only, long_lines);
        } else {
            let language = if long_lines || text.len() > HIGHLIGHT_BYTES {
                "text"
            } else {
                kind::language(self.tab.file_path())
            };
            let wrap = self.wrap && !long_lines;
            let state = cx.new(|cx| {
                EditorState::new(window, cx)
                    .language(language)
                    .line_number(true)
                    .soft_wrap(wrap)
            });
            state.update(cx, |state, cx| {
                state.set_value(text.to_string(), window, cx)
            });
            let changes = cx.subscribe(&state, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.changed(cx);
                }
            });
            self.text = Some(Text {
                saved: state.read(cx).text().clone(),
                state,
                crlf,
                bom,
                read_only,
                long_lines,
                _changes: changes,
            });
        }
        if self.is_markdown() {
            self.update_preview(cx);
        }
        if fresh && self.focus_handle.is_focused(window) {
            self.focus_content(window, cx);
        }
        if self.jump.is_some() {
            // the editor has to have been laid out once before it can scroll
            cx.defer_in(window, |this, window, cx| this.apply_jump(window, cx));
        }
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        let Some(text) = &self.text else {
            return;
        };
        let dirty = text.state.read(cx).text() != &text.saved;
        self.set_dirty(dirty, cx);
        if self.is_markdown() && self.md_mode != MdMode::Source {
            self.preview_task = Some(cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(160))
                    .await;
                let _ = this.update(cx, |this, cx| this.update_preview(cx));
            }));
        }
        cx.notify();
    }

    fn set_dirty(&mut self, dirty: bool, cx: &mut Context<Self>) {
        if self.dirty != dirty {
            self.dirty = dirty;
            cx.emit(FileEvent::Dirty);
            cx.notify();
        }
    }

    fn drop_text(&mut self, cx: &mut Context<Self>) {
        self.text = None;
        if let Some(mut preview) = self.preview.take() {
            preview.free(cx);
        }
    }

    fn update_preview(&mut self, cx: &mut Context<Self>) {
        let Some(text) = &self.text else {
            return;
        };
        let value = text.state.read(cx).value().to_string();
        let rel = self.tab.file_path().to_string();
        if self.preview.is_none() {
            self.preview = Some(markdown::Preview::new(cx));
        }
        let Some(preview) = &mut self.preview else {
            return;
        };
        let wanted = preview.set(&value, &rel, cx);
        for (url, path) in wanted {
            let Some(format) = kind::image_format(&path) else {
                continue;
            };
            let backend = self.backend(cx);
            let payload = json!({ "sessionId": self.tab.session_id, "rel": path });
            cx.spawn(async move |this, cx| {
                let read = ask(&backend, "fs:readImage", payload).await;
                let bytes = cx
                    .background_executor()
                    .spawn(async move { unbase64(&read["base64"]) })
                    .await;
                let Some(bytes) = bytes else {
                    return;
                };
                let _ = this.update(cx, |this, cx| {
                    if let Some(preview) = &mut this.preview {
                        preview.set_image(url, Arc::new(gpui::Image::from_bytes(format, bytes)));
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        cx.notify();
    }

    fn load_diff(&mut self, cx: &mut Context<Self>) {
        let (backend, reading) = (self.backend(cx), self.reading);
        let session = self.tab.session_id.clone();
        let path = self.tab.file_path().to_string();
        let rev = self.tab.rev.clone();
        cx.spawn(async move |this, cx| {
            let old_rev = rev.as_ref().map_or("HEAD".to_string(), |r| format!("{r}^"));
            // HEAD is asked for by its own channel
            let old = match &rev {
                Some(_) => side(&backend, &session, &path, Some(old_rev)).await,
                None => {
                    let head = ask(
                        &backend,
                        "git:headText",
                        json!({ "sessionId": session, "rel": path }),
                    )
                    .await;
                    Ok(head.as_str().map(str::to_string))
                }
            };
            let new = side(&backend, &session, &path, rev.clone()).await;
            let made = cx
                .background_executor()
                .spawn(async move {
                    let (old, new) = (old?, new?);
                    if old.is_none() && new.is_none() {
                        return Err("viewer.notFound");
                    }
                    if old.as_ref().is_some_and(|t| t.len() > diff::MAX_BYTES) {
                        return Err("viewer.tooLarge");
                    }
                    if old.as_ref().is_some_and(|t| t.contains('\0')) {
                        return Err("viewer.binary");
                    }
                    let patch = diff::patch(&path, old.as_deref(), new.as_deref());
                    let files = DiffFile::parse(&patch).map_err(|_| "viewer.failed")?;
                    let unchanged =
                        old.is_some() && new.is_some() && files.iter().all(|f| !f.has_changes());
                    Ok((patch, files, unchanged, old.is_none()))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.reading != reading {
                    return;
                }
                match made {
                    Err(key) => {
                        this.diff = None;
                        this.refuse(key, cx);
                    }
                    Ok((patch, files, unchanged, added)) => {
                        this.loading = false;
                        this.problem = None;
                        match &mut this.diff {
                            Some(known) if known.patch == patch => {}
                            Some(known) => {
                                known.state.update(cx, |s, cx| s.set_files(files, cx));
                                (known.patch, known.unchanged, known.added) =
                                    (patch, unchanged, added);
                            }
                            None => {
                                let mode = this.diff_mode();
                                let state = cx.new(|cx| DiffState::new(files, cx).with_mode(mode));
                                this.diff = Some(Diffed {
                                    state,
                                    patch,
                                    unchanged,
                                    added,
                                });
                            }
                        }
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn diff_mode(&self) -> DiffMode {
        if self.side_by_side {
            DiffMode::Split
        } else {
            DiffMode::Unified
        }
    }

    fn set_side_by_side(&mut self, on: bool, cx: &mut Context<Self>) {
        self.side_by_side = on;
        let mode = self.diff_mode();
        if let Some(diff) = &self.diff {
            diff.state.update(cx, |s, cx| s.set_mode(mode, cx));
        }
        cx.notify();
    }

    fn load_image(&mut self, cx: &mut Context<Self>) {
        let (backend, payload, reading) = (self.backend(cx), self.payload(), self.reading);
        let Some(format) = kind::image_format(self.tab.file_path()) else {
            return self.refuse("viewer.failed", cx);
        };
        let svg = cx.svg_renderer();
        cx.spawn(async move |this, cx| {
            let read = ask(&backend, "fs:readImage", payload).await;
            let mtime = read["mtimeMs"].as_i64().unwrap_or(0);
            let made = cx
                .background_executor()
                .spawn(async move {
                    if read["ok"] != true {
                        return Err(error_key(read["error"].as_str().unwrap_or_default()));
                    }
                    let bytes = unbase64(&read["base64"]).ok_or("viewer.failed")?;
                    images::decode(bytes, format, svg)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.reading != reading {
                    return;
                }
                this.mtime = mtime;
                this.drop_picture(cx);
                match made {
                    Ok(picture) => {
                        this.picture = Some(picture);
                        this.loading = false;
                        this.problem = None;
                        cx.notify();
                    }
                    Err(key) => this.refuse(key, cx),
                }
            });
        })
        .detach();
    }

    fn drop_picture(&mut self, cx: &mut Context<Self>) {
        if let Some(picture) = self.picture.take() {
            cx.drop_image(picture.image, None);
        }
    }

    fn load_pdf(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (backend, payload, reading) = (self.backend(cx), self.payload(), self.reading);
        cx.spawn_in(window, async move |this, cx| {
            let read = ask(&backend, "fs:readPdf", payload).await;
            let mtime = read["mtimeMs"].as_i64().unwrap_or(0);
            let size = read["size"].as_u64().unwrap_or(0);
            let opened = cx
                .background_executor()
                .spawn(async move {
                    if read["ok"] != true {
                        return Err(error_key(read["error"].as_str().unwrap_or_default()));
                    }
                    let bytes = unbase64(&read["data"]["$bytes"]).ok_or("viewer.failed")?;
                    pdf::open(bytes).ok_or("viewer.pdfFailed")
                })
                .await;
            let opened = match opened {
                Ok(answer) => match answer.await {
                    Ok(Ok(document)) => Ok(document),
                    Ok(Err(pdf::engine::OpenError::Password)) => Err("viewer.pdfPassword"),
                    _ => Err("viewer.pdfFailed"),
                },
                Err(key) => Err(key),
            };
            let _ = this.update_in(cx, |this, window, cx| {
                if this.reading != reading {
                    return;
                }
                this.mtime = mtime;
                match opened {
                    Ok((jobs, info)) => {
                        this.loading = false;
                        this.problem = None;
                        match &this.pdf {
                            Some(view) => view.update(cx, |v, cx| v.replace(jobs, info, size, cx)),
                            None => {
                                let file = this.tab.file_path().to_string();
                                let session = this.tab.session_id.clone();
                                let backend = this.backend(cx);
                                let open: pdf::OpenExternal = std::rc::Rc::new(move |_, _| {
                                    backend.send(
                                        "fs:openExternal",
                                        json!({ "sessionId": session, "rel": file }),
                                    )
                                });
                                let view = cx.new(|cx| {
                                    pdf::PdfView::new(jobs, info, size, open, window, cx)
                                });
                                this.pdf = Some(view);
                                if this.focus_handle.is_focused(window) {
                                    this.focus_content(window, cx);
                                }
                            }
                        }
                        cx.notify();
                    }
                    Err(key) => {
                        this.pdf = None;
                        this.refuse(key, cx);
                    }
                }
            });
        })
        .detach();
    }

    fn open_external(&mut self, cx: &mut Context<Self>) {
        self.backend(cx).send("fs:openExternal", self.payload());
    }

    /// Whether the file differs from HEAD, for the button that shows how.
    fn load_changes(&mut self, cx: &mut Context<Self>) {
        if self.tab.rev.is_some() {
            return;
        }
        let backend = self.backend(cx);
        let session = self.tab.session_id.clone();
        let path = self.tab.file_path().replace('\\', "/");
        cx.spawn(async move |this, cx| {
            let found: Option<Changes> =
                git::ask(&backend, "git:changes", json!({ "sessionId": session })).await;
            let _ = this.update(cx, |this, cx| {
                this.changes = found.and_then(|c| {
                    let file = c.files.iter().find(|f| f.path.replace('\\', "/") == path)?;
                    Some((file.added, file.deleted))
                });
                cx.notify();
            });
        })
        .detach();
    }

    /// Watches the file's folder; where that does not work (WSL), looks now and then.
    fn watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab.rev.is_some() {
            return;
        }
        let backend = self.backend(cx);
        let dirs = vec![parent(self.tab.file_path())];
        let answer = watch::watch(&backend, &self.tab.session_id, &self.tab.key, dirs, cx);
        self.poll_task = Some(cx.spawn_in(window, async move |this, cx| {
            if !matches!(answer.await, Ok(Ok(v)) if v["polling"] == true) {
                return;
            }
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(1500))
                    .await;
                let alive = this.update_in(cx, |this, window, cx| this.check_disk(window, cx));
                if alive.is_err() {
                    break;
                }
            }
        }));
    }

    /// Reads the file again when it changed on disk; with unsaved edits only says so.
    fn check_disk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab.rev.is_some() || self.saving || self.loading {
            return;
        }
        if self.moved(cx) {
            return;
        }
        if self.notice == Some("viewer.movedFolder") {
            self.notice = None;
            cx.notify();
        }
        let (backend, payload, reading) = (self.backend(cx), self.payload(), self.reading);
        cx.spawn_in(window, async move |this, cx| {
            let stat = ask(&backend, "fs:stat", payload).await;
            let now = stat["mtimeMs"].as_i64();
            let _ = this.update_in(cx, |this, window, cx| {
                if this.reading != reading || this.saving || now == Some(this.mtime) {
                    return;
                }
                if now.is_none() && this.problem.is_some() {
                    return;
                }
                if this.dirty {
                    this.stale = true;
                    cx.notify();
                } else {
                    this.load(window, cx);
                }
            });
        })
        .detach();
    }

    fn on_core(&mut self, event: &CoreEvent, window: &mut Window, cx: &mut Context<Self>) {
        let session = &self.tab.session_id;
        let p = &event.payload;
        let mine = || {
            p["sessionIds"]
                .as_array()
                .is_some_and(|ids| ids.iter().any(|x| x.as_str() == Some(session)))
        };
        match event.channel.as_str() {
            "session:changed" if self.cwd.is_empty() && p["id"].as_str() == Some(session) => {
                self.start(window, cx)
            }
            "fs:changed" if p["id"].as_str() == Some(session) => {
                let folder = parent(self.tab.file_path());
                let hit = p["dirs"]
                    .as_array()
                    .is_some_and(|d| d.iter().any(|d| d.as_str() == Some(&folder)));
                if hit {
                    self.check_disk(window, cx);
                    self.load_changes(cx);
                }
            }
            // a commit, switch or pull moves what the file is compared with
            "git:repoChanged" if mine() && self.tab.rev.is_none() => {
                self.load_changes(cx);
                if self.shape() == Shape::Diff {
                    self.load(window, cx);
                } else {
                    self.check_disk(window, cx);
                }
            }
            _ => {}
        }
    }

    /// Writes the editor's text, unless the file changed since it was read.
    pub fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.dirty || self.saving || self.shape() != Shape::Text {
            return;
        }
        if self.moved(cx) {
            self.notice = Some("viewer.movedFolder");
            cx.notify();
            return;
        }
        let Some(text) = &self.text else {
            return;
        };
        if text.read_only {
            return;
        }
        let written = text.state.read(cx).text().clone();
        let mut payload = self.payload();
        payload["text"] = written.to_string().into();
        payload["eol"] = if text.crlf { "crlf" } else { "lf" }.into();
        payload["bom"] = text.bom.into();
        payload["expectMtimeMs"] = self.mtime.into();
        self.saving = true;
        self.notice = None;
        let backend = self.backend(cx);
        cx.spawn_in(window, async move |this, cx| {
            let done = ask(&backend, "fs:write", payload).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.saving = false;
                if done["ok"] == true {
                    this.mtime = done["mtimeMs"].as_i64().unwrap_or(0);
                    this.stale = false;
                    let mut dirty = false;
                    if let Some(text) = &mut this.text {
                        text.saved = written;
                        dirty = text.state.read(cx).text() != &text.saved;
                    }
                    this.set_dirty(dirty, cx);
                    this.load_changes(cx);
                    crate::ui::notify::toast(t(cx, "viewer.saved"), None, window, cx);
                } else if done["error"] == "conflict" {
                    this.stale = true;
                    this.notice = Some("viewer.conflict");
                } else {
                    this.notice = Some("viewer.saveFailed");
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Throws the edits away and reads the file as it is now.
    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stale = false;
        self.notice = None;
        self.set_dirty(false, cx);
        if let Some(text) = &mut self.text {
            text.saved = text.state.read(cx).text().clone();
        }
        self.load(window, cx);
    }

    fn set_wrap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.wrap = !self.wrap;
        if let Some(text) = &self.text {
            let wrap = self.wrap && !text.long_lines;
            text.state
                .update(cx, |s, cx| s.set_soft_wrap(wrap, window, cx));
        }
        cx.notify();
    }

    fn set_md_mode(&mut self, mode: MdMode, window: &mut Window, cx: &mut Context<Self>) {
        self.md_mode = mode;
        self.outline = false;
        if mode != MdMode::Source {
            self.update_preview(cx);
        }
        self.focus_content(window, cx);
        cx.notify();
    }

    /// Gives the keyboard to the editor or the pages, when they are what is shown.
    fn focus_content(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let editing =
            self.shape() == Shape::Text && !(self.is_markdown() && self.md_mode == MdMode::Preview);
        if let Some(text) = self.text.as_ref().filter(|_| editing) {
            text.state.update(cx, |s, cx| s.focus(window, cx));
        } else if let Some(pdf) = self.pdf.as_ref().filter(|_| self.shape() == Shape::Pdf) {
            let handle = gpui::Focusable::focus_handle(pdf.read(cx), cx);
            window.focus(&handle, cx);
        } else {
            window.focus(&self.focus_handle, cx);
        }
    }

    fn follow_link(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(anchor) = url.strip_prefix('#') {
            if let Some(preview) = &self.preview {
                preview.jump(anchor, cx);
            }
            return;
        }
        let lower = url.to_lowercase();
        if ["http://", "https://", "mailto:"]
            .iter()
            .any(|s| lower.starts_with(s))
        {
            cx.open_url(url);
            return;
        }
        let Some(rel) = kind::resolve(self.tab.file_path(), url) else {
            return;
        };
        let file = OpenFile {
            session_id: self.tab.session_id.clone(),
            rel,
            mode: FileMode::File,
            path: None,
            rev: None,
            preview: false,
        };
        let store = self.store.clone();
        // the store may be opening tabs while this view is borrowed
        window.defer(cx, move |window, cx| {
            store.update(cx, |s, cx| s.open_file(file, window, cx));
        });
    }

    /// For a diagram the preview cannot draw: it opens as a page in the browser.
    fn open_diagram(&mut self, code: &str, cx: &mut Context<Self>) {
        let page = markdown::diagram_page(code);
        let id = cx.entity_id().as_u64();
        cx.spawn(async move |_, cx| {
            let written = cx
                .background_executor()
                .spawn(async move {
                    let name = format!("arctri-diagram-{}-{id}.html", std::process::id());
                    let path = std::env::temp_dir().join(name);
                    std::fs::write(&path, page).map(|()| path)
                })
                .await;
            if let Ok(path) = written {
                cx.update(|cx| cx.open_with_system(&path));
            }
        })
        .detach();
    }

    fn release(&mut self, cx: &mut App) {
        if let Some(picture) = self.picture.take() {
            cx.drop_image(picture.image, None);
        }
        if let Some(mut preview) = self.preview.take() {
            preview.free(cx);
        }
        let backend = self.store.read(cx).backend.clone();
        drop(watch::watch(
            &backend,
            &self.tab.session_id,
            &self.tab.key,
            Vec::new(),
            cx,
        ));
        if self.dirty {
            let (store, session) = (self.store.clone(), self.tab.session_id.clone());
            cx.defer(move |cx| store.update(cx, |s, cx| s.report_unsaved(&session, cx)));
        }
    }
}

/// The folder of a path, as `fs:watch` names folders; empty for the root.
fn parent(rel: &str) -> String {
    rel.rsplit_once(['/', '\\'])
        .map_or(String::new(), |(dir, _)| dir.to_string())
}
