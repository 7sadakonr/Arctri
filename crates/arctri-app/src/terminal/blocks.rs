//! `src/renderer/features/terminal/block-tracker.ts` and `snapshot.ts`: shell-integration marks in the output become
//! command blocks while the stream keeps flowing into the one real grid. The OSC parser and the prompt/command state
//! machine are the core's ports of `src/shared/osc` and `src/shared/shell`.
use super::paint::{Row, Style, DRAWN};
use super::session::Emulator;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::TermMode;
use arctri_core::osc::{parse_osc, OscTokenizer, ShellEvent};
use arctri_core::shell_state::{ShellStateMachine, Transition};
use arctri_core::types::ShellPhase;
use unicode_width::UnicodeWidthChar;

/// How many blocks one terminal keeps.
const KEEP_BLOCKS: usize = 100;
/// One logical line: grid rows that were soft-wrapped are joined, so it wraps again at any width.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StyledLine {
    pub runs: Vec<(String, Style)>,
}

impl StyledLine {
    pub fn text(&self) -> String {
        self.runs.iter().map(|(t, _)| t.as_str()).collect()
    }

    fn push(&mut self, c: char, zerowidth: &[char], style: Style) {
        match self.runs.last_mut() {
            Some((text, last)) if *last == style => {
                text.push(c);
                text.extend(zerowidth);
            }
            _ => {
                let mut text = String::from(c);
                text.extend(zerowidth);
                self.runs.push((text, style));
            }
        }
    }

    /// The rows the line takes in `cols` columns.
    pub fn wrap(&self, cols: usize) -> Vec<Row> {
        let mut rows = vec![Row::default()];
        let mut col = 0;
        for (text, style) in &self.runs {
            let mut chars = text.chars().peekable();
            while let Some(c) = chars.next() {
                let mut marks = Vec::new();
                while chars.peek().is_some_and(|m| m.width() == Some(0)) {
                    marks.extend(chars.next());
                }
                let width = c.width().unwrap_or(1).max(1);
                if col + width > cols && col > 0 {
                    rows.push(Row::default());
                    col = 0;
                }
                if let Some(row) = rows.last_mut() {
                    row.push(col, c, &marks, *style, width);
                }
                col += width;
            }
        }
        rows
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub lines: Vec<StyledLine>,
    /// Earlier output scrolled out of the terminal scrollback and is not included.
    pub truncated: bool,
}

impl Snapshot {
    pub fn text(&self) -> String {
        let lines: Vec<String> = self.lines.iter().map(StyledLine::text).collect();
        lines.join("\n")
    }

    pub fn is_empty(&self) -> bool {
        self.lines.iter().all(|l| l.runs.is_empty())
    }
}

/// Grid rows `start..end`, counted from the oldest row of the scrollback.
fn snapshot(emulator: &Emulator, start: usize, end: usize, truncated: bool) -> Snapshot {
    let grid = emulator.term.grid();
    let history = grid.history_size() as i32;
    let columns = grid.columns();
    let mut lines: Vec<StyledLine> = Vec::new();
    let mut continues = false;
    for at in start..end {
        let row = &grid[Line(at as i32 - history)];
        if !continues {
            lines.push(StyledLine::default());
        }
        continues = row[Column(columns - 1)].flags.contains(Flags::WRAPLINE) && at + 1 < end;
        let style = |col: usize| {
            let cell = &row[Column(col)];
            Style {
                fg: cell.fg,
                bg: cell.bg,
                flags: cell.flags & DRAWN,
                selected: false,
            }
        };
        // rows that continue onto the next one are full; otherwise trailing blanks are dropped
        let mut used = columns;
        if !continues {
            while used > 0 && row[Column(used - 1)].c == ' ' && !style(used - 1).filled() {
                used -= 1;
            }
        }
        let Some(line) = lines.last_mut() else {
            continue;
        };
        for col in 0..used {
            let cell = &row[Column(col)];
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            let c = if cell.c == '\t' { ' ' } else { cell.c };
            line.push(c, cell.zerowidth().unwrap_or_default(), style(col));
        }
    }
    Snapshot { lines, truncated }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Running,
    Success,
    Failed,
    Interrupted,
    Unknown,
}

#[derive(Clone, Debug)]
pub struct Block {
    pub id: u64,
    pub command: String,
    pub cwd: Option<String>,
    pub status: Status,
    pub exit_code: Option<i64>,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub used_alt_screen: bool,
    pub output: Snapshot,
    pub collapsed: bool,
}

/// Marks of one terminal and the blocks they made.
pub struct Tracker {
    nonce: String,
    pub scrollback: usize,
    osc: OscTokenizer,
    pub sm: ShellStateMachine,
    pub blocks: Vec<Block>,
    /// Grows with every new block, also when an old one is dropped.
    pub made: u64,
    /// The row where the running command's output starts.
    start: usize,
    alt_seen: bool,
}

impl Tracker {
    pub fn new(nonce: String, scrollback: usize) -> Self {
        Self {
            nonce,
            scrollback,
            osc: OscTokenizer::default(),
            sm: ShellStateMachine::default(),
            blocks: Vec::new(),
            made: 0,
            start: 0,
            alt_seen: false,
        }
    }

