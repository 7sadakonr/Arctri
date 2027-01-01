//! A terminal pane: keyboard, IME, mouse, selection, clipboard and drawing of one [`Session`].
use crate::session::{GridSize, Msg, Session};
use crate::{bench, boxdraw, keys, theme};
use alacritty_terminal::event::{Event, WindowSize};
use alacritty_terminal::grid::Scroll;
use alacritty_terminal::index::{Column, Point as GridPoint, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{viewport_to_point, TermMode};
use alacritty_terminal::vte::ansi::{CursorShape, NamedColor};
use futures::channel::mpsc::UnboundedReceiver;
use futures::StreamExt;
use gpui::{
    canvas, div, fill, outline, point, prelude::*, px, rgb, size, App, BorderStyle, Bounds,
    ClipboardItem, Context, ElementInputHandler, Entity, EntityInputHandler, FocusHandle,
    Focusable, Font, FontStyle, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, ScrollEvent, ShapedLine, SharedString, Size, StrikethroughStyle,
    Task, TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window,
};
use std::ops::Range;
use std::time::Duration;

pub const FONT_SIZE: f32 = 14.0;
pub const PAD_LEFT: f32 = 8.0;
pub const PAD_TOP: f32 = 6.0;

/// Size of one cell, rounded to device pixels as xterm does.
#[derive(Clone, Copy)]
pub struct Metrics {
    pub cell: Size<Pixels>,
}

impl Metrics {
    pub fn measure(window: &Window, cx: &App) -> Self {
        let text = cx.text_system();
        let id = text.resolve_font(&crate::fonts::terminal_font());
        let scale = window.scale_factor();
        let advance = text
            .advance(id, px(FONT_SIZE), 'W')
            .map_or(FONT_SIZE * 0.6, |a| f32::from(a.width));
        let ascent = f32::from(text.ascent(id, px(FONT_SIZE))).abs();
        let descent = f32::from(text.descent(id, px(FONT_SIZE))).abs();
        Self {
            cell: size(
                px((advance * scale).floor() / scale),
                px(((ascent + descent) * scale).ceil() / scale),
            ),
        }
    }

    pub fn grid(&self, area: Size<Pixels>) -> GridSize {
        let fit = |length: Pixels, pad: f32, cell: Pixels, min: u16| {
            (((f32::from(length) - pad) / f32::from(cell)).floor() as u16).max(min)
        };
        GridSize {
            cols: fit(area.width, PAD_LEFT, self.cell.width, 2),
            rows: fit(area.height, PAD_TOP, self.cell.height, 1),
        }
    }
}

pub struct TerminalView {
    pub session: Session,
    pub focus_handle: FocusHandle,
    pub title: SharedString,
    /// Set by the workspace: the pane belongs to the tab on screen.
    pub visible: bool,
    /// The half of the blink cycle in which the cursor shows.
    pub blink_on: bool,
    metrics: Metrics,
    /// Where the grid was last drawn.
    bounds: Bounds<Pixels>,
    /// Text the IME is still composing.
    marked: String,
    selecting: bool,
    reporting_button: Option<u8>,
    scroll_remainder: f32,
    ack_scheduled: bool,
    _reader: Task<()>,
}

impl TerminalView {
    pub fn new(
        session: Session,
        mut events: UnboundedReceiver<Msg>,
        metrics: Metrics,
        cx: &mut Context<Self>,
    ) -> Self {
        let reader = cx.spawn(async move |this, cx| {
            while let Some(msg) = events.next().await {
                if this.update(cx, |view, cx| view.on_msg(msg, cx)).is_err() {
                    break;
                }
            }
        });
        Self {
            session,
            focus_handle: cx.focus_handle(),
            title: "shell".into(),
            visible: false,
            blink_on: true,
            metrics,
            bounds: Bounds::default(),
            marked: String::new(),
            selecting: false,
            reporting_button: None,
            scroll_remainder: 0.0,
            ack_scheduled: false,
            _reader: reader,
        }
    }

    pub fn cursor_blinks(&self) -> bool {
        self.session.emulator().term.cursor_style().blinking
    }

    fn on_msg(&mut self, msg: Msg, cx: &mut Context<Self>) {
        match msg {
            Msg::Output => {
                self.session.output_seen();
                if self.visible {
                    cx.notify();
                }
                self.schedule_ack(cx);
                self.watch_synchronized_update(cx);
            }
            Msg::Exit(code) => {
                self.title = format!("exited {code}").into();
                cx.notify();
            }
            Msg::Term(event) => self.on_term_event(event, cx),
        }
    }

    /// A drawn pane acknowledges while painting. This covers the panes that are not drawn: hidden tabs, or a covered window.
    fn schedule_ack(&mut self, cx: &mut Context<Self>) {
        if self.ack_scheduled {
            return;
        }
        self.ack_scheduled = true;
        let wait = Duration::from_millis(if self.visible { 100 } else { 16 });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |view, _| {
                view.ack_scheduled = false;
                view.session.ack();
            });
        })
        .detach();
    }

    /// `CSI ? 2026 h` holds the screen back; end it if the program never does.
    fn watch_synchronized_update(&mut self, cx: &mut Context<Self>) {
        let deadline = self.session.emulator().parser.sync_timeout().sync_timeout();
        let Some(deadline) = deadline else {
            return;
        };
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(deadline.saturating_duration_since(std::time::Instant::now()))
                .await;
            let _ = this.update(cx, |view, cx| {
                let mut emulator = view.session.emulator();
                let expired = emulator
                    .parser
                    .sync_timeout()
                    .sync_timeout()
                    .is_some_and(|d| d <= std::time::Instant::now());
                if expired {
                    let emulator = &mut *emulator;
                    emulator.parser.stop_sync(&mut emulator.term);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn on_term_event(&mut self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::PtyWrite(text) => self.session.write(text.as_bytes()),
            Event::Title(title) => {
                self.title = title.into();
                cx.notify();
            }
            Event::ResetTitle => {
                self.title = "shell".into();
                cx.notify();
            }
            Event::ColorRequest(index, reply) => {
                let color = theme::slot(index, self.session.emulator().term.colors());
                self.session.write(reply(theme::to_rgb(color)).as_bytes());
            }
            Event::TextAreaSizeRequest(reply) => {
                let size = self.session.size;
                let answer = reply(WindowSize {
                    num_lines: size.rows,
                    num_cols: size.cols,
                    cell_width: f32::from(self.metrics.cell.width) as u16,
                    cell_height: f32::from(self.metrics.cell.height) as u16,
                });
                self.session.write(answer.as_bytes());
            }
            // OSC 52 is off by default in Arctri; the rest needs no answer here
            _ => {}
        }
    }

    fn mode(&self) -> TermMode {
        *self.session.emulator().term.mode()
    }

    /// Typed or pasted input: it ends the selection and jumps back to the live screen.
    fn input(&mut self, data: &[u8], cx: &mut Context<Self>) {
        {
            let mut emulator = self.session.emulator();
            emulator.term.selection = None;
            emulator.term.scroll_display(Scroll::Bottom);
        }
        self.blink_on = true;
        self.session.write(data);
        cx.notify();
    }

    pub fn paste(&mut self, text: &str, cx: &mut Context<Self>) {
        let data = if self.mode().contains(TermMode::BRACKETED_PASTE) {
            format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', ""))
        } else {
            text.replace("\r\n", "\r").replace('\n', "\r")
        };
        self.input(data.as_bytes(), cx);
    }

    pub fn selection_text(&self) -> Option<String> {
        self.session
            .emulator()
            .term
            .selection_to_string()
            .filter(|s| !s.is_empty())
    }

    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        if !self.marked.is_empty() {
            return; // the IME owns the keys while it composes
        }
        if k.modifiers.platform {
            match k.key.as_str() {
                "c" => {
                    if let Some(text) = self.selection_text() {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                    }
                }
                "v" => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        self.paste(&text, cx);
                    }
                }
                _ => return, // tab and pane chords bubble up to the workspace
            }
            cx.stop_propagation();
        } else if let Some(bytes) = keys::encode(k, self.mode()) {
            self.input(&bytes, cx);
            cx.stop_propagation();
        }
    }

    /// The viewport cell under a window position, and which half of it.
    fn cell_at(&self, position: Point<Pixels>) -> (usize, usize, Side) {
        let cell = self.metrics.cell;
        let size = self.session.size;
        let x = f32::from(position.x - self.bounds.origin.x) - PAD_LEFT;
        let y = f32::from(position.y - self.bounds.origin.y) - PAD_TOP;
        let col = (x / f32::from(cell.width)).max(0.0);
        let row = (y / f32::from(cell.height)).max(0.0) as usize;
        let side = if col.fract() < 0.5 {
            Side::Left
        } else {
            Side::Right
        };
        (
            (col as usize).min(size.cols as usize - 1),
            row.min(size.rows as usize - 1),
            side,
        )
    }

    fn grid_point(&self, position: Point<Pixels>) -> (GridPoint, Side) {
        let (col, row, side) = self.cell_at(position);
        let offset = self.session.emulator().term.grid().display_offset();
        (
            viewport_to_point(offset, GridPoint::new(row, Column(col))),
            side,
        )
    }

    /// Sends a mouse event to a program that asked for them (Shift keeps it for selection).
    fn report_mouse(&mut self, button: u8, position: Point<Pixels>, pressed: bool) {
        let mode = self.mode();
        let (col, row, _) = self.cell_at(position);
        let report = if mode.contains(TermMode::SGR_MOUSE) {
            let end = if pressed { 'M' } else { 'm' };
            format!("\x1b[<{button};{};{}{end}", col + 1, row + 1).into_bytes()
        } else {
            let button = if pressed { button } else { 3 };
            let byte = |v: usize| (32 + v).min(255) as u8;
            vec![
                0x1b,
                b'[',
                b'M',
                byte(button as usize),
                byte(col + 1),
                byte(row + 1),
            ]
        };
        self.session.write(&report);
    }

    fn on_mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        if self.mode().intersects(TermMode::MOUSE_MODE) && !e.modifiers.shift {
            self.reporting_button = Some(0);
            self.report_mouse(0, e.position, true);
        } else {
            let (point, side) = self.grid_point(e.position);
            let kind = match e.click_count {
                2 => SelectionType::Semantic,
                3 => SelectionType::Lines,
                _ => SelectionType::Simple,
            };
            self.session.emulator().term.selection = Some(Selection::new(kind, point, side));
            self.selecting = true;
        }
        cx.notify();
    }

    fn on_mouse_move(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if e.pressed_button != Some(MouseButton::Left) {
            self.selecting = false;
            return;
        }
        if let Some(button) = self.reporting_button {
            if self
                .mode()
                .intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION)
            {
                self.report_mouse(button + 32, e.position, true);
            }
        } else if self.selecting {
            let (point, side) = self.grid_point(e.position);
            if let Some(selection) = &mut self.session.emulator().term.selection {
                selection.update(point, side);
            }
            cx.notify();
        }
    }

    fn on_mouse_up(&mut self, e: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.selecting = false;
        if let Some(button) = self.reporting_button.take() {
            self.report_mouse(button, e.position, false);
        }
    }

    fn on_scroll(&mut self, e: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let height = self.metrics.cell.height;
        self.scroll_remainder += f32::from(e.delta.pixel_delta(height).y) / f32::from(height);
        let lines = self.scroll_remainder.trunc() as i32;
        if lines == 0 {
            return;
        }
        self.scroll_remainder -= lines as f32;
        let mode = self.mode();
        if mode.intersects(TermMode::MOUSE_MODE) && !e.modifiers.shift {
            for _ in 0..lines.unsigned_abs() {
                self.report_mouse(if lines > 0 { 64 } else { 65 }, e.position, true);
            }
        } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
            let end = if lines > 0 { b'A' } else { b'B' };
            let lead = if mode.contains(TermMode::APP_CURSOR) {
                b'O'
            } else {
                b'['
            };
            let keys = [0x1b, lead, end].repeat(lines.unsigned_abs() as usize);
            self.session.write(&keys);
        } else {
            self.session
                .emulator()
                .term
                .scroll_display(Scroll::Delta(lines));
            cx.notify();
        }
    }
}

