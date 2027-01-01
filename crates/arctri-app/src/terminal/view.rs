//! A terminal pane: keyboard, IME, mouse, selection, clipboard and drawing of one [`Session`]. A shell with Arctri's
//! integration shows its commands as blocks above a command bar; full-screen programs and agents show the grid.
use super::attach::Attachments;
use super::attachments::paste_image_key;
use super::blocks::{Block, Status};
use super::input::{asks_attention, cluster_keeps, ThaiInput};
use super::keys;
use super::links::{self, Link};
use super::paint::{Painter, Row, Style, DRAWN};
use super::select::{self, BlockSelection, Cell};
use super::session::{now_ms, Emulator, GridSize, Msg, Session};
use super::theme::{self, TermTheme};
use crate::backend::Backend;
use crate::platform;
use crate::ui::agent_bar::AgentBar;
use crate::ui::editor::{CommandEditor, EditorEvent};
use crate::ui::theme::{palette, sz};
use alacritty_terminal::event::{Event, WindowSize};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point as GridPoint, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::term::{viewport_to_point, Config, TermMode};
use alacritty_terminal::vte::ansi::{CursorShape, CursorStyle, NamedColor};
use arctri_core::types::{
    IntegrationStatus, Presentation, SessionInfo, SessionKind, SessionState, ShellPhase,
};
use futures::channel::mpsc::UnboundedReceiver;
use futures::StreamExt;
use gpui::{
    canvas, div, fill, list, outline, point, prelude::*, px, rgb, size, App, BorderStyle, Bounds,
    ClipboardEntry, ClipboardItem, Context, ElementInputHandler, Entity, EntityInputHandler,
    EventEmitter, ExternalPaths, FocusHandle, Focusable, FollowMode, KeyDownEvent, ListAlignment,
    ListState, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    ScrollEvent, SharedString, Size, Task, UTF16Selection, Window,
};
use gpui_component::input::{Copy, Paste, SelectAll};
use serde_json::json;
use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub const FONT_SIZE: f32 = 14.0;
pub const PAD_LEFT: f32 = 8.0;
pub const PAD_TOP: f32 = 6.0;
/// Room on each side of the text of a command block (design px): list padding, border and card padding. The grid of
/// a shell with blocks keeps the same room, so the shell has one width whichever of the two shows.
pub const BLOCK_INSET: f32 = 23.0;
const BLINK: Duration = Duration::from_millis(530);
/// A caret that nothing has happened around stops blinking and stays lit. Each blink redraws the window, which was
/// most of what an idle app cost.
pub const CARET_REST: Duration = Duration::from_secs(10);

/// The carets of the input fields (the command bar, the composer, search boxes) rest like the terminal's.
pub fn rest_carets(cx: &mut App) {
    let blink = gpui_component::input::CursorBlink::default().with_idle_timeout(CARET_REST);
    gpui_component::Theme::global_mut(cx).cursor_blink = blink;
}

/// Size of one cell, rounded to device pixels as xterm does.
#[derive(Clone, Copy)]
pub struct Metrics {
    pub cell: Size<Pixels>,
    pub font_size: Pixels,
}

impl Metrics {
    pub fn measure(window: &Window, cx: &App) -> Self {
        Self::measure_at(FONT_SIZE, window, cx)
    }

    pub fn measure_at(font_size: f32, window: &Window, cx: &App) -> Self {
        let text = cx.text_system();
        let id = text.resolve_font(&crate::fonts::terminal_font());
        let scale = window.scale_factor();
        let advance = text
            .advance(id, px(font_size), 'W')
            .map_or(font_size * 0.6, |a| f32::from(a.width));
        let ascent = f32::from(text.ascent(id, px(font_size))).abs();
        let descent = f32::from(text.descent(id, px(font_size))).abs();
        Self {
            cell: size(
                px((advance * scale).floor() / scale),
                px(((ascent + descent) * scale).ceil() / scale),
            ),
            font_size: px(font_size),
        }
    }

    /// The grid that fits in `area` with `pad_x` and `pad_top` left free.
    pub fn grid(&self, area: Size<Pixels>, pad_x: f32, pad_top: f32) -> GridSize {
        let fit = |length: Pixels, pad: f32, cell: Pixels, min: u16| {
            (((f32::from(length) - pad) / f32::from(cell)).floor() as u16).max(min)
        };
        GridSize {
            cols: fit(area.width, pad_x, self.cell.width, 2),
            rows: fit(area.height, pad_top, self.cell.height, 1),
        }
    }
}

/// What the pane asks of the window around it.
pub enum TermEvent {
    /// A file path was clicked, as written, in a shell that stood in `base`.
    OpenPath { written: String, base: String },
    /// Several lines would run one by one as they are pasted: ask first.
    ConfirmPaste(String),
    /// The program wants the clipboard (OSC 52).
    Clipboard(String),
    /// Shows a changed file of the tab's repository.
    OpenChange(String),
    /// Something the agent bar asks of the window.
    Agent(AgentAction),
    /// An agent was started by typing its command into the shell.
    AgentTyped,
}

#[derive(Clone, Copy, PartialEq)]
pub enum AgentAction {
    /// The same agent again, continuing its last conversation.
    Resume,
    /// The same agent again, closing the tab that ended.
    Restart,
    Close,
    /// A plain terminal in the folder of the tab.
    OpenShell,
}

pub struct TerminalView {
    /// The selection in the output of a command block.
    pub block_selection: Option<BlockSelection>,
    selecting_block: bool,
    thai: ThaiInput,
    pub attachments: Attachments,
    agent_bar: Option<Entity<AgentBar>>,
    pub session: Session,
    pub focus_handle: FocusHandle,
    pub title: SharedString,
    /// Set by the workspace: the pane belongs to the tab on screen.
    pub visible: bool,
    /// The half of the blink cycle in which the cursor shows.
    pub blink_on: bool,
    /// The last output or input, from which the cursor's rest is counted.
    stirred: Instant,
    pub metrics: Metrics,
    /// What the pane knows of its session and the command bar; `None` in tests.
    pub pane: Option<Pane>,
    pub list: ListState,
    /// (blocks made, blocks kept) as the list last saw them.
    listed: (u64, usize),
    pub selected: Option<u64>,
    pub hovered: Option<u64>,
    /// Half-seconds since the view was made, counted while a command runs: its block shows a clock.
    pub ticks: u64,
    /// The running block whose header is scrolled off the top, as the last frame laid it out.
    pub header_off: Option<u64>,
    /// The link under the pointer while the key that follows links is held.
    pub link_hover: Option<LinkHover>,
    /// Wrapped output of finished blocks, by block and width.
    wrapped: HashMap<(u64, usize), Rc<Vec<Row>>>,
    /// Room left of the grid's text.
    pad_left: Pixels,
    /// Where the grid was last drawn.
    bounds: Bounds<Pixels>,
    /// Text the IME is still composing.
    marked: String,
    selecting: bool,
    reporting_button: Option<u8>,
    scroll_remainder: f32,
    ack_scheduled: bool,
    _reader: Task<()>,
    _blink: Task<()>,
}

