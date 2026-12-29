//! `daemon-server.ts`: holds terminals for the app. They keep running when the app closes, and the app finds them
//! again, each with what was on its screen. One app at a time is attached; a newer one takes over.

use super::protocol::{receive, send, FromDaemon, Row, ToDaemon, PROTOCOL};
use super::screen::Screen;
use crate::pty::{PtyBackend, PtyEvents, PtyProcess, SpawnOptions};
use crate::util::utf16_len;
use serde_json::Value;
use std::collections::HashMap;
use std::io::BufReader;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

struct Held {
    pty: Option<Arc<dyn PtyProcess>>,
    screen: Screen,
    meta: Value,
    exit: Option<i64>,
    /// The app follows this terminal's output.
    attached: bool,
    /// Sent to the app and not drawn yet.
    unacked: usize,
}

impl Held {
    /// Nobody is left to say "go on": everything counts as drawn.
    fn release(&mut self) {
        if let Some(pty) = &self.pty {
            pty.ack(self.unacked);
        }
        self.unacked = 0;
        self.attached = false;
    }
}

struct Client {
    number: u64,
    out: Sender<FromDaemon>,
    stream: UnixStream,
}

#[derive(Default)]
struct State {
    sessions: HashMap<String, Held>,
    client: Option<Client>,
    idle_since: Option<Instant>,
}

impl State {
    fn say(&self, message: FromDaemon) {
        if let Some(c) = &self.client {
            let _ = c.out.send(message);
        }
    }
}

pub struct Server {
    backend: Arc<dyn PtyBackend>,
    token: String,
    state: Mutex<State>,
    /// Told when the daemon has nothing left to do.
    end: Mutex<Sender<()>>,
}