impl EntityInputHandler for TerminalView {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let end = self.marked.encode_utf16().count();
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.marked.is_empty()).then(|| 0..self.marked.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let text = std::mem::take(&mut self.marked);
        if !text.is_empty() {
            self.input(text.as_bytes(), cx);
        }
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked.clear();
        if !text.is_empty() {
            self.input(text.as_bytes(), cx);
        }
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked = text.to_string();
        cx.notify();
    }

    /// Where the IME puts its candidate window.
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        element: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let cursor = self.session.emulator().term.grid().cursor.point;
        let cell = self.metrics.cell;
        Some(Bounds::new(
            element.origin
                + point(
                    px(PAD_LEFT) + cell.width * cursor.column.0 as f32,
                    px(PAD_TOP) + cell.height * cursor.line.0.max(0) as f32,
                ),
            cell,
        ))
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for TerminalView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        div()
            .size_full()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_scroll(cx.listener(Self::on_scroll))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, cx| draw(&view, bounds, window, cx),
                )
                .size_full(),
            )
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Style {
    fg: u32,
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
}

/// Text drawn with one shaping call: a stretch of ASCII, or a single other cell with its combining marks.
struct Piece {
    row: usize,
    col: usize,
    text: String,
    style: Style,
    ascii: bool,
}