pub struct Pane {
    pub info: SessionInfo,
    pub backend: Backend,
    pub editor: Entity<CommandEditor>,
}

/// The output of a block, row by row in the pane's width.
pub struct Output {
    /// The rows of a finished command; `None` while it runs, when they are read off the grid as they are needed.
    done: Option<Rc<Vec<Row>>>,
    /// The running command's first grid row, counted from the oldest row of the scrollback.
    start: usize,
    pub len: usize,
    /// The beginning was dropped by the scrollback limit.
    pub truncated: bool,
}

/// One grid row, ready to be painted.
fn grid_row(emulator: &Emulator, line: Line) -> Row {
    let cells = &emulator.term.grid()[line];
    let mut row = Row::default();
    for col in 0..emulator.term.grid().columns() {
        let cell = &cells[Column(col)];
        if cell
            .flags
            .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
        {
            continue;
        }
        let style = Style {
            fg: cell.fg,
            bg: cell.bg,
            flags: cell.flags & DRAWN,
            selected: false,
        };
        let width = if cell.flags.contains(Flags::WIDE_CHAR) {
            2
        } else {
            1
        };
        let c = if cell.c == '\t' { ' ' } else { cell.c };
        row.push(col, c, cell.zerowidth().unwrap_or_default(), style, width);
    }
    row
}

/// The link at column `column` of the grid line `at`, and the line it starts on; soft-wrapped rows between `first`
/// and `last` are one line.
fn link_in_grid(
    emulator: &Emulator,
    at: Line,
    column: usize,
    first: Line,
    last: Line,
) -> Option<(Link, Line, Range<usize>)> {
    let grid = emulator.term.grid();
    let cols = grid.columns();
    let edge = grid.last_column();
    let wrapped = |line: Line| grid[line][edge].flags.contains(Flags::WRAPLINE);
    let mut top = at;
    while top > first && at - top < 20 && wrapped(top - 1) {
        top -= 1;
    }
    let mut cells = Vec::new();
    let mut line = top;
    loop {
        for col in 0..cols {
            let cell = &grid[line][Column(col)];
            let mut text = String::new();
            if !cell.flags.intersects(Flags::WIDE_CHAR_SPACER) {
                text.push(cell.c);
                text.extend(cell.zerowidth().unwrap_or_default());
            }
            cells.push(text);
        }
        if line >= last || line - top >= 40 || !wrapped(line) {
            break;
        }
        line += 1;
    }
    let index = (at - top).0 as usize * cols + column;
    let (link, span) = link_in(&cells, index)?;
    Some((link, top, span))
}

/// Cells `from..to` of a row, counted from the start of the soft-wrapped line that holds the link.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct LinkHover {
    /// The block whose output it is in; `None` for the grid.
    pub block: Option<u64>,
    /// The row (of the block's output, or of the screen) the line starts on; the screen's can be above it.
    pub row: i32,
    pub from: usize,
    pub to: usize,
}

impl LinkHover {
    /// The columns of `row` the link covers.
    pub fn columns(&self, row: i32, cols: usize) -> Option<(usize, usize)> {
        let start = usize::try_from(row - self.row).ok()?.checked_mul(cols)?;
        let from = self.from.max(start);
        let to = self.to.min(start + cols);
        (from < to).then(|| (from - start, to - start))
    }
}

/// The cell, among `cells`, that holds the `at`-th character of their text.
fn cell_of_char(cells: &[String], at: usize) -> usize {
    let mut chars = 0;
    for (i, cell) in cells.iter().enumerate() {
        chars += cell.chars().count();
        if chars > at {
            return i;
        }
    }
    cells.len()
}

/// The link at `index` (a cell) of a line split into `cells`, and the cells it covers.
fn link_in(cells: &[String], index: usize) -> Option<(Link, Range<usize>)> {
    let at = cells.iter().take(index).map(|c| c.chars().count()).sum();
    let (link, span) = links::find_span(&cells.concat(), at)?;
    let from = cell_of_char(cells, span.start);
    let to = cell_of_char(cells, span.end.saturating_sub(1)) + 1;
    Some((link, from..to))
}