impl Server {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Listens until it is told to shut down, or for `idle` (zero = for ever) there was no running terminal and
    /// no app. `ready` runs once the socket takes connections.
    pub fn serve(
        backend: Arc<dyn PtyBackend>,
        token: String,
        endpoint: &Path,
        idle: Duration,
        ready: impl FnOnce(),
    ) -> std::io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::remove_file(endpoint);
        let listener = UnixListener::bind(endpoint)?;
        std::fs::set_permissions(endpoint, std::fs::Permissions::from_mode(0o600))?;
        let (end, ended) = channel();
        let server = Arc::new(Self {
            backend,
            token,
            state: Mutex::default(),
            end: Mutex::new(end),
        });
        ready();
        let accepting = server.clone();
        std::thread::spawn(move || {
            for (number, stream) in listener.incoming().flatten().enumerate() {
                let server = accepting.clone();
                std::thread::spawn(move || server.connection(number as u64, stream));
            }
        });
        let tick = if idle.is_zero() {
            Duration::from_secs(3600)
        } else {
            (idle / 4).clamp(Duration::from_millis(50), Duration::from_secs(5))
        };
        while ended.recv_timeout(tick).is_err() {
            if !idle.is_zero() && server.idle_for(idle) {
                break;
            }
        }
        let mut state = server.lock();
        for held in state.sessions.values_mut() {
            if let Some(pty) = held.pty.as_ref().filter(|_| held.exit.is_none()) {
                pty.kill();
            }
        }
        let _ = std::fs::remove_file(endpoint);
        Ok(())
    }

    fn idle_for(&self, limit: Duration) -> bool {
        let mut state = self.lock();
        let busy = state.client.is_some() || state.sessions.values().any(|s| s.exit.is_none());
        if busy {
            state.idle_since = None;
            return false;
        }
        state.idle_since.get_or_insert_with(Instant::now).elapsed() >= limit
    }

    fn connection(self: Arc<Self>, number: u64, stream: UnixStream) {
        let Ok(reading) = stream.try_clone() else {
            return;
        };
        let mut input = BufReader::new(reading);
        let Some(ToDaemon::Hello { token, protocol }) = receive(&mut input) else {
            return;
        };
        let refused = if token != self.token {
            Some("token".to_string())
        } else if protocol != PROTOCOL {
            Some(format!("protocol {protocol} != {PROTOCOL}"))
        } else {
            None
        };
        let hello = FromDaemon::Hello {
            refused: refused.clone(),
            pid: std::process::id(),
        };
        let Ok(mut writing) = stream.try_clone() else {
            return;
        };
        if send(&mut writing, &hello).is_err() || refused.is_some() {
            return;
        }
        let (out, queue) = channel::<FromDaemon>();
        std::thread::spawn(move || {
            while let Ok(message) = queue.recv() {
                if send(&mut writing, &message).is_err() {
                    break;
                }
            }
        });
        {
            let mut state = self.lock();
            if let Some(old) = state.client.take() {
                let _ = old.stream.shutdown(std::net::Shutdown::Both);
            }
            state.sessions.values_mut().for_each(Held::release);
            state.client = Some(Client {
                number,
                out,
                stream,
            });
        }
        while let Some(message) = receive::<ToDaemon>(&mut input) {
            if self.lock().client.as_ref().map(|c| c.number) != Some(number) {
                break;
            }
            self.handle(message);
        }
        let mut state = self.lock();
        if state.client.as_ref().map(|c| c.number) == Some(number) {
            state.client = None;
            state.sessions.values_mut().for_each(Held::release);
        }
    }

    fn pty(&self, sid: &str) -> Option<Arc<dyn PtyProcess>> {
        self.lock().sessions.get(sid)?.pty.clone()
    }

    fn handle(self: &Arc<Self>, message: ToDaemon) {
        match message {
            ToDaemon::Hello { .. } => {}
            ToDaemon::Spawn { rid, opts } => self.spawn(rid, opts),
            ToDaemon::Write { sid, data } => {
                if let Some(pty) = self.pty(&sid) {
                    pty.write(&data);
                }
            }
            ToDaemon::Resize { sid, cols, rows } => {
                if let Some(s) = self.lock().sessions.get_mut(&sid) {
                    s.screen.resize(rows, cols);
                    if let Some(pty) = &s.pty {
                        pty.resize(cols, rows);
                    }
                }
            }
            ToDaemon::Ack { sid, length } => {
                if let Some(s) = self.lock().sessions.get_mut(&sid) {
                    s.unacked = s.unacked.saturating_sub(length);
                    if let Some(pty) = &s.pty {
                        pty.ack(length);
                    }
                }
            }
            ToDaemon::Kill { sid } => {
                if let Some(pty) = self.pty(&sid) {
                    pty.kill();
                }
            }
            ToDaemon::Forget { sid } => {
                let gone = self.lock().sessions.remove(&sid);
                if let Some(Held {
                    pty: Some(pty),
                    exit: None,
                    ..
                }) = gone
                {
                    pty.kill();
                }
            }
            ToDaemon::Meta { sid, meta } => {
                if let Some(s) = self.lock().sessions.get_mut(&sid) {
                    s.meta = meta;
                }
            }
            ToDaemon::List { rid } => {
                let state = self.lock();
                let sessions = state
                    .sessions
                    .iter()
                    .map(|(sid, s)| Row {
                        sid: sid.clone(),
                        pid: s.pty.as_ref().map_or(0, |p| p.pid()),
                        meta: s.meta.clone(),
                        exit: s.exit,
                    })
                    .collect();
                state.say(FromDaemon::List { rid, sessions });
            }
            ToDaemon::Attach { rid, sid } => self.attach(rid, sid),
            ToDaemon::Shutdown { rid } => {
                self.lock().say(FromDaemon::Done { rid });
                // the answer leaves before the process does
                std::thread::sleep(Duration::from_millis(200));
                let _ = self.end.lock().unwrap().send(());
            }
        }
    }

    /// Under one lock, so there is neither a gap nor a repeat between the screen and the output after it.
    fn attach(&self, rid: u64, sid: String) {
        let mut state = self.lock();
        let Some(s) = state.sessions.get_mut(&sid) else {
            state.say(FromDaemon::Attached {
                rid,
                sid,
                screen: None,
                pid: 0,
            });
            return;
        };
        s.release();
        s.attached = true;
        let screen = s.screen.serialize();
        let pid = s.pty.as_ref().map_or(0, |p| p.pid());
        let exit = s.exit;
        state.say(FromDaemon::Attached {
            rid,
            sid: sid.clone(),
            screen: Some(screen),
            pid,
        });
        if let Some(code) = exit {
            state.say(FromDaemon::Exit { sid, code });
        }
    }

    fn output(&self, sid: &str, data: String) {
        let mut state = self.lock();
        let connected = state.client.is_some();
        let Some(s) = state.sessions.get_mut(sid) else {
            return;
        };
        s.screen.write(&data);
        let length = utf16_len(&data);
        if !(connected && s.attached) {
            if let Some(pty) = &s.pty {
                pty.ack(length);
            }
            return;
        }
        s.unacked += length;
        state.say(FromDaemon::Data {
            sid: sid.into(),
            data,
        });
    }

    fn spawn(self: &Arc<Self>, rid: u64, opts: SpawnOptions) {
        let sid = opts.tag.clone();
        {
            let mut state = self.lock();
            if state.sessions.contains_key(&sid) {
                return state.say(FromDaemon::Failed {
                    rid,
                    message: "that terminal exists already".into(),
                });
            }
            let held = Held {
                pty: None,
                screen: Screen::new(opts.rows, opts.cols),
                meta: Value::Null,
                exit: None,
                attached: true,
                unacked: 0,
            };
            state.sessions.insert(sid.clone(), held);
        }
        // the pid is told before any output, so the app knows the terminal when its output arrives
        let (go, told) = channel::<()>();
        let (data, exit) = (self.clone(), self.clone());
        let (data_sid, exit_sid) = (sid.clone(), sid.clone());
        let mut told = Some(told);
        let events = PtyEvents {
            on_data: Box::new(move |chunk| {
                if let Some(told) = told.take() {
                    let _ = told.recv();
                }
                data.output(&data_sid, chunk);
            }),
            on_exit: Box::new(move |code| {
                let mut state = exit.lock();
                if let Some(s) = state.sessions.get_mut(&exit_sid) {
                    s.exit = Some(code);
                    state.say(FromDaemon::Exit {
                        sid: exit_sid,
                        code,
                    });
                }
            }),
        };
        let spawned = self.backend.spawn(opts, events);
        let mut state = self.lock();
        match spawned {
            Ok(pty) => {
                let pid = pty.pid();
                if let Some(s) = state.sessions.get_mut(&sid) {
                    s.pty = Some(pty.into());
                }
                state.say(FromDaemon::Spawned { rid, pid });
            }
            Err(message) => {
                state.sessions.remove(&sid);
                state.say(FromDaemon::Failed { rid, message });
            }
        }
        drop(state);
        let _ = go.send(());
    }
}
