//! The pages of a PDF: a list that draws only what is near the screen, with zoom, turning, search and selection.
pub mod engine;
pub mod geometry;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(test)]
pub mod sample;
#[cfg(windows)]
mod win;

use super::super::components::icon_button;
use super::super::theme::{self, palette, sz};
use super::{tip, Copy, Find, PageDown, PageUp, ZoomIn, ZoomOut, ZoomReset};
use crate::i18n::{t, tf};
use engine::{Job, Jobs, Marks, Opened};
use futures::channel::oneshot;
use geometry::{PageBox, Rect};
use gpui::{
    canvas, div, img, list, prelude::*, px, AnyElement, Bounds, ClipboardItem, Context, Entity,
    FocusHandle, ListAlignment, ListOffset, ListState, MouseButton, MouseDownEvent, MouseMoveEvent,
    Pixels, Point, RenderImage, SharedString, Task, Window,
};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::Sizable as _;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

/// Drawn pages kept on each side of the first one on screen.
const KEEP: usize = 4;
/// Space around a page, at 100% of the interface size.
const GAP: f32 = 14.0;
const MIN_ZOOM: f32 = 0.25;
const MAX_ZOOM: f32 = 4.0;

pub fn open(bytes: Vec<u8>) -> Option<Opened> {
    #[cfg(target_os = "macos")]
    return Some(mac::open(bytes));
    #[cfg(windows)]
    return Some(win::open(bytes));
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        drop(bytes);
        None
    }
}

/// Hands the file to the system's own reader.
pub type OpenExternal = Rc<dyn Fn(&mut Window, &mut gpui::App)>;

/// What a drawn page is good for: pixels per point and the turn.
#[derive(Clone, Copy, PartialEq)]
struct Key {
    scale: f32,
    turn: u32,
}

pub struct PdfView {
    jobs: Jobs,
    pages: Rc<Vec<PageBox>>,
    can_search: bool,
    /// Counts the documents: an answer about an older one is dropped.
    document: u64,
    list: ListState,
    fit: bool,
    zoom: f32,
    turn: u32,
    /// The width of the pages' area, as last laid out.
    width: Rc<RefCell<f32>>,
    laid_out: (f32, u32),
    images: HashMap<usize, (Key, Option<Arc<RenderImage>>)>,
    drawing: bool,
    bounds: Rc<RefCell<HashMap<usize, Bounds<Pixels>>>>,
    query: Entity<InputState>,
    searching: bool,
    search_open: bool,
    search_seq: u64,
    matches: Rc<Vec<Marks>>,
    current: usize,
    search_task: Option<Task<()>>,
    selection: Rc<Marks>,
    selected: String,
    anchor: Option<(usize, f32, f32)>,
    /// A selection is being asked for; `wanted` is the newest end that waits for it.
    selecting: bool,
    wanted: Option<((usize, f32, f32), bool)>,
    page_input: Entity<InputState>,
    footer: SharedString,
    focus_handle: FocusHandle,
    on_open_external: OpenExternal,
}