    /// Feeds output to the grid, stopping at every place a mark may end, so the grid holds exactly what came before
    /// the mark when it is read.
    pub fn feed(&mut self, emulator: &mut Emulator, chunk: &str, now: i64) {
        for part in chunk.split_inclusive(['\x07', '\\']) {
            emulator.feed(part.as_bytes());
            if self.sm.phase == ShellPhase::Executing
                && (emulator.term.mode().contains(TermMode::ALT_SCREEN)
                    || part.contains("\x1b[?1049h")
                    || part.contains("\x1b[?1047h"))
            {
                self.alt_seen = true;
            }
            for token in self.osc.push(part) {
                if let Some(event) = parse_osc(token.id, &token.payload, &self.nonce) {
                    self.apply(emulator, &event, now);
                }
            }
        }
    }

    fn apply(&mut self, emulator: &Emulator, event: &ShellEvent, now: i64) {
        let transition = self.sm.apply(event, now);
        self.transition(emulator, transition);
    }

    fn transition(&mut self, emulator: &Emulator, transition: Transition) {
        match transition {
            Transition::BlockStarted(command) => {
                let grid = emulator.term.grid();
                self.start = grid.history_size() + grid.cursor.point.line.0.max(0) as usize;
                self.alt_seen = emulator.term.mode().contains(TermMode::ALT_SCREEN);
                self.made += 1;
                self.blocks.push(Block {
                    id: self.made,
                    command: command.text,
                    cwd: self.sm.cwd.clone(),
                    status: Status::Running,
                    exit_code: None,
                    started_at: command.started_at,
                    ended_at: None,
                    used_alt_screen: false,
                    output: Snapshot::default(),
                    // folded: a finished command shows its one line until it is opened
                    collapsed: true,
                });
                if self.blocks.len() > KEEP_BLOCKS {
                    self.blocks.remove(0);
                }
            }
            Transition::BlockFinished {
                command,
                exit_code,
                ended_at,
            } => {
                let output = self.capture(emulator);
                let alt = self.alt_seen;
                let Some(block) = self
                    .blocks
                    .last_mut()
                    .filter(|b| b.status == Status::Running)
                else {
                    return;
                };
                // a command taken over after a restart is not told again
                if !command.text.is_empty() {
                    block.command = command.text;
                }
                block.status = match exit_code {
                    None => Status::Unknown,
                    Some(0) => Status::Success,
                    Some(130 | -1073741510) => Status::Interrupted,
                    Some(_) => Status::Failed,
                };
                block.exit_code = exit_code;
                block.ended_at = Some(ended_at);
                block.used_alt_screen = alt;
                block.output = output;
            }
            Transition::Anomaly(_) | Transition::None => {}
        }
    }

    /// The grid rows of the running command's output, counted from the oldest row of the scrollback: from where it
    /// started to the cursor, normal screen only. The last value says that the beginning was dropped.
    pub fn live_range(&self, emulator: &Emulator) -> (usize, usize, bool) {
        if emulator.term.mode().contains(TermMode::ALT_SCREEN) {
            return (0, 0, false);
        }
        let grid = emulator.term.grid();
        let history = grid.history_size();
        let cursor = grid.cursor.point;
        let cursor_row = history + cursor.line.0.max(0) as usize;
        let end = cursor_row + usize::from(cursor.column.0 > 0);
        // a full scrollback has dropped rows from the top, and the start row with them
        let truncated = self.scrollback > 0 && history >= self.scrollback;
        let start = if truncated || self.start > end {
            0
        } else {
            self.start
        };
        (start, end, truncated)
    }

    fn capture(&self, emulator: &Emulator) -> Snapshot {
        let (start, end, truncated) = self.live_range(emulator);
        snapshot(emulator, start, end, truncated)
    }

    /// The running command's output so far, all of it.
    pub fn live(&self, emulator: &Emulator) -> Snapshot {
        self.capture(emulator)
    }

    /// A terminal taken over after the app was closed and opened again: the shell is where the core says it is.
    pub fn resume(&mut self, phase: ShellPhase, now: i64) {
        if self.sm.phase == ShellPhase::Unknown {
            self.sm.resume(phase, now, "");
        }
    }