/// What the pane shows right now.
#[derive(Clone, Copy, PartialEq)]
struct Mode {
    /// Command blocks; otherwise the grid.
    blocks: bool,
    /// The command bar is up.
    typing: bool,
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
        let blink = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(BLINK).await;
            let alive = this.update(cx, |view, cx| {
                if view.visible && view.runs_a_block() {
                    view.ticks += 1;
                    // the clock shows whole seconds: redrawing more often would only cost
                    if view.ticks % 2 == 0 {
                        cx.notify();
                    }
                }
                if view.visible && !view.mode().typing && view.cursor_blinks() {
                    let resting = cx.background_executor().now() - view.stirred >= CARET_REST;
                    let on = resting || !view.blink_on;
                    if on != view.blink_on {
                        view.blink_on = on;
                        cx.notify();
                    }
                }
            });
            if alive.is_err() {
                break;
            }
        });
        let list = ListState::new(0, ListAlignment::Bottom, px(400.0));
        list.set_follow_mode(FollowMode::Tail);
        Self {
            block_selection: None,
            selecting_block: false,
            thai: ThaiInput::default(),
            attachments: Attachments::default(),
            agent_bar: None,
            session,
            pane: None,
            list,
            listed: (0, 0),
            selected: None,
            hovered: None,
            ticks: 0,
            header_off: None,
            link_hover: None,
            wrapped: HashMap::new(),
            pad_left: px(PAD_LEFT),
            focus_handle: cx.focus_handle(),
            title: "shell".into(),
            visible: false,
            blink_on: true,
            stirred: cx.background_executor().now(),
            metrics,
            bounds: Bounds::default(),
            marked: String::new(),
            selecting: false,
            reporting_button: None,
            scroll_remainder: 0.0,
            ack_scheduled: false,
            _reader: reader,
            _blink: blink,
        }
    }

    /// Gives the view its session's facts: from here on a shell with integration shows blocks.
    pub fn attach(
        &mut self,
        info: SessionInfo,
        backend: Backend,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if info.presentation == Presentation::Blocks
            && info.kind == SessionKind::Shell
            && self.session.tracker.is_none()
        {
            self.session.track(info.nonce.clone());
        }
        let editor = cx.new(|cx| CommandEditor::new(info.id.clone(), backend.clone(), window, cx));
        cx.subscribe(&editor, Self::on_editor).detach();
        self.pane = Some(Pane {
            info,
            backend,
            editor,
        });
        if let Some(pane) = &self.pane {
            let info = pane.info.clone();
            self.set_info(info, cx);
        }
    }

    pub fn set_info(&mut self, info: SessionInfo, cx: &mut Context<Self>) {
        let Some(pane) = &mut self.pane else {
            return;
        };
        // a terminal taken over after a restart has not shown its marks to this window: the core knows where it is
        if info.integration == IntegrationStatus::Active && !self.session.has_output {
            if let Some(tracker) = &mut self.session.tracker {
                tracker.resume(info.phase, now_ms());
                if tracker.sm.cwd.is_none() {
                    tracker.sm.cwd = info.cwd.as_ref().map(|c| c.path().to_string());
                }
            }
        }
        let typed = pane.info.running_agent.is_none()
            && info.running_agent.is_some()
            && info.kind != arctri_core::types::SessionKind::Agent;
        if typed {
            cx.emit(TermEvent::AgentTyped);
        }
        pane.info = info.clone();
        pane.editor
            .update(cx, |editor, cx| editor.set_info(&info, cx));
        cx.notify();
    }

    /// Font size and cursor style of the preferences.
    pub fn set_look(
        &mut self,
        font_size: f32,
        cursor_style: &str,
        scrollback: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let shape = match cursor_style {
            "block" => CursorShape::Block,
            "underline" => CursorShape::Underline,
            _ => CursorShape::Beam,
        };
        self.session.set_scrollback(scrollback);
        self.session.emulator().term.set_options(Config {
            scrolling_history: scrollback,
            default_cursor_style: CursorStyle {
                shape,
                blinking: true,
            },
            ..Config::default()
        });
        if self.metrics.font_size != px(font_size) {
            self.metrics = Metrics::measure_at(font_size, window, cx);
            self.list.remeasure();
        }
        cx.notify();
    }

    pub fn backend(&self) -> Option<&Backend> {
        self.pane.as_ref().map(|p| &p.backend)
    }

    pub fn info(&self) -> Option<&SessionInfo> {
        self.pane.as_ref().map(|p| &p.info)
    }

    fn mode(&self) -> Mode {
        let plain = Mode {
            blocks: false,
            typing: false,
        };
        let (Some(info), Some(tracker)) = (self.info(), &self.session.tracker) else {
            return plain;
        };
        if info.integration != IntegrationStatus::Active {
            return plain;
        }
        let ended = matches!(info.state, SessionState::Exited | SessionState::Failed);
        let phase = tracker.sm.phase;
        let full_screen = phase == ShellPhase::Executing
            && (info.running_agent.is_some() || self.term_mode().contains(TermMode::ALT_SCREEN));
        if full_screen || (phase == ShellPhase::Unknown && !ended) {
            return plain;
        }
        Mode {
            blocks: true,
            typing: !ended && matches!(phase, ShellPhase::Prompt | ShellPhase::Editing),
        }
    }

    pub fn blocks(&self) -> &[Block] {
        self.session.tracker.as_ref().map_or(&[], |t| &t.blocks)
    }

    /// The output of a block laid out in the pane's width.
    pub fn output_of(&mut self, ix: usize) -> Output {
        let cols = self.session.size.cols as usize;
        let none = Output {
            done: None,
            start: 0,
            len: 0,
            truncated: false,
        };
        let Some(tracker) = &self.session.tracker else {
            return none;
        };
        let Some(block) = tracker.blocks.get(ix) else {
            return none;
        };
        if block.status == Status::Running {
            let (start, end, truncated) = tracker.live_range(&self.session.emulator());
            return Output {
                done: None,
                start,
                len: end - start,
                truncated,
            };
        }
        let rows = self
            .wrapped
            .entry((block.id, cols))
            .or_insert_with(|| {
                let lines = block.output.lines.iter();
                Rc::new(lines.flat_map(|l| l.wrap(cols)).collect())
            })
            .clone();
        Output {
            len: rows.len(),
            truncated: block.output.truncated,
            done: Some(rows),
            ..none
        }
    }

    /// The rows `range` of an output. Only what is on screen is asked for: a command can have printed thousands.
    pub fn rows<'a>(&self, output: &'a Output, range: Range<usize>) -> Cow<'a, [Row]> {
        let range = range.start.min(output.len)..range.end.min(output.len);
        if let Some(rows) = &output.done {
            return Cow::Borrowed(&rows[range]);
        }
        let emulator = self.session.emulator();
        let history = emulator.term.grid().history_size() as i32;
        let line = |row: usize| Line((output.start + row) as i32 - history);
        Cow::Owned(range.map(|row| grid_row(&emulator, line(row))).collect())
    }

    /// Brings the list in step with the tracker's blocks.
    fn sync_list(&mut self) {
        let Some(tracker) = &self.session.tracker else {
            return;
        };
        let (made, len) = (tracker.made, tracker.blocks.len());
        let (seen, kept) = self.listed;
        let added = ((made - seen) as usize).min(len);
        let dropped = (kept + added).saturating_sub(len);
        if dropped > 0 {
            self.list.splice(0..dropped, 0);
        }
        if added > 0 {
            self.list.splice(len - added..len - added, added);
        }
        self.listed = (made, len);
        // only the last block can still be growing
        if len > 0 {
            self.list.remeasure_items(len - 1..len);
        }
    }

    pub fn toggle_block(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(tracker) = &mut self.session.tracker else {
            return;
        };
        let Some(ix) = tracker.blocks.iter().position(|b| b.id == id) else {
            return;
        };
        tracker.blocks[ix].collapsed = !tracker.blocks[ix].collapsed;
        self.list.remeasure_items(ix..ix + 1);
        // output opening at the bottom would otherwise land below the pane
        self.list.scroll_to_reveal_item(ix);
        cx.notify();
    }

    /// Moves the selection one block up (-1) or down (1).
    fn step_block(&mut self, step: isize, cx: &mut Context<Self>) {
        let blocks = self.blocks();
        if blocks.is_empty() {
            return;
        }
        let last = blocks.len() - 1;
        let at = blocks.iter().position(|b| Some(b.id) == self.selected);
        let next = match at {
            None if step < 0 => last,
            None => return,
            Some(at) => (at as isize + step).clamp(0, last as isize) as usize,
        };
        self.selected = Some(blocks[next].id);
        self.list.scroll_to_reveal_item(next);
        cx.notify();
    }

    fn on_editor(&mut self, _: Entity<CommandEditor>, event: &EditorEvent, cx: &mut Context<Self>) {
        match event {
            EditorEvent::Step(step) => self.step_block(*step, cx),
            EditorEvent::Toggle => {
                if let Some(id) = self.selected {
                    self.toggle_block(id, cx);
                }
            }
            EditorEvent::Clear => {
                if let Some(tracker) = &mut self.session.tracker {
                    tracker.blocks.clear();
                }
                self.listed.1 = 0;
                self.list.reset(0);
                self.wrapped.clear();
                cx.notify();
            }
            EditorEvent::Copy => self.copy(cx),
            EditorEvent::Submitted => {
                self.selected = None;
                self.block_selection = None;
                self.list.scroll_to_end();
                cx.notify();
            }
        }
    }

    /// Runs a block's command again; the command bar says so if the shell cannot take it.
    pub fn rerun(&mut self, command: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pane) = &self.pane {
            pane.editor
                .update(cx, |editor, cx| editor.send(command, false, window, cx));
        }
    }

    fn runs_a_block(&self) -> bool {
        self.blocks()
            .last()
            .is_some_and(|b| b.status == Status::Running)
    }

    /// Ctrl+C to the running command.
    pub fn interrupt(&mut self, cx: &mut Context<Self>) {
        self.input(b"\x03", cx);
    }

    /// Text the IME is composing, drawn at the cursor.
    pub fn composing(&self) -> &str {
        &self.marked
    }

    pub fn output(&mut self, chunk: &str) {
        if asks_attention(chunk) {
            self.signal_attention();
        }
        self.session.output(chunk);
    }

    /// A bell or a notification sequence is only a hint, and only an agent's tab may raise one.
    fn signal_attention(&self) {
        if let Some(pane) = self.pane.as_ref().filter(|_| self.is_agent()) {
            pane.backend
                .send("agentStatus:signal", json!({ "sessionId": pane.info.id }));
        }
    }

    pub fn is_agent(&self) -> bool {
        self.info().is_some_and(|i| i.agent_in_tab().is_some())
    }

    pub fn cursor_blinks(&self) -> bool {
        self.session.emulator().term.cursor_style().blinking
    }

    fn on_msg(&mut self, msg: Msg, cx: &mut Context<Self>) {
        match msg {
            Msg::Output => {
                self.stirred = cx.background_executor().now();
                self.sync_list();
                if self.visible {
                    cx.notify();
                }
                self.schedule_ack(cx);
                self.watch_synchronized_update(cx);
                self.track_attachments(cx);
            }
            Msg::Exit(code) => {
                self.title = format!("exited {code}").into();
                self.sync_list();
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
                let color = self
                    .term_theme(cx)
                    .slot(index, self.session.emulator().term.colors());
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
            Event::Bell => self.signal_attention(),
            // the window decides: OSC 52 is off by default
            Event::ClipboardStore(_, text) => cx.emit(TermEvent::Clipboard(text)),
            _ => {}
        }
    }

    fn term_theme(&self, cx: &App) -> TermTheme {
        let p = palette(cx);
        TermTheme::new(p.dark, p.panel)
    }

    fn term_mode(&self) -> TermMode {
        *self.session.emulator().term.mode()
    }

    /// Typed or pasted input: it ends the selection and jumps back to the live screen.
    pub fn input(&mut self, data: &[u8], cx: &mut Context<Self>) {
        {
            let mut emulator = self.session.emulator();
            emulator.term.selection = None;
            emulator.term.scroll_display(Scroll::Bottom);
        }
        self.blink_on = true;
        self.stirred = cx.background_executor().now();
        self.block_selection = None;
        if self.is_agent() {
            self.thai.feed(&String::from_utf8_lossy(data));
        }
        self.session.write(data);
        cx.notify();
    }

    /// Pastes into the program. Without bracketed paste a shell would run each line, so that is asked about.
    pub fn paste(&mut self, text: &str, cx: &mut Context<Self>) {
        let lines = text.trim_end_matches(['\r', '\n']).split(['\r', '\n']);
        let several = lines.filter(|l| !l.is_empty()).count() > 1;
        if several && !self.term_mode().contains(TermMode::BRACKETED_PASTE) {
            return cx.emit(TermEvent::ConfirmPaste(text.to_string()));
        }
        self.paste_now(text, cx);
    }

    pub fn paste_now(&mut self, text: &str, cx: &mut Context<Self>) {
        let data = if self.term_mode().contains(TermMode::BRACKETED_PASTE) {
            format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', ""))
        } else {
            text.replace("\r\n", "\r").replace('\n', "\r")
        };
        self.input(data.as_bytes(), cx);
    }

    /// Text for the person to send: into the command bar at a prompt, else pasted into the program.
    pub fn offer(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let bar = self.mode().typing;
        match self.pane.as_ref().filter(|_| bar) {
            Some(pane) => pane.editor.update(cx, |e, cx| e.insert(text, window, cx)),
            None => self.paste(text, cx),
        }
    }

    pub fn selection_text(&self) -> Option<String> {
        if let Some(text) = self.block_selection_text() {
            return Some(text);
        }
        self.session
            .emulator()
            .term
            .selection_to_string()
            .filter(|s| !s.is_empty())
    }

    fn block_selection_text(&self) -> Option<String> {
        let selection = self.block_selection.filter(|s| !s.is_empty())?;
        let block = self.blocks().iter().find(|b| b.id == selection.block)?;
        let cols = self.session.size.cols as usize;
        if block.status == super::blocks::Status::Running {
            let tracker = self.session.tracker.as_ref()?;
            let live = tracker.live(&self.session.emulator());
            return select::text(&live.lines, cols, &selection);
        }
        select::text(&block.output.lines, cols, &selection)
    }

    /// The last `lines` lines of the grid and its scrollback, as text.
    pub fn screen_text(&self, lines: usize) -> String {
        let emulator = self.session.emulator();
        let term = &emulator.term;
        let bottom = term.bottommost_line();
        let top = term.topmost_line().max(bottom - (lines.saturating_sub(1)));
        let text = term.bounds_to_string(
            GridPoint::new(top, Column(0)),
            GridPoint::new(bottom, term.last_column()),
        );
        text.trim_end().to_string()
    }

    pub fn copy(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.selection_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn select_all(&mut self, cx: &mut Context<Self>) {
        {
            let mut emulator = self.session.emulator();
            let term = &mut emulator.term;
            let top = GridPoint::new(term.topmost_line(), Column(0));
            let end = GridPoint::new(term.bottommost_line(), term.last_column());
            let mut all = Selection::new(SelectionType::Simple, top, Side::Left);
            all.update(end, Side::Right);
            term.selection = Some(all);
        }
        cx.notify();
    }

    /// Cmd+V: files and pictures on the clipboard go to an agent as attachments; everything else is text.
    pub fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        let mut files: Vec<PathBuf> = Vec::new();
        let mut picture = false;
        for entry in item.entries() {
            match entry {
                ClipboardEntry::ExternalPaths(paths) => files.extend_from_slice(paths.paths()),
                ClipboardEntry::Image(_) => picture = true,
                ClipboardEntry::String(_) => {}
            }
        }
        if !files.is_empty() {
            return self.take_files(files, cx);
        }
        if let Some(text) = item.text().filter(|t| !t.is_empty()) {
            return self.paste(&text, cx);
        }
        // the agent reads the picture from the clipboard itself, with its own paste key
        if let (true, Some(info)) = (picture, self.info()) {
            if let Some(agent) = info.agent_in_tab() {
                let key = paste_image_key(agent, &info.env);
                self.input(key.as_bytes(), cx);
                self.watch_for_paste(cx);
            }
        }
    }

    /// Files dropped on the pane or copied in the file manager: an agent gets them attached, a shell their paths.
    pub fn take_files(&mut self, files: Vec<PathBuf>, cx: &mut Context<Self>) {
        let paths: Vec<String> = files
            .iter()
            .take(100)
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        if paths.is_empty() {
            return;
        }
        if self.is_agent() {
            return self.attach_paths(paths, cx);
        }
        let text: String = paths.iter().map(|p| format!("{} ", quoted(p))).collect();
        if self.mode().typing {
            if let Some(editor) = self.pane.as_ref().map(|p| p.editor.clone()) {
                cx.defer(move |cx| {
                    let windows = cx.windows();
                    if let Some(window) = windows.first() {
                        let _ = window.update(cx, |_, window, cx| {
                            editor.update(cx, |e, cx| e.insert(&text, window, cx));
                        });
                    }
                });
            }
            return;
        }
        self.paste(&text, cx);
    }

    /// The link at a viewport cell of the grid; soft-wrapped rows are one line.
    fn grid_link(&self, position: Point<Pixels>) -> Option<(Link, LinkHover)> {
        let (point, _) = self.grid_point(position);
        let emulator = self.session.emulator();
        let term = &emulator.term;
        let (first, last) = (term.topmost_line(), term.bottommost_line());
        let (link, top, span) = link_in_grid(&emulator, point.line, point.column.0, first, last)?;
        let hover = LinkHover {
            block: None,
            row: top.0 + term.grid().display_offset() as i32,
            from: span.start,
            to: span.end,
        };
        Some((link, hover))
    }

    /// The link at a cell of a block's output.
    fn block_link(&self, block: u64, at: Cell) -> Option<(Link, Option<String>, LinkHover)> {
        let tracker = self.session.tracker.as_ref()?;
        let block = tracker.blocks.iter().find(|b| b.id == block)?;
        let cols = self.session.size.cols as usize;
        let column = at.1.min(cols.saturating_sub(1));
        let found = |link, row: i32, span: Range<usize>| {
            let hover = LinkHover {
                block: Some(block.id),
                row,
                from: span.start,
                to: span.end,
            };
            Some((link, block.cwd.clone(), hover))
        };
        // what is drawn is what is clicked: a running command's output is still in the grid, not in its block
        if block.status == Status::Running {
            let emulator = self.session.emulator();
            let (start, end, _) = tracker.live_range(&emulator);
            if at.0 >= end - start {
                return None;
            }
            let history = emulator.term.grid().history_size() as i32;
            let line = |row: usize| Line(row as i32 - history);
            let (link, top, span) = link_in_grid(
                &emulator,
                line(start + at.0),
                column,
                line(start),
                line(end - 1),
            )?;
            return found(link, top.0 - line(start).0, span);
        }
        let mut row = 0;
        for line in &block.output.lines {
            let rows = line.wrap(cols);
            if at.0 < row + rows.len() {
                let cells: Vec<String> = rows
                    .iter()
                    .flat_map(|r| select::row_cells(r, cols))
                    .collect();
                let (link, span) = link_in(&cells, (at.0 - row) * cols + column)?;
                return found(link, row as i32, span);
            }
            row += rows.len();
        }
        None
    }

    fn set_link_hover(&mut self, hover: Option<LinkHover>, cx: &mut Context<Self>) {
        if self.link_hover != hover {
            self.link_hover = hover;
            cx.notify();
        }
    }

    /// The pointer is over a cell of a block's output, the link key held or not.
    pub fn hover_block(&mut self, block: u64, cell: Cell, held: bool, cx: &mut Context<Self>) {
        let hover = held.then(|| self.block_link(block, cell)).flatten();
        self.set_link_hover(hover.map(|h| h.2), cx);
    }

    /// The pointer left the output of `block`.
    pub fn leave_block(&mut self, block: u64, cx: &mut Context<Self>) {
        if self.link_hover.is_some_and(|h| h.block == Some(block)) {
            self.set_link_hover(None, cx);
        }
    }

    /// Ctrl+click, which a Mac reports as a right click.
    fn on_right_down(&mut self, e: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !platform::control_held() {
            return;
        }
        if let Some((link, _)) = self.grid_link(e.position) {
            self.follow_link(link, None, cx);
        }
    }

    fn follow_link(&self, link: Link, base: Option<String>, cx: &mut Context<Self>) {
        match link {
            Link::Url(url) => cx.open_url(&url),
            Link::Path(written) => {
                let here = self.info().and_then(|i| i.cwd.as_ref());
                if let Some(base) = base.or_else(|| here.map(|c| c.path().to_string())) {
                    cx.emit(TermEvent::OpenPath { written, base });
                }
            }
        }
    }

    /// A press on a block's output: Cmd+click follows a link, anything else starts a selection.
    #[allow(clippy::too_many_arguments)] // one press, as the block saw it
    pub fn block_mouse_down(
        &mut self,
        block: u64,
        at: Cell,
        cell: Cell,
        row: &Row,
        clicks: usize,
        follow: bool,
        cx: &mut Context<Self>,
    ) {
        if follow {
            if let Some((link, base, _)) = self.block_link(block, cell) {
                self.follow_link(link, base, cx);
            }
            return;
        }
        self.session.emulator().term.selection = None;
        let cols = self.session.size.cols as usize;
        let (anchor, head) = match clicks {
            2 => {
                let (from, to) = select::word_at(row, cols, cell.1);
                ((cell.0, from), (cell.0, to))
            }
            3 => ((cell.0, 0), (cell.0, cols)),
            _ => (at, at),
        };
        self.block_selection = Some(BlockSelection {
            block,
            anchor,
            head,
        });
        self.selecting_block = true;
        cx.notify();
    }

    pub fn block_mouse_drag(&mut self, block: u64, at: Cell, cx: &mut Context<Self>) {
        if !self.selecting_block {
            return;
        }
        if let Some(selection) = self.block_selection.as_mut().filter(|s| s.block == block) {
            selection.head = at;
            cx.notify();
        }
    }

    pub fn block_mouse_up(&mut self) {
        self.selecting_block = false;
    }

    /// Backspace after a Thai cluster in a program that would delete all of it.
    fn thai_backspace(&mut self) -> Option<String> {
        let info = self.info()?;
        if info.agent_in_tab().is_some() {
            return self.thai.backspace();
        }
        let tracker = self.session.tracker.as_ref()?;
        if info.shell != arctri_core::types::ShellKind::Bash
            || tracker.sm.phase != ShellPhase::Editing
        {
            return None;
        }
        let emulator = self.session.emulator();
        let grid = emulator.term.grid();
        let at = grid.cursor.point;
        if emulator.term.mode().contains(TermMode::ALT_SCREEN) || at.column.0 == 0 {
            return None;
        }
        let cell = &grid[at.line][at.column - 1];
        let mut cluster = String::from(cell.c);
        cluster.extend(cell.zerowidth().unwrap_or_default());
        cluster_keeps(&cluster)
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        // keys typed into the command bar pass through here too
        if !self.focus_handle.is_focused(window) || !self.marked.is_empty() {
            return; // the IME owns the keys while it composes
        }
        let plain = !k.modifiers.control && !k.modifiers.alt && !k.modifiers.shift;
        if k.modifiers.control && !k.modifiers.platform && k.key == "g" && self.is_agent() {
            if let Some(bar) = &self.agent_bar {
                bar.update(cx, |bar, cx| bar.toggle_rich(window, cx));
                return cx.stop_propagation();
            }
        }
        if k.modifiers.platform {
            match k.key.as_str() {
                "c" => self.copy(cx),
                "v" => self.paste_clipboard(cx),
                "a" => self.select_all(cx),
                _ => return, // tab and pane chords bubble up to the workspace
            }
            cx.stop_propagation();
        } else if let Some(keeps) = (k.key == "backspace" && plain)
            .then(|| self.thai_backspace())
            .flatten()
        {
            // not through `input`: the tracker has already taken this into account
            self.session.write(format!("\x7f{keeps}").as_bytes());
            cx.stop_propagation();
        } else if let Some(bytes) = keys::encode(k, self.term_mode()) {
            self.report_agent_key(k.key.as_str(), k.modifiers.control);
            self.input(&bytes, cx);
            cx.stop_propagation();
        }
    }

    /// Esc or Ctrl+C while an agent works, Enter after it finished: the core decides what that means per agent.
    fn report_agent_key(&self, key: &str, control: bool) {
        let Some(pane) = &self.pane else {
            return;
        };
        if pane.info.agent_in_tab().is_none() {
            return;
        }
        let kind = match key {
            "escape" => "interrupt",
            "c" if control => "interrupt",
            "enter" => "submit",
            _ => return,
        };
        pane.backend.send(
            "agentStatus:input",
            json!({ "sessionId": pane.info.id, "kind": kind }),
        );
    }

    /// The viewport cell under a window position, and which half of it.
    fn cell_at(&self, position: Point<Pixels>) -> (usize, usize, Side) {
        let cell = self.metrics.cell;
        let size = self.session.size;
        let x = f32::from(position.x - self.bounds.origin.x - self.pad_left);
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
        let mode = self.term_mode();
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
        self.block_selection = None;
        if follows_links(&e.modifiers) {
            if let Some((link, _)) = self.grid_link(e.position) {
                return self.follow_link(link, None, cx);
            }
        }
        if self.term_mode().intersects(TermMode::MOUSE_MODE) && !e.modifiers.shift {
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
        let hover = follows_link_key(&e.modifiers)
            .then(|| self.grid_link(e.position))
            .flatten();
        self.set_link_hover(hover.map(|h| h.1), cx);
        if e.pressed_button != Some(MouseButton::Left) {
            self.selecting = false;
            return;
        }
        if let Some(button) = self.reporting_button {
            if self
                .term_mode()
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
        let mode = self.term_mode();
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
                    self.pad_left + cell.width * cursor.column.0 as f32,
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

impl EventEmitter<TermEvent> for TerminalView {}

/// The key that turns a click into following a link: Cmd on a Mac, Ctrl elsewhere.
pub fn follows_links(modifiers: &gpui::Modifiers) -> bool {
    if cfg!(target_os = "macos") {
        modifiers.platform
    } else {
        modifiers.control
    }
}

/// Whether a key is held that makes a click follow a link, for showing what it would open.
pub fn follows_link_key(modifiers: &gpui::Modifiers) -> bool {
    follows_links(modifiers) || (cfg!(target_os = "macos") && modifiers.control)
}

/// A path as a shell takes it: quoted when it holds anything a shell would read.
fn quoted(path: &str) -> String {
    let plain = |c: char| c.is_alphanumeric() || "/._-+,:@%=".contains(c) || c >= '\u{80}';
    if path.chars().all(plain) {
        path.to_string()
    } else {
        format!("'{}'", path.replace('\'', "'\\''"))
    }
}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mode = self.mode();
        self.sync_list();
        // the keyboard goes where typing goes: the command bar at a prompt, the program while one runs
        if let Some(pane) = &self.pane {
            if mode.typing && self.focus_handle.is_focused(window) {
                pane.editor.update(cx, |e, cx| e.focus(window, cx));
            } else if !mode.typing
                && self.focus_handle.contains_focused(window, cx)
                && !self.focus_handle.is_focused(window)
            {
                window.focus(&self.focus_handle, cx);
            }
        }
        let view = cx.entity();
        let rem = window.rem_size();
        let with_blocks = self.session.tracker.is_some();
        let inset = if with_blocks {
            sz(BLOCK_INSET).to_pixels(rem)
        } else {
            px(PAD_LEFT)
        };
        // the bar of an agent stays under its terminal
        if self.is_agent() && self.agent_bar.is_none() {
            let pane = cx.entity();
            self.agent_bar = Some(cx.new(|cx| AgentBar::new(pane, window, cx)));
        } else if !self.is_agent() {
            self.agent_bar = None;
        }
        // the whole pane, also behind the command bar: the grid keeps its size when the bar comes and goes
        let grid = canvas(
            |_, _, _| (),
            move |bounds, (), window, cx| {
                draw(&view, bounds, inset, with_blocks, !mode.blocks, window, cx)
            },
        )
        .absolute()
        .size_full();
        let terminal = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .relative()
            .flex()
            .flex_col()
            .key_context("ArctriTerminal")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key))
            .on_action(cx.listener(|view, _: &Copy, _, cx| view.copy(cx)))
            .on_action(cx.listener(|view, _: &Paste, _, cx| view.paste_clipboard(cx)))
            .on_action(cx.listener(|view, _: &SelectAll, _, cx| view.select_all(cx)))
            .when(self.link_hover.is_some_and(|h| h.block.is_none()), |s| {
                s.cursor_pointer()
            })
            // letting go of the key takes the underline away without the pointer moving
            .on_modifiers_changed(cx.listener(|view, e: &gpui::ModifiersChangedEvent, _, cx| {
                if !follows_link_key(&e.modifiers) {
                    view.set_link_hover(None, cx);
                }
            }))
            .on_drop(cx.listener(|view, files: &ExternalPaths, window, cx| {
                window.focus(&view.focus_handle, cx);
                view.take_files(files.paths().to_vec(), cx);
            }))
            .child(grid);
        let terminal = if !mode.blocks {
            terminal
                .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
                .on_mouse_down(MouseButton::Right, cx.listener(Self::on_right_down))
                .on_mouse_move(cx.listener(Self::on_mouse_move))
                .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
                .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
                .on_scroll(cx.listener(Self::on_scroll))
        } else {
            let cards = cx.entity();
            terminal
                .child(
                    div()
                        .relative()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .child(
                            list(self.list.clone(), move |ix, window, cx| {
                                crate::ui::blocks::card(&cards, ix, window, cx)
                            })
                            .flex_1()
                            .min_h_0()
                            .w_full(),
                        )
                        .children(crate::ui::blocks::sticky(self, &cx.entity(), cx)),
                )
                .children(
                    self.pane
                        .as_ref()
                        .filter(|_| mode.typing)
                        .map(|p| p.editor.clone()),
                )
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(terminal)
            .children(self.agent_bar.clone())
    }
}

/// What of the grid is on screen.
struct Frame {
    rows: Vec<Row>,
    cursor: Option<Cursor>,
    colors: Colors,
}

struct Cursor {
    row: usize,
    col: usize,
    shape: CursorShape,
}

/// Copies what is on screen out of the grid, so the lock is not held while shaping.
fn snapshot(session: &Session) -> Frame {
    let emulator = session.emulator();
    let content = emulator.term.renderable_content();
    let offset = content.display_offset as i32;
    let mut frame = Frame {
        rows: vec![Row::default(); session.size.rows as usize],
        cursor: None,
        colors: *content.colors,
    };
    for indexed in content.display_iter {
        let cell = indexed.cell;
        let row = (indexed.point.line.0 + offset) as usize;
        let flags = cell.flags;
        if flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
            continue;
        }
        let style = Style {
            fg: cell.fg,
            bg: cell.bg,
            flags: flags & DRAWN,
            selected: content.selection.is_some_and(|s| s.contains(indexed.point)),
        };
        let width = if flags.contains(Flags::WIDE_CHAR) {
            2
        } else {
            1
        };
        if let Some(line) = frame.rows.get_mut(row) {
            line.push(
                indexed.point.column.0,
                cell.c,
                cell.zerowidth().unwrap_or_default(),
                style,
                width,
            );
        }
    }
    let cursor = content.cursor;
    let row = cursor.point.line.0 + offset;
    if cursor.shape != CursorShape::Hidden && (0..session.size.rows as i32).contains(&row) {
        frame.cursor = Some(Cursor {
            row: row as usize,
            col: cursor.point.column.0,
            shape: cursor.shape,
        });
    }
    frame
}