impl PdfView {
    pub fn new(
        jobs: Jobs,
        info: engine::Info,
        bytes: u64,
        on_open_external: OpenExternal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx));
        let page_input = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe(&query, |this, _, event: &InputEvent, cx| match event {
            InputEvent::Change => this.search_soon(cx),
            InputEvent::PressEnter { shift, .. } => this.step_match(!*shift, cx),
            _ => {}
        })
        .detach();
        cx.subscribe(&page_input, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                if let Ok(n) = input.read(cx).value().trim().parse::<usize>() {
                    this.jump(n.saturating_sub(1), 0.0, cx);
                }
            }
        })
        .detach();
        cx.on_release(|this, cx| this.free(cx)).detach();
        Self {
            list: ListState::new(info.pages.len(), ListAlignment::Top, px(300.0)),
            jobs,
            pages: Rc::new(info.pages),
            can_search: info.can_search,
            document: 0,
            fit: true,
            zoom: 1.0,
            turn: 0,
            width: Rc::default(),
            laid_out: (0.0, 0),
            images: HashMap::new(),
            drawing: false,
            bounds: Rc::default(),
            query,
            searching: false,
            search_open: false,
            search_seq: 0,
            matches: Rc::default(),
            current: 0,
            search_task: None,
            selection: Rc::default(),
            selected: String::new(),
            anchor: None,
            selecting: false,
            wanted: None,
            page_input,
            footer: format_bytes(bytes).into(),
            focus_handle: cx.focus_handle(),
            on_open_external,
        }
    }

    /// The file changed on disk: the same view over the new pages.
    pub fn replace(&mut self, jobs: Jobs, info: engine::Info, bytes: u64, cx: &mut Context<Self>) {
        let top = self.list.logical_scroll_top();
        self.free(cx);
        self.document += 1;
        self.jobs = jobs;
        self.pages = Rc::new(info.pages);
        self.can_search = info.can_search;
        self.footer = format_bytes(bytes).into();
        self.drawing = false;
        self.selecting = false;
        self.wanted = None;
        self.anchor = None;
        self.selection = Rc::default();
        self.selected.clear();
        self.matches = Rc::default();
        self.list.reset(self.pages.len());
        self.list.scroll_to(ListOffset {
            item_ix: top.item_ix.min(self.pages.len().saturating_sub(1)),
            offset_in_item: top.offset_in_item,
        });
        self.search_soon(cx);
        cx.notify();
    }

    fn free(&mut self, cx: &mut gpui::App) {
        for (_, (_, image)) in self.images.drain() {
            if let Some(image) = image {
                cx.drop_image(image, None);
            }
        }
    }

    /// Design pixels per point.
    fn scale(&self, ui: f32) -> f32 {
        if !self.fit {
            return self.zoom;
        }
        let width = *self.width.borrow() / ui;
        let first = self.pages.first().map_or(0.0, |p| p.size(self.turn).0);
        if width <= 0.0 || first <= 0.0 {
            return 1.0;
        }
        ((width - 2.0 * GAP - 8.0) / first).clamp(MIN_ZOOM, 2.5)
    }

    fn set_zoom(&mut self, factor: f32, window: &Window, cx: &mut Context<Self>) {
        let ui = f32::from(window.rem_size()) / 16.0;
        self.zoom = (self.scale(ui) * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        self.fit = false;
        cx.notify();
    }

    fn rotate(&mut self, cx: &mut Context<Self>) {
        self.turn = (self.turn + 90) % 360;
        cx.notify();
    }

    fn top_page(&self) -> usize {
        self.list
            .logical_scroll_top()
            .item_ix
            .min(self.pages.len().saturating_sub(1))
    }

    /// Scrolls `down` pixels into a page.
    fn jump(&mut self, page: usize, down: f32, cx: &mut Context<Self>) {
        self.list.scroll_to(ListOffset {
            item_ix: page.min(self.pages.len().saturating_sub(1)),
            offset_in_item: px(down.max(0.0)),
        });
        cx.notify();
    }

    /// Draws a page if nothing else is being drawn; the next frame asks for the next one.
    fn draw(&mut self, page: usize, key: Key, cx: &mut Context<Self>) {
        if self.drawing || self.images.get(&page).is_some_and(|(k, _)| *k == key) {
            return;
        }
        let (reply, drawn) = oneshot::channel();
        let job = Job::Render {
            page,
            scale: key.scale,
            rotation: key.turn,
            reply,
        };
        if self.jobs.send(job).is_err() {
            return;
        }
        self.drawing = true;
        let document = self.document;
        cx.spawn(async move |this, cx| {
            let bitmap = drawn.await.ok().flatten();
            let _ = this.update(cx, |this, cx| {
                if this.document != document {
                    return;
                }
                this.drawing = false;
                let image = bitmap.and_then(|b| {
                    let buffer = image::RgbaImage::from_raw(b.width, b.height, b.bgra)?;
                    Some(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])))
                });
                if let Some((_, Some(old))) = this.images.insert(page, (key, image)) {
                    cx.drop_image(old, None);
                }
                let top = this.top_page();
                let far: Vec<usize> = this
                    .images
                    .keys()
                    .copied()
                    .filter(|p| p.abs_diff(top) > KEEP)
                    .collect();
                for p in far {
                    if let Some((_, Some(old))) = this.images.remove(&p) {
                        cx.drop_image(old, None);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn search_soon(&mut self, cx: &mut Context<Self>) {
        self.search_seq += 1;
        let seq = self.search_seq;
        let query = self.query.read(cx).value().trim().to_string();
        if query.is_empty() || !self.search_open {
            self.searching = false;
            self.matches = Rc::default();
            self.search_task = None;
            cx.notify();
            return;
        }
        self.searching = true;
        self.search_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            let Ok(Some(found)) = this.update(cx, |this, _| {
                let (reply, found) = oneshot::channel();
                this.jobs.send(Job::Search { query, reply }).ok()?;
                Some(found)
            }) else {
                return;
            };
            let found = found.await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                if this.search_seq != seq {
                    return;
                }
                this.searching = false;
                this.matches = Rc::new(found);
                this.current = 0;
                this.show_match(cx);
                cx.notify();
            });
        }));
    }

    fn show_match(&mut self, cx: &mut Context<Self>) {
        let Some(&(page, rect)) = self.matches.get(self.current).and_then(|m| m.rects.first())
        else {
            return;
        };
        let Some(shape) = self.pages.get(page) else {
            return;
        };
        let (scale, turn) = (self.laid_out.0, self.turn);
        let y = shape.rect_to_view(rect, turn).y * scale;
        self.jump(page, y - 80.0, cx);
    }

    fn step_match(&mut self, forward: bool, cx: &mut Context<Self>) {
        let n = self.matches.len();
        if n == 0 {
            return;
        }
        self.current = (self.current + if forward { 1 } else { n - 1 }) % n;
        self.show_match(cx);
        cx.notify();
    }

    fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_search {
            return;
        }
        self.search_open = true;
        let placeholder = t(cx, "viewer.pdfSearchPlaceholder");
        self.query.update(cx, |input, cx| {
            input.set_placeholder(placeholder, window, cx);
            input.focus(window, cx);
        });
        self.search_soon(cx);
    }

    fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_open = false;
        window.focus(&self.focus_handle, cx);
        self.search_soon(cx);
    }

    /// The page space point under a window position on a page.
    fn point_on(&self, page: usize, at: Point<Pixels>, ui: f32) -> Option<(usize, f32, f32)> {
        let bounds = *self.bounds.borrow().get(&page)?;
        let shape = self.pages.get(page)?;
        let per_point = self.laid_out.0 * ui;
        if per_point <= 0.0 {
            return None;
        }
        let u = f32::from(at.x - bounds.origin.x) / per_point;
        let v = f32::from(at.y - bounds.origin.y) / per_point;
        let (x, y) = shape.to_page(u, v, self.turn);
        Some((page, x, y))
    }

    fn select_to(&mut self, to: (usize, f32, f32), word: bool, cx: &mut Context<Self>) {
        let Some(from) = self.anchor else {
            return;
        };
        if self.selecting {
            self.wanted = Some((to, word));
            return;
        }
        let (reply, answer) = oneshot::channel();
        let job = Job::Select {
            from,
            to,
            word,
            reply,
        };
        if self.jobs.send(job).is_err() {
            return;
        }
        self.selecting = true;
        let document = self.document;
        cx.spawn(async move |this, cx| {
            let answer = answer.await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                if this.document != document {
                    return;
                }
                this.selecting = false;
                this.selection = Rc::new(answer.0);
                this.selected = answer.1;
                if let Some((to, word)) = this.wanted.take() {
                    this.select_to(to, word, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        if !self.selected.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.selected.clone()));
        }
    }

    fn page(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let ui = f32::from(window.rem_size()) / 16.0;
        let Some(shape) = self.pages.get(ix).copied() else {
            return div().into_any_element();
        };
        let (scale, turn) = self.laid_out;
        let (w, h) = shape.size(turn);
        let (w, h) = (w * scale, h * scale);
        let key = Key {
            scale: scale * ui * window.scale_factor(),
            turn,
        };
        self.draw(ix, key, cx);
        let drawn = self.images.get(&ix).map(|(k, image)| (*k, image.clone()));
        let place = |r: Rect, color: gpui::Hsla| {
            let r = shape.rect_to_view(r, turn);
            div()
                .absolute()
                .left(sz(r.x * scale))
                .top(sz(r.y * scale))
                .w(sz(r.w * scale))
                .h(sz(r.h * scale))
                .bg(color)
        };
        let on_page = |marks: &Marks| {
            marks
                .rects
                .iter()
                .filter(|(page, _)| *page == ix)
                .map(|(_, r)| *r)
                .collect::<Vec<_>>()
        };
        let yellow: gpui::Hsla = gpui::rgba(0xffd60066).into();
        let orange: gpui::Hsla = gpui::rgba(0xff8a0099).into();
        let blue: gpui::Hsla = gpui::rgba(0x3b82f655).into();
        let mut marks: Vec<gpui::Div> = on_page(&self.selection)
            .into_iter()
            .map(|r| place(r, blue))
            .collect();
        for (n, hit) in self.matches.iter().enumerate() {
            let color = if n == self.current { orange } else { yellow };
            marks.extend(on_page(hit).into_iter().map(|r| place(r, color)));
        }
        let bounds = self.bounds.clone();
        let paper = div()
            .id(("pdf-page", ix))
            .relative()
            .flex_none()
            .w(sz(w))
            .h(sz(h))
            .bg(gpui::white())
            .border_1()
            .border_color(p.border)
            .cursor_text()
            .child(
                canvas(
                    move |b, _, _| {
                        bounds.borrow_mut().insert(ix, b);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .map(|paper| match drawn {
                // an old drawing is stretched over the page until the new one is ready
                Some((_, Some(image))) => paper.child(img(image).absolute().size_full()),
                Some((k, None)) if k == key => paper.child(
                    div()
                        .p(sz(12.0))
                        .text_color(gpui::black())
                        .child(t(cx, "viewer.pdfFailed")),
                ),
                _ => paper,
            })
            .children(marks)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.selection = Rc::default();
                    this.selected.clear();
                    this.anchor = this.point_on(ix, event.position, ui);
                    if event.click_count == 2 {
                        if let Some(at) = this.anchor {
                            this.select_to(at, true, cx);
                        }
                    }
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                if event.pressed_button == Some(MouseButton::Left) {
                    if let Some(to) = this.point_on(ix, event.position, ui) {
                        this.select_to(to, false, cx);
                    }
                }
            }));
        div()
            .w_full()
            .flex()
            .justify_center()
            .pt(sz(GAP))
            .pb(sz(if ix + 1 == self.pages.len() { GAP } else { 0.0 }))
            .child(paper)
            .into_any_element()
    }

    fn toolbar(&mut self, ui: f32, window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        let p = palette(cx);
        let count = self.pages.len();
        let page = self.top_page();
        let shown = (page + 1).to_string();
        let focused =
            gpui::Focusable::focus_handle(self.page_input.read(cx), cx).is_focused(window);
        if !focused && self.page_input.read(cx).value() != shown.as_str() {
            self.page_input
                .update(cx, |i, cx| i.set_value(shown, window, cx));
        }
        let zoom = format!("{}%", (self.scale(ui) * 100.0).round() as u32);
        let search = if self.search_open {
            let status = if self.query.read(cx).value().trim().is_empty() {
                None
            } else if self.searching {
                Some("…".into())
            } else if self.matches.is_empty() {
                Some(t(cx, "viewer.pdfNoMatches"))
            } else {
                Some(format!("{}/{}", self.current + 1, self.matches.len()).into())
            };
            div()
                .flex()
                .items_center()
                .gap(sz(2.0))
                .child(
                    div()
                        .w(sz(170.0))
                        .child(Input::new(&self.query).h(sz(26.0))),
                )
                .children(status.map(|s| div().px(sz(4.0)).text_color(p.muted).child(s)))
                .child(
                    small("pdf-prev-match", "chevron-up", cx)
                        .tooltip(tip(t(cx, "viewer.pdfPrevMatch")))
                        .on_click(cx.listener(|this, _, _, cx| this.step_match(false, cx))),
                )
                .child(
                    small("pdf-next-match", "chevron-down", cx)
                        .tooltip(tip(t(cx, "viewer.pdfNextMatch")))
                        .on_click(cx.listener(|this, _, _, cx| this.step_match(true, cx))),
                )
                .child(
                    small("pdf-close-search", "x", cx)
                        .tooltip(tip(t(cx, "viewer.close")))
                        .on_click(cx.listener(|this, _, window, cx| this.close_search(window, cx))),
                )
                .into_any_element()
        } else if self.can_search {
            small("pdf-search", "search", cx)
                .tooltip(tip(t(cx, "viewer.pdfSearch")))
                .on_click(cx.listener(|this, _, window, cx| this.open_search(window, cx)))
                .into_any_element()
        } else {
            div().into_any_element()
        };
        let line = || div().w(px(1.0)).h(sz(14.0)).mx(sz(4.0)).bg(p.border);
        let open = self.on_open_external.clone();
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(sz(2.0))
            .px(sz(8.0))
            .py(sz(2.0))
            .border_b_1()
            .border_color(p.border)
            .text_size(sz(12.0))
            .child(
                small("pdf-prev", "chevron-left", cx)
                    .tooltip(tip(t(cx, "viewer.pdfPrevPage")))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.jump(this.top_page().saturating_sub(1), 0.0, cx)
                    })),
            )
            .child(
                div()
                    .w(sz(40.0))
                    .child(Input::new(&self.page_input).xsmall().text_size(sz(11.5))),
            )
            .child(div().text_color(p.muted).child(format!("/ {count}")))
            .child(
                small("pdf-next", "chevron-right", cx)
                    .tooltip(tip(t(cx, "viewer.pdfNextPage")))
                    .on_click(
                        cx.listener(|this, _, _, cx| this.jump(this.top_page() + 1, 0.0, cx)),
                    ),
            )
            .child(line())
            .child(
                small("pdf-zoom-out", "minus", cx)
                    .tooltip(tip(t(cx, "viewer.pdfZoomOut")))
                    .on_click(
                        cx.listener(|this, _, window, cx| this.set_zoom(1.0 / 1.2, window, cx)),
                    ),
            )
            .child(
                div()
                    .min_w(sz(42.0))
                    .flex()
                    .justify_center()
                    .font_family(theme::FONT_MONO)
                    .text_size(sz(11.0))
                    .child(zoom),
            )
            .child(
                small("pdf-zoom-in", "plus", cx)
                    .tooltip(tip(t(cx, "viewer.pdfZoomIn")))
                    .on_click(cx.listener(|this, _, window, cx| this.set_zoom(1.2, window, cx))),
            )
            .child(
                small("pdf-fit", "move-horizontal", cx)
                    .when(self.fit, |s| s.bg(p.hover))
                    .tooltip(tip(t(cx, "viewer.pdfFitWidth")))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.fit = true;
                        cx.notify();
                    })),
            )
            .child(
                small("pdf-rotate", "rotate-cw", cx)
                    .tooltip(tip(t(cx, "viewer.pdfRotate")))
                    .on_click(cx.listener(|this, _, _, cx| this.rotate(cx))),
            )
            .child(div().flex_1())
            .child(search)
            .child(
                small("pdf-open", "external-link", cx)
                    .tooltip(tip(t(cx, "viewer.openExternalHint")))
                    .on_click(move |_, window, cx| open(window, cx)),
            )
    }
}

