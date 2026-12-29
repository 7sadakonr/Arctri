//! One terminal: the PTY of the shared core feeding an alacritty grid.
use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi::{CursorShape, CursorStyle, Processor};
use arctri_pty_poc::{Error, Pty, SpawnOptions};
use futures::channel::mpsc::{unbounded, UnboundedReceiver, UnboundedSender};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

const SCROLLBACK: usize = 10_000;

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
    fn new(size: GridSize, events: UnboundedSender<Msg>) -> Self {
        let config = Config {
            scrolling_history: SCROLLBACK,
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

#[derive(Default)]
struct Pending {
    bytes: AtomicUsize,
    notified: AtomicBool,
}

pub struct Session {
    emulator: Arc<Mutex<Emulator>>,
    pending: Arc<Pending>,
    pty: Option<Pty>,
    pub size: GridSize,
    pub has_output: bool,
}

impl Session {
    pub fn spawn(
        command: Option<&str>,
        size: GridSize,
    ) -> Result<(Self, UnboundedReceiver<Msg>), Error> {
        let (tx, rx) = unbounded();
        let emulator = Arc::new(Mutex::new(Emulator::new(size, tx.clone())));
        let pending = Arc::new(Pending::default());
        let (emu, count, data_tx) = (emulator.clone(), pending.clone(), tx.clone());
        let pty = Pty::spawn(
            options(command, size),
            move |batch| {
                lock(&emu).feed(&batch);
                count.bytes.fetch_add(batch.len(), Ordering::SeqCst);
                if !count.notified.swap(true, Ordering::SeqCst) {
                    let _ = data_tx.unbounded_send(Msg::Output);
                }
            },
            move |code| {
                let _ = tx.unbounded_send(Msg::Exit(code));
            },
        )?;
        let session = Self {
            emulator,
            pending,
            pty: Some(pty),
            size,
            has_output: false,
        };
        Ok((session, rx))
    }

    /// A terminal without a program, for tests and for a failed spawn.
    pub fn detached(size: GridSize) -> (Self, UnboundedReceiver<Msg>) {
        let (tx, rx) = unbounded();
        let session = Self {
            emulator: Arc::new(Mutex::new(Emulator::new(size, tx))),
            pending: Arc::default(),
            pty: None,
            size,
            has_output: false,
        };
        (session, rx)
    }

    pub fn emulator(&self) -> MutexGuard<'_, Emulator> {
        lock(&self.emulator)
    }

    /// Called on [`Msg::Output`], before the grid is read, so that later output notifies again.
    pub fn output_seen(&mut self) {
        self.pending.notified.store(false, Ordering::SeqCst);
        self.has_output = true;
    }

    /// Tells the PTY that everything parsed so far has been dealt with.
    pub fn ack(&self) {
        let bytes = self.pending.bytes.swap(0, Ordering::SeqCst);
        if let (Some(pty), true) = (&self.pty, bytes > 0) {
            pty.ack(bytes);
        }
    }

    pub fn write(&mut self, data: &[u8]) {
        if let Some(pty) = &mut self.pty {
            let _ = pty.write(data); // fails only once the program is gone
        }
    }

    pub fn resize(&mut self, size: GridSize) {
        if size == self.size {
            return;
        }
        self.size = size;
        self.emulator().term.resize(size);
        if let Some(pty) = &self.pty {
            let _ = pty.resize(size.cols, size.rows);
        }
    }
}

fn lock(m: &Mutex<Emulator>) -> MutexGuard<'_, Emulator> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// `ARCTRI_BENCH_CMD` through `/bin/sh -c`, or else the login shell.
fn options(command: Option<&str>, size: GridSize) -> SpawnOptions {
    let (program, args) = match command {
        Some(c) => ("/bin/sh".to_string(), vec!["-c".to_string(), c.to_string()]),
        None => (
            std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into()),
            vec!["-l".to_string()],
        ),
    };
    let mut env = vec![
        ("TERM".to_string(), "xterm-256color".to_string()),
        ("COLORTERM".to_string(), "truecolor".to_string()),
    ];
    // an app opened from Finder has no locale, and the shell would then mangle Thai
    if ["LANG", "LC_ALL", "LC_CTYPE"]
        .iter()
        .all(|k| std::env::var_os(k).is_none())
    {
        env.push(("LANG".to_string(), "en_US.UTF-8".to_string()));
    }
    // Finder starts apps in "/"
    let cwd = std::env::current_dir()
        .ok()
        .filter(|d| d.parent().is_some())
        .map(|d| d.to_string_lossy().into_owned())
        .or_else(|| std::env::var("HOME").ok());
    SpawnOptions {
        program,
        args,
        cwd,
        env,
        cols: size.cols,
        rows: size.rows,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::index::{Column, Line};
    use std::time::{Duration, Instant};

    const SIZE: GridSize = GridSize { cols: 20, rows: 4 };

    #[test]
    fn thai_marks_stay_with_their_consonant() {
        let (session, _events) = Session::detached(SIZE);
        session.emulator().feed("ที่น้ำ".as_bytes());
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

    #[test]
    fn keeps_ten_thousand_lines_of_scrollback() {
        let (session, _events) = Session::detached(SIZE);
        session
            .emulator()
            .feed("line\r\n".repeat(12_000).as_bytes());
        assert_eq!(session.emulator().term.grid().history_size(), SCROLLBACK);
    }

    #[cfg(unix)]
    #[test]
    fn a_real_program_reaches_the_grid() {
        let (session, _events) = Session::spawn(Some("printf 'ok %s' \"$TERM\""), SIZE).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let row: String = (0..SIZE.cols as usize)
                .map(|col| session.emulator().term.grid()[Line(0)][Column(col)].c)
                .collect();
            if row.trim_end() == "ok xterm-256color" {
                break;
            }
            assert!(Instant::now() < deadline, "screen: {row:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