/// The cursor at column `col` of the row at `origin`. A block shows what `row` has in that cell in the background
/// colour.
#[allow(clippy::too_many_arguments)]
pub fn paint_cursor(
    painter: &Painter,
    origin: Point<Pixels>,
    col: usize,
    row: Option<&Row>,
    shape: CursorShape,
    focused: bool,
    blink_on: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let cell = painter.cell;
    let color = painter
        .theme
        .slot(NamedColor::Cursor as usize, painter.colors);
    let at = origin + point(cell.width * col as f32, px(0.0));
    let whole = Bounds::new(at, cell);
    match shape {
        // a bar that does not have the keyboard is not drawn at all, as in Arctri
        CursorShape::Beam if focused && blink_on => {
            let bar = Bounds::new(at, size(px(1.0), cell.height));
            window.paint_quad(fill(bar, rgb(color)));
        }
        CursorShape::Underline if focused && blink_on => {
            let line = Bounds::new(
                at + point(px(0.0), cell.height - px(2.0)),
                size(cell.width, px(2.0)),
            );
            window.paint_quad(fill(line, rgb(color)));
        }
        CursorShape::Block if focused && blink_on => {
            window.paint_quad(fill(whole, rgb(color)));
            if let Some(row) = row {
                painter.inside(row, col, painter.theme.bg, origin, window, cx);
            }
        }
        CursorShape::Block | CursorShape::HollowBlock if !focused => {
            window.paint_quad(outline(whole, rgb(color), BorderStyle::Solid));
        }
        _ => {}
    }
}