struct Frame {
    backgrounds: Vec<(usize, usize, usize, u32)>, // row, col, cells, colour
    pieces: Vec<Piece>,
    cursor: Option<(usize, usize, CursorShape, u32)>,
    background: u32,
}

/// Copies what is on screen out of the grid, so the lock is not held while shaping.
fn snapshot(session: &Session) -> Frame {
    let emulator = session.emulator();
    let content = emulator.term.renderable_content();
    let colors = content.colors;
    let offset = content.display_offset as i32;
    let background = theme::slot(NamedColor::Background as usize, colors);
    let mut frame = Frame {
        backgrounds: Vec::new(),
        pieces: Vec::new(),
        cursor: None,
        background,
    };
    for indexed in content.display_iter {
        let cell = indexed.cell;
        let row = (indexed.point.line.0 + offset) as usize;
        let col = indexed.point.column.0;
        let flags = cell.flags;
        if flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
            continue;
        }
        let bold = flags.contains(Flags::BOLD);
        let mut fg = theme::resolve(cell.fg, colors, bold);
        let mut bg = theme::resolve(cell.bg, colors, false);
        if flags.contains(Flags::DIM) {
            fg = theme::dim(fg);
        }
        if flags.contains(Flags::INVERSE) {
            std::mem::swap(&mut fg, &mut bg);
        }
        if content.selection.is_some_and(|s| s.contains(indexed.point)) {
            bg = theme::SELECTION;
        }
        let width = if flags.contains(Flags::WIDE_CHAR) {
            2
        } else {
            1
        };
        if bg != background {
            match frame.backgrounds.last_mut() {
                Some((r, c, n, color)) if *r == row && *c + *n == col && *color == bg => {
                    *n += width
                }
                _ => frame.backgrounds.push((row, col, width, bg)),
            }
        }
        if flags.contains(Flags::HIDDEN) {
            continue;
        }
        let style = Style {
            fg,
            bold,
            italic: flags.contains(Flags::ITALIC),
            underline: flags.intersects(Flags::ALL_UNDERLINES),
            strike: flags.contains(Flags::STRIKEOUT),
        };
        let zerowidth = cell.zerowidth();
        if cell.c == ' ' && zerowidth.is_none() && !style.underline && !style.strike {
            continue;
        }
        let ascii = cell.c.is_ascii() && zerowidth.is_none();
        if ascii {
            if let Some(last) = frame.pieces.last_mut() {
                if last.ascii
                    && last.row == row
                    && last.col + last.text.len() == col
                    && last.style == style
                {
                    last.text.push(cell.c);
                    continue;
                }
            }
        }
        // SARA AM is shaped with its consonant, so that a tone mark there goes above the nikhahit and not under it
        if cell.c == '\u{e33}' {
            if let Some(last) = frame.pieces.last_mut() {
                if !last.ascii && last.row == row && last.col + 1 == col && last.style == style {
                    last.text.push(cell.c);
                    continue;
                }
            }
        }
        let mut text = String::from(if cell.c == '\t' { ' ' } else { cell.c });
        text.extend(zerowidth.into_iter().flatten());
        frame.pieces.push(Piece {
            row,
            col,
            text,
            style,
            ascii,
        });
    }
    let cursor = content.cursor;
    let row = cursor.point.line.0 + offset;
    if cursor.shape != CursorShape::Hidden && (0..session.size.rows as i32).contains(&row) {
        frame.cursor = Some((
            row as usize,
            cursor.point.column.0,
            cursor.shape,
            theme::slot(NamedColor::Cursor as usize, colors),
        ));
    }
    frame
}

