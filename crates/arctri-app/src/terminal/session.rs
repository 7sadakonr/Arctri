//! One terminal of the core, mirrored into an alacritty grid: output is parsed here, keys and sizes go back.
use super::blocks::Tracker;
use crate::backend::Backend;
use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi::{CursorShape, CursorStyle, Processor};
use futures::channel::mpsc::{unbounded, UnboundedReceiver, UnboundedSender};
use serde_json::json;
use std::sync::{Arc, Mutex, MutexGuard};

pub enum Msg {
    /// New output was parsed into the grid.
    Output,
    Term(Event),
    Exit(u32),
}

#[derive(Clone)]
pub struct Proxy(UnboundedSender<Msg>);

impl EventListener for Proxy {
    fn send_event(&self, event: Event) {
        let _ = self.0.unbounded_send(Msg::Term(event));
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct GridSize {
    pub cols: u16,
    pub rows: u16,
}

impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.rows as usize
    }
    fn screen_lines(&self) -> usize {
        self.rows as usize
    }
    fn columns(&self) -> usize {
        self.cols as usize
    }
}

pub struct Emulator {
    pub term: Term<Proxy>,
    pub parser: Processor,
}

impl Emulator {
    fn new(size: GridSize, scrollback: usize, events: UnboundedSender<Msg>) -> Self {
        let config = Config {
            scrolling_history: scrollback,
            default_cursor_style: CursorStyle {
                shape: CursorShape::Beam,
                blinking: true,
            },
            ..Config::default()
        };
        Self {
            term: Term::new(config, &size, Proxy(events)),
            parser: Processor::new(),
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        self.parser.advance(&mut self.term, bytes);
    }
}

pub struct Session {
    emulator: Arc<Mutex<Emulator>>,
    /// The core's session id and the way to it; `None` for a terminal with nothing behind it (tests).
    link: Option<(String, Backend)>,
    events: UnboundedSender<Msg>,
    /// Output parsed and not yet acknowledged, in UTF-16 units as the core counts it.
    unacked: usize,
    pub size: GridSize,
    pub has_output: bool,
    /// Command blocks of a shell that has Arctri's integration.
    pub tracker: Option<Tracker>,
    scrollback: usize,
}

impl Session {
    pub fn new(
        link: Option<(String, Backend)>,
        size: GridSize,
        scrollback: usize,
    ) -> (Self, UnboundedReceiver<Msg>) {
        let (tx, rx) = unbounded();
        let session = Self {
            emulator: Arc::new(Mutex::new(Emulator::new(size, scrollback, tx.clone()))),
            link,
            events: tx,
            unacked: 0,
            size,
            has_output: false,
            tracker: None,
            scrollback,
        };
        (session, rx)
    }

    pub fn emulator(&self) -> MutexGuard<'_, Emulator> {
        self.emulator.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Output of the program.
    pub fn output(&mut self, chunk: &str) {
        let shared = self.emulator.clone();
        let mut emulator = shared.lock().unwrap_or_else(|e| e.into_inner());
        match &mut self.tracker {
            Some(tracker) => tracker.feed(&mut emulator, chunk, now_ms()),
            None => emulator.feed(chunk.as_bytes()),
        }
        drop(emulator);
        self.unacked += chunk.encode_utf16().count();
        self.has_output = true;
        let _ = self.events.unbounded_send(Msg::Output);
    }

    /// Follows the shell-integration marks that carry `nonce`.
    pub fn track(&mut self, nonce: String) {
        self.tracker = Some(Tracker::new(nonce, self.scrollback));
    }

    pub fn set_scrollback(&mut self, scrollback: usize) {
        self.scrollback = scrollback;
        if let Some(tracker) = &mut self.tracker {
            tracker.scrollback = scrollback;
        }
    }

    pub fn exited(&mut self, code: u32) {
        let shared = self.emulator.clone();
        let emulator = shared.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(tracker) = &mut self.tracker {
            tracker.closed(&emulator, now_ms());
        }
        let _ = self.events.unbounded_send(Msg::Exit(code));
    }

    /// Tells the core that everything parsed so far has been dealt with.
    pub fn ack(&mut self) {
        let length = std::mem::take(&mut self.unacked);
        if let (Some((id, backend)), true) = (&self.link, length > 0) {
            backend.send("session:ack", json!({ "id": id, "length": length }));
        }
    }

    pub fn write(&mut self, data: &[u8]) {
        if let Some((id, backend)) = &self.link {
            let data = String::from_utf8_lossy(data);
            backend.send("session:write", json!({ "id": id, "data": data }));
        }
    }

    pub fn resize(&mut self, size: GridSize) {
        if size == self.size {
            return;
        }
        self.size = size;
        self.emulator().term.resize(size);
        if let Some((id, backend)) = &self.link {
            backend.send(
                "session:resize",
                json!({ "id": id, "cols": size.cols, "rows": size.rows }),
            );
        }
    }
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::index::{Column, Line};

    #[test]
    fn thai_marks_stay_with_their_consonant() {
        let (mut session, _events) = Session::new(None, GridSize { cols: 20, rows: 4 }, 100);
        session.output("ที่น้ำ");
        let emulator = session.emulator();
        let cell = |col| {
            let cell = &emulator.term.grid()[Line(0)][Column(col)];
            (
                cell.c,
                cell.zerowidth().map(<[char]>::to_vec).unwrap_or_default(),
            )
        };
        assert_eq!(cell(0), ('ท', vec!['ี', '่']));
        assert_eq!(cell(1), ('น', vec!['้']));
        assert_eq!(cell(2), ('ำ', vec![])); // SARA AM is a cell of its own, as in xterm
    }
}