/// Sizes the terminal to the pane, takes text input, acknowledges output and, when `show`, draws the grid.
fn draw(
    view: &Entity<TerminalView>,
    bounds: Bounds<Pixels>,
    inset: Pixels,
    with_blocks: bool,
    show: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let focus = view.read(cx).focus_handle.clone();
    window.handle_input(&focus, ElementInputHandler::new(bounds, view.clone()), cx);
    let theme = view.read(cx).term_theme(cx);
    // blocks leave room on both sides, a plain grid only on the left
    let pad_x = f32::from(inset) * if with_blocks { 2.0 } else { 1.0 };
    let (frame, metrics, marked, blink_on, cursor_point, link) = view.update(cx, |view, _| {
        view.bounds = bounds;
        view.pad_left = inset;
        let grid = view.metrics.grid(bounds.size, pad_x, PAD_TOP);
        view.session.resize(grid);
        // acknowledged once it is about to be on screen
        view.session.ack();
        let frame = show.then(|| snapshot(&view.session));
        let cursor = view.session.emulator().term.grid().cursor.point;
        (
            frame,
            view.metrics,
            view.marked.clone(),
            view.blink_on,
            cursor,
            view.link_hover.filter(|h| h.block.is_none()),
        )
    });
    let Some(frame) = frame else {
        return;
    };
    let cell = metrics.cell;
    let painter = Painter {
        theme,
        colors: &frame.colors,
        cell,
        font_size: metrics.font_size,
    };
    let origin = bounds.origin + point(inset, px(PAD_TOP));
    let at =
        |row: usize, col: usize| origin + point(cell.width * col as f32, cell.height * row as f32);
    let background = theme.slot(NamedColor::Background as usize, &frame.colors);
    // the panel behind already has this colour, unless the program changed it
    if background != theme.bg {
        window.paint_quad(fill(bounds, rgb(background)));
    }
    for (row, line) in frame.rows.iter().enumerate() {
        painter.row(line, at(row, 0), window, cx);
        let cols = view.read(cx).session.size.cols as usize;
        if let Some((from, to)) = link.and_then(|h| h.columns(row as i32, cols)) {
            let under = at(row, from) + point(px(0.0), cell.height - px(2.0));
            let area = size(cell.width * (to - from) as f32, px(1.0));
            window.paint_quad(fill(Bounds::new(under, area), rgb(theme.fg)));
        }
    }
    if let Some(cursor) = &frame.cursor {
        let focused = focus.is_focused(window) && window.is_window_active();
        paint_cursor(
            &painter,
            at(cursor.row, 0),
            cursor.col,
            frame.rows.get(cursor.row),
            cursor.shape,
            focused,
            blink_on,
            window,
            cx,
        );
    }
    if !marked.is_empty() {
        let start = at(cursor_point.line.0.max(0) as usize, cursor_point.column.0);
        let cells = marked.chars().count() as f32;
        window.paint_quad(fill(
            Bounds::new(start, size(cell.width * cells, cell.height)),
            rgb(background),
        ));
        painter.text(&marked, Flags::UNDERLINE, theme.fg, start, None, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Modifiers, TestAppContext};

    /// Drives the view headlessly: a mouse drag selects and Cmd+C copies.
    #[gpui::test]
    fn drag_selects_and_cmd_c_copies_thai(cx: &mut TestAppContext) {
        let (mut session, events) = Session::new(None, GridSize { cols: 40, rows: 5 }, 100);
        session.output("สวัสดี ที่นี่");
        let metrics = Metrics {
            cell: size(px(8.0), px(16.0)),
            font_size: px(14.0),
        };
        cx.update(|cx| cx.set_global(crate::ui::theme::Palette::dark()));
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

    #[gpui::test]
    fn a_cursor_nothing_happens_around_stops_blinking(cx: &mut TestAppContext) {
        let (session, events) = Session::new(None, GridSize { cols: 40, rows: 5 }, 100);
        let metrics = Metrics {
            cell: size(px(8.0), px(16.0)),
            font_size: px(14.0),
        };
        cx.update(|cx| cx.set_global(crate::ui::theme::Palette::dark()));
        let (view, cx) =
            cx.add_window_view(|_, cx| TerminalView::new(session, events, metrics, cx));
        view.update(cx, |view, _| view.visible = true);
        let redraws = Rc::new(std::cell::Cell::new(0));
        let count = redraws.clone();
        let _watch = cx.update(|_, cx| cx.observe(&view, move |_, _| count.set(count.get() + 1)));
        let pass = |cx: &mut gpui::VisualTestContext, time: Duration| {
            // the blink asks for one timer at a time
            for _ in 0..time.as_millis() / BLINK.as_millis() {
                cx.executor().advance_clock(BLINK);
                cx.run_until_parked();
            }
            redraws.replace(0)
        };
        assert!(
            pass(cx, Duration::from_secs(3)) >= 4,
            "a fresh cursor blinks"
        );
        pass(cx, CARET_REST);
        assert_eq!(pass(cx, Duration::from_secs(30)), 0);
        assert!(
            view.read_with(cx, |view, _| view.blink_on),
            "and it stays lit"
        );
        view.update(cx, |view, _| view.output("x"));
        cx.run_until_parked();
        redraws.set(0);
        assert!(pass(cx, Duration::from_secs(3)) >= 4, "output wakes it");
    }
}