    /// Puts back the blocks a terminal had before this window showed it. When its command is still running (it
    /// was kept by the background process), the last block is that command again, or one is made for it, so that
    /// what it prints is on show.
    pub fn restore(&mut self, history: Vec<Block>) {
        self.made = history.iter().map(|b| b.id).max().unwrap_or(0);
        self.blocks = history;
        if self.sm.phase != ShellPhase::Executing {
            return;
        }
        self.start = 0;
        match self.blocks.last_mut() {
            Some(b) if b.status == Status::Unknown && b.ended_at.is_none() => {
                b.status = Status::Running;
            }
            _ => {
                self.made += 1;
                self.blocks.push(Block {
                    id: self.made,
                    command: String::new(),
                    cwd: self.sm.cwd.clone(),
                    status: Status::Running,
                    exit_code: None,
                    started_at: super::session::now_ms(),
                    ended_at: None,
                    used_alt_screen: false,
                    output: Snapshot::default(),
                    collapsed: true,
                });
            }
        }
    }

    /// The PTY closed while a command was running.
    pub fn closed(&mut self, emulator: &Emulator, now: i64) {
        let transition = self.sm.closed(now);
        self.transition(emulator, transition);
    }
}

#[cfg(test)]
mod tests {
    use super::super::session::{GridSize, Session};
    use super::*;
    use alacritty_terminal::vte::ansi::{Color, NamedColor};

    const N: &str = "nonce1";
    const CLEAR: &str = "\x1b[H\x1b[2J\x1b[3J";

    fn mark(kind: &str, extra: &str) -> String {
        format!("\x1b]133;{kind}{extra};aid={N}\x07")
    }

    fn b64(text: &str) -> String {
        const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for c in text.as_bytes().chunks(3) {
            let n = (0..3).fold(0u32, |n, i| n << 8 | u32::from(*c.get(i).unwrap_or(&0)));
            for i in 0..4 {
                if i <= c.len() {
                    out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
                } else {
                    out.push('=');
                }
            }
        }
        out
    }

    fn cmd(id: u32, text: &str) -> String {
        format!("\x1b]6973;{N};cmd;{id};{}\x07", b64(text))
    }

    fn hello() -> String {
        format!("\x1b]6973;{N};hello;zsh;5;1\x07")
    }

    /// One shell cycle as the integration scripts emit it.
    fn cycle(id: u32, text: &str, output: &str, exit: i32) -> String {
        format!(
            "{}{}$ {text}\r\n{}{CLEAR}{}{output}{}{CLEAR}",
            mark("A", ""),
            mark("B", ""),
            cmd(id, text),
            mark("C", ""),
            mark("D", &format!(";{exit}"))
        )
    }

    fn setup(cols: u16, rows: u16, scrollback: usize) -> Session {
        let size = GridSize { cols, rows };
        let (mut session, _events) = Session::new(None, size, scrollback);
        session.track(N.to_string());
        session
    }

    fn blocks(session: &Session) -> &[Block] {
        &session.tracker.as_ref().unwrap().blocks
    }

    #[test]
    fn a_command_taken_over_still_shows_what_it_prints_and_finishes_its_own_block() {
        let mut s = setup(40, 10, 1000);
        let tracker = s.tracker.as_mut().unwrap();
        tracker.resume(ShellPhase::Executing, 1);
        tracker.restore(Vec::new());
        s.output("tick 1\r\ntick 2");
        assert_eq!(blocks(&s).len(), 1);
        assert_eq!(blocks(&s)[0].status, Status::Running);
        s.output(&format!("\r\n{}", mark("D", ";0")));
        assert_eq!(blocks(&s)[0].status, Status::Success);
        assert_eq!(blocks(&s)[0].output.lines.len(), 2);
    }

    #[test]
    fn captures_output_between_c_and_d_and_folds_the_block() {
        let mut s = setup(40, 10, 1000);
        s.output(&(hello() + &cycle(1, "echo hi", "hi\r\n", 0) + &cycle(2, "bad", "boom\r\n", 1)));
        let b = blocks(&s);
        assert_eq!(b.len(), 2);
        assert_eq!(b[0].command, "echo hi");
        assert_eq!(b[0].status, Status::Success);
        assert_eq!(b[0].output.text(), "hi");
        assert_eq!((b[1].status, b[1].exit_code), (Status::Failed, Some(1)));
        assert_eq!(b[1].output.text(), "boom");
        assert!(b.iter().all(|b| b.collapsed));
    }