impl gpui::Focusable for PdfView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for PdfView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let ui = f32::from(window.rem_size()) / 16.0;
        let layout = (self.scale(ui), self.turn);
        if layout != self.laid_out {
            // every page changes height: measure them again and stay at the same page
            if self.laid_out.0 > 0.0 {
                let top = self.list.logical_scroll_top();
                let grown = layout.0 / self.laid_out.0;
                self.list.reset(self.pages.len());
                self.list.scroll_to(ListOffset {
                    item_ix: top.item_ix,
                    offset_in_item: top.offset_in_item * grown,
                });
            }
            self.laid_out = layout;
        }
        self.bounds.borrow_mut().clear();
        let widest = self
            .pages
            .iter()
            .map(|p| p.size(layout.1).0)
            .fold(0.0, f32::max);
        let content = (widest * layout.0 + 2.0 * GAP) * ui;
        let width = self.width.clone();
        let entity = cx.entity_id();
        let count = self.pages.len();
        let pages = if count == 1 {
            t(cx, "viewer.pdfPageOne")
        } else {
            tf(cx, "viewer.pdfPages", &[("n", &count.to_string())])
        };
        let area = *self.width.borrow();
        div()
            .key_context("PdfView")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .on_action(cx.listener(|this, _: &Find, window, cx| this.open_search(window, cx)))
            .on_action(cx.listener(|this, _: &Copy, _, cx| this.copy(cx)))
            .on_action(cx.listener(|this, _: &ZoomIn, window, cx| this.set_zoom(1.2, window, cx)))
            .on_action(
                cx.listener(|this, _: &ZoomOut, window, cx| this.set_zoom(1.0 / 1.2, window, cx)),
            )
            .on_action(cx.listener(|this, _: &ZoomReset, _, cx| {
                this.fit = true;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &PageUp, _, cx| {
                this.jump(this.top_page().saturating_sub(1), 0.0, cx)
            }))
            .on_action(
                cx.listener(|this, _: &PageDown, _, cx| this.jump(this.top_page() + 1, 0.0, cx)),
            )
            .on_action(
                cx.listener(|this, _: &gpui_component::input::Escape, window, cx| {
                    if this.search_open {
                        this.close_search(window, cx);
                    } else {
                        cx.propagate();
                    }
                }),
            )
            .child(self.toolbar(ui, window, cx))
            .child(
                div()
                    .id("pdf-stage")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .bg(p.bg)
                    .overflow_x_scroll()
                    .child(
                        canvas(
                            move |b, window, _| {
                                let w = f32::from(b.size.width);
                                if (*width.borrow() - w).abs() > 0.5 {
                                    *width.borrow_mut() = w;
                                    window.on_next_frame(move |_, cx| cx.notify(entity));
                                }
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    )
                    .child(
                        list(
                            self.list.clone(),
                            cx.processor(|this, ix, window, cx| this.page(ix, window, cx)),
                        )
                        .h_full()
                        .w(px(content.max(area))),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .px(sz(12.0))
                    .py(sz(4.0))
                    .border_t_1()
                    .border_color(p.border)
                    .text_size(sz(11.0))
                    .text_color(p.muted)
                    .child(format!("{pages} · {}", self.footer)),
            )
    }
}

fn small(id: &'static str, name: &str, cx: &gpui::App) -> gpui::Stateful<gpui::Div> {
    icon_button(id, name, cx).size(sz(24.0))
}

pub fn format_bytes(size: u64) -> String {
    match size {
        0..=1023 => format!("{size} B"),
        1024..=1_048_575 => format!("{} KB", (size as f64 / 1024.0).round()),
        _ => format!("{:.1} MB", size as f64 / 1_048_576.0),
    }
}