fn draw(view: &Entity<TerminalView>, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    let focus = view.read(cx).focus_handle.clone();
    window.handle_input(&focus, ElementInputHandler::new(bounds, view.clone()), cx);
    let (frame, cell, marked, blink_on, has_output, cursor_point) = view.update(cx, |view, _| {
        view.bounds = bounds;
        // acknowledged once it is about to be on screen
        view.session.ack();
        let frame = snapshot(&view.session);
        let cursor = view.session.emulator().term.grid().cursor.point;
        (
            frame,
            view.metrics.cell,
            view.marked.clone(),
            view.blink_on,
            view.session.has_output,
            cursor,
        )
    });
    let origin = bounds.origin + point(px(PAD_LEFT), px(PAD_TOP));
    let at =
        |row: usize, col: usize| origin + point(cell.width * col as f32, cell.height * row as f32);
    window.paint_quad(fill(bounds, rgb(frame.background)));
    for &(row, col, cells, color) in &frame.backgrounds {
        let area = size(cell.width * cells as f32, cell.height);
        window.paint_quad(fill(Bounds::new(at(row, col), area), rgb(color)));
    }
    let focused = focus.is_focused(window) && window.is_window_active();
    let mut inverted = None;
    if let Some((row, col, shape, color)) = frame.cursor {
        let whole = Bounds::new(at(row, col), cell);
        match shape {
            // a bar that does not have the keyboard is not drawn at all, as in Arctri
            CursorShape::Beam if focused && blink_on => {
                let bar = Bounds::new(whole.origin, size(px(1.0), cell.height));
                window.paint_quad(fill(bar, rgb(color)));
            }
            CursorShape::Underline if focused && blink_on => {
                let line = Bounds::new(
                    whole.origin + point(px(0.0), cell.height - px(2.0)),
                    size(cell.width, px(2.0)),
                );
                window.paint_quad(fill(line, rgb(color)));
            }
            CursorShape::Block if focused && blink_on => {
                window.paint_quad(fill(whole, rgb(color)));
                inverted = Some((row, col));
            }
            CursorShape::Block | CursorShape::HollowBlock if !focused => {
                window.paint_quad(outline(whole, rgb(color), BorderStyle::Solid));
            }
            _ => {}
        }
    }
    let font = crate::fonts::terminal_font();
    for piece in &frame.pieces {
        let mut style = piece.style;
        if inverted == Some((piece.row, piece.col)) {
            style.fg = frame.background;
        }
        let origin = at(piece.row, piece.col);
        match piece.text.chars().next() {
            Some(c) if !piece.ascii && boxdraw::is_drawn(c) => {
                let area = Bounds::new(origin, cell);
                boxdraw::draw(c, area, rgb(style.fg).into(), window);
            }
            _ => paint_text(
                &piece.text,
                style,
                &font,
                origin,
                cell,
                piece.ascii,
                window,
                cx,
            ),
        }
    }
    if !marked.is_empty() {
        let start = at(cursor_point.line.0.max(0) as usize, cursor_point.column.0);
        let style = Style {
            fg: theme::FOREGROUND,
            bold: false,
            italic: false,
            underline: true,
            strike: false,
        };
        let cells = marked.chars().count() as f32;
        window.paint_quad(fill(
            Bounds::new(start, size(cell.width * cells, cell.height)),
            rgb(frame.background),
        ));
        paint_text(&marked, style, &font, start, cell, false, window, cx);
    }
    if has_output {
        window.on_next_frame(|_, _| bench::ready());
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_text(
    text: &str,
    style: Style,
    font: &Font,
    origin: Point<Pixels>,
    cell: Size<Pixels>,
    on_grid: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let mut font = font.clone();
    if style.bold {
        font = crate::fonts::bold_font();
    }
    if style.italic {
        font.style = FontStyle::Italic;
    }
    let color = rgb(style.fg).into();
    let run = TextRun {
        len: text.len(),
        font,
        color,
        background_color: None,
        underline: style.underline.then_some(UnderlineStyle {
            color: Some(color),
            thickness: px(1.0),
            wavy: false,
        }),
        strikethrough: style.strike.then_some(StrikethroughStyle {
            color: Some(color),
            thickness: px(1.0),
        }),
    };
    let line = window.text_system().shape_line(
        SharedString::from(text.to_string()),
        px(FONT_SIZE),
        &[run],
        on_grid.then_some(cell.width),
    );
    let result = if on_grid {
        line.paint(origin, cell.height, TextAlign::Left, None, window, cx)
    } else {
        paint_cluster(&line, origin, cell, style, window)
    };
    if let Err(e) = result {
        eprintln!("could not draw text: {e}");
    }
}

/// `ShapedLine::paint` ignores the vertical offset of a glyph, which drops the tone mark that Thai fonts stack on an upper
/// vowel (GPOS mark positioning). A cell with such a cluster is painted glyph by glyph.
fn paint_cluster(
    line: &ShapedLine,
    origin: Point<Pixels>,
    cell: Size<Pixels>,
    style: Style,
    window: &mut Window,
) -> anyhow::Result<()> {
    let baseline = origin.y + (cell.height - line.ascent - line.descent) / 2.0 + line.ascent;
    let color = rgb(style.fg).into();
    for run in &line.runs {
        for glyph in run.glyphs.iter() {
            // CoreText's y grows upwards
            let at = point(origin.x + glyph.position.x, baseline - glyph.position.y);
            if glyph.is_emoji {
                window.paint_emoji(at, run.font_id, glyph.id, line.font_size)?;
            } else {
                window.paint_glyph(at, run.font_id, glyph.id, line.font_size, color)?;
            }
        }
    }
    for (on, y) in [
        (style.underline, baseline + px(2.0)),
        (style.strike, origin.y + cell.height / 2.0),
    ] {
        if on {
            let width = line.width.max(cell.width);
            window.paint_quad(fill(
                Bounds::new(point(origin.x, y), size(width, px(1.0))),
                rgb(style.fg),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Modifiers, TestAppContext};

    /// Drives the view headlessly: a mouse drag selects and Cmd+C copies.
    #[gpui::test]
    fn drag_selects_and_cmd_c_copies_thai(cx: &mut TestAppContext) {
        let (session, events) = Session::detached(GridSize { cols: 40, rows: 5 });
        session.emulator().feed("สวัสดี ที่นี่".as_bytes());
        let metrics = Metrics {
            cell: size(px(8.0), px(16.0)),
        };
        let (view, cx) =
            cx.add_window_view(|_, cx| TerminalView::new(session, events, metrics, cx));
        let at = |x: f32| point(px(PAD_LEFT + x), px(PAD_TOP + 4.0));
        cx.simulate_mouse_down(at(1.0), MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(at(300.0), MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(at(300.0), MouseButton::Left, Modifiers::default());
        assert_eq!(
            view.read_with(cx, |view, _| view.selection_text()),
            Some("สวัสดี ที่นี่".to_string())
        );
        cx.simulate_keystrokes("cmd-c");
        assert_eq!(
            cx.read_from_clipboard().and_then(|item| item.text()),
            Some("สวัสดี ที่นี่".to_string())
        );
    }
}