    #[test]
    fn output_without_a_newline_and_an_interrupt() {
        let mut s = setup(40, 10, 1000);
        s.output(&(hello() + &cycle(1, "printf x", "no-newline", 130) + &cycle(2, "c", "", 0)));
        let b = blocks(&s);
        assert_eq!(b[0].output.text(), "no-newline");
        assert_eq!(b[0].status, Status::Interrupted);
        assert!(b[1].output.is_empty());
    }

    #[test]
    fn keeps_colours_and_joins_wrapped_rows_that_wrap_again_at_any_width() {
        let mut s = setup(10, 10, 1000);
        let long = "abcdefghijklmnopqrstuvwxyz";
        let output = format!("\x1b[31mred\x1b[0m plain\r\n{long}\r\n");
        s.output(&(hello() + &cycle(1, "x", &output, 0)));
        let out = &blocks(&s)[0].output;
        assert_eq!(out.text(), format!("red plain\n{long}"));
        assert_eq!(out.lines[0].runs[0].1.fg, Color::Named(NamedColor::Red));
        assert_eq!(out.lines[1].wrap(10).len(), 3);
        assert_eq!(out.lines[1].wrap(40).len(), 1);
    }

    #[test]
    fn keeps_output_beyond_one_screen_and_says_when_it_was_cut() {
        let numbered = |n| (0..n).map(|i| format!("line {i}\r\n")).collect::<String>();
        let mut s = setup(40, 5, 1000);
        s.output(&(hello() + &cycle(1, "seq", &numbered(200), 0)));
        let out = &blocks(&s)[0].output;
        assert!(!out.truncated);
        assert_eq!(out.lines.len(), 200);
        assert_eq!(out.lines[199].text(), "line 199");

        let mut s = setup(20, 4, 10);
        s.output(&(hello() + &cycle(1, "big", &numbered(100), 0)));
        let out = &blocks(&s)[0].output;
        assert!(out.truncated);
        assert!(out.text().contains("line 99"));
    }

    #[test]
    fn thai_stays_together_also_split_across_chunks() {
        let thai = "สวัสดี น้ำ ผู้ใหญ่ ที่นี่ กำลัง ฤๅษี";
        let stream = hello() + &cycle(1, "echo ไทย", &format!("{thai}\r\n"), 0);
        let mut s = setup(60, 10, 1000);
        let chars: Vec<char> = stream.chars().collect();
        for part in chars.chunks(3) {
            s.output(&part.iter().collect::<String>());
        }
        assert_eq!(blocks(&s)[0].command, "echo ไทย");
        assert_eq!(blocks(&s)[0].output.text(), thai);
    }

    #[test]
    fn records_the_alternate_screen_and_keeps_only_the_normal_one() {
        let mut s = setup(40, 10, 1000);
        let output = "before\r\n\x1b[?1049h\x1b[HIN-VIM\x1b[?1049l";
        s.output(&(hello() + &cycle(1, "vim", output, 0)));
        assert!(blocks(&s)[0].used_alt_screen);
        assert_eq!(blocks(&s)[0].output.text(), "before");
    }

    #[test]
    fn ignores_forged_marks_and_closes_a_block_that_never_got_its_end() {
        let mut s = setup(40, 10, 1000);
        s.output(&(hello() + "\x1b]133;C;aid=wrong\x07\x1b]133;D;0;aid=wrong\x07"));
        assert!(blocks(&s).is_empty());
        s.output(
            &(mark("A", "") + &cmd(1, "exec zsh") + &mark("C", "") + "bye\r\n" + &mark("A", "")),
        );
        assert_eq!(blocks(&s)[0].status, Status::Unknown);
    }

    #[test]
    fn a_running_command_shows_its_output_so_far() {
        let mut s = setup(40, 10, 1000);
        s.output(&(hello() + &mark("A", "") + &cmd(1, "build") + CLEAR + &mark("C", "")));
        s.output("step 1\r\nstep 2");
        let tracker = s.tracker.as_ref().unwrap();
        assert_eq!(tracker.blocks[0].status, Status::Running);
        assert_eq!(tracker.live(&s.emulator()).text(), "step 1\nstep 2");
    }

    #[test]
    fn a_taken_over_shell_makes_a_block_without_a_hello() {
        let stream = cmd(1, "echo hi") + &mark("C", "") + "hi\r\n" + &mark("D", ";0");
        let mut s = setup(40, 10, 1000);
        s.output(&stream);
        assert!(blocks(&s).is_empty());
        let mut s = setup(40, 10, 1000);
        s.tracker.as_mut().unwrap().resume(ShellPhase::Editing, 0);
        s.output(&stream);
        assert_eq!(blocks(&s)[0].command, "echo hi");
    }
}
