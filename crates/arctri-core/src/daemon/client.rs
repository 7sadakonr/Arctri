//! `daemon-client.ts`: the app's side of the connection. It is a terminal backend like the native one.

use super::protocol::{receive, send, FromDaemon, Row, ToDaemon, PROTOCOL};
use crate::pty::{PtyBackend, PtyEvents, PtyProcess, SpawnOptions};
use std::collections::HashMap;
use std::io::BufReader;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

enum Output {
    Data(String),
    Exit(i64),
}

#[derive(Default)]
struct Waiting {
    /// Requests that wait for their answer.
    replies: HashMap<u64, Sender<FromDaemon>>,
    /// Where each terminal's output goes; every terminal has a thread of its own, so none holds up the others.
    terminals: HashMap<String, Sender<Output>>,
    /// The connection is gone.
    closed: bool,
}

struct Link {
    stream: Mutex<UnixStream>,
    waiting: Mutex<Waiting>,
    next: AtomicU64,
    /// Let go of on purpose: the terminals are not reported as ended.
    detached: AtomicBool,
}

impl Link {
    fn tell(&self, message: &ToDaemon) {
        let _ = send(&mut *self.stream.lock().unwrap(), message);
    }

    fn ask(&self, build: impl FnOnce(u64) -> ToDaemon) -> Option<FromDaemon> {
        let rid = self.next.fetch_add(1, Ordering::Relaxed);
        let (answer, answered) = channel();
        {
            let mut waiting = self.waiting.lock().unwrap();
            if waiting.closed {
                return None;
            }
            waiting.replies.insert(rid, answer);
        }
        self.tell(&build(rid));
        let reply = answered.recv_timeout(Duration::from_secs(15)).ok();
        self.waiting.lock().unwrap().replies.remove(&rid);
        reply
    }

    fn follow(&self, sid: &str, mut events: PtyEvents) {
        let (out, queue) = channel();
        self.waiting
            .lock()
            .unwrap()
            .terminals
            .insert(sid.into(), out);
        std::thread::spawn(move || {
            while let Ok(output) = queue.recv() {
                match output {
                    Output::Data(data) => (events.on_data)(data),
                    Output::Exit(code) => return (events.on_exit)(code),
                }
            }
        });
    }

    fn drop_terminal(&self, sid: &str) {
        self.waiting.lock().unwrap().terminals.remove(sid);
    }

    fn received(&self, message: FromDaemon) {
        let mut waiting = self.waiting.lock().unwrap();
        let rid = match &message {
            FromDaemon::Data { sid, data } => {
                if let Some(t) = waiting.terminals.get(sid) {
                    let _ = t.send(Output::Data(data.clone()));
                }
                return;
            }
            FromDaemon::Exit { sid, code } => {
                if let Some(t) = waiting.terminals.get(sid) {
                    let _ = t.send(Output::Exit(*code));
                }
                return;
            }
            FromDaemon::Attached {
                rid, sid, screen, ..
            } => {
                // queued here, ahead of the output that follows it
                if let (Some(t), Some(screen)) = (waiting.terminals.get(sid), screen) {
                    let _ = t.send(Output::Data(screen.clone()));
                }
                *rid
            }
            FromDaemon::Spawned { rid, .. }
            | FromDaemon::Failed { rid, .. }
            | FromDaemon::List { rid, .. }
            | FromDaemon::Done { rid } => *rid,
            FromDaemon::Hello { .. } => return,
        };
        if let Some(reply) = waiting.replies.remove(&rid) {
            let _ = reply.send(message);
        }
    }

    fn lost(&self) {
        let mut waiting = self.waiting.lock().unwrap();
        waiting.closed = true;
        waiting.replies.clear();
        // terminals the daemon held are gone with it, as far as this app can tell
        for (_, terminal) in waiting.terminals.drain() {
            if !self.detached.load(Ordering::SeqCst) {
                let _ = terminal.send(Output::Exit(-1));
            }
        }
    }
}

pub struct Client {
    link: Arc<Link>,
    pub daemon_pid: u32,
}

#[derive(Debug)]
pub enum Refusal {
    /// Nothing answers there.
    Nobody,
    /// A daemon is there but will not talk to this app.
    Refused(String),
}

struct Remote {
    link: Arc<Link>,
    sid: String,
    pid: u32,
}

impl PtyProcess for Remote {
    fn pid(&self) -> u32 {
        self.pid
    }
    fn write(&self, data: &str) {
        self.link.tell(&ToDaemon::Write {
            sid: self.sid.clone(),
            data: data.into(),
        });
    }
    fn resize(&self, cols: u16, rows: u16) {
        self.link.tell(&ToDaemon::Resize {
            sid: self.sid.clone(),
            cols,
            rows,
        });
    }
    fn ack(&self, length: usize) {
        self.link.tell(&ToDaemon::Ack {
            sid: self.sid.clone(),
            length,
        });
    }
    fn kill(&self) {
        self.link.tell(&ToDaemon::Kill {
            sid: self.sid.clone(),
        });
    }
}

impl Client {
    pub fn connect(endpoint: &Path, token: &str) -> Result<Self, Refusal> {
        let nobody = |_| Refusal::Nobody;
        let mut stream = UnixStream::connect(endpoint).map_err(nobody)?;
        stream
            .set_read_timeout(Some(Duration::from_millis(1500)))
            .map_err(nobody)?;
        let hello = ToDaemon::Hello {
            token: token.into(),
            protocol: PROTOCOL,
        };
        send(&mut stream, &hello).map_err(nobody)?;
        let mut input = BufReader::new(stream.try_clone().map_err(nobody)?);
        let daemon_pid = match receive::<FromDaemon>(&mut input) {
            Some(FromDaemon::Hello { refused: None, pid }) => pid,
            Some(FromDaemon::Hello {
                refused: Some(why), ..
            }) => return Err(Refusal::Refused(why)),
            _ => return Err(Refusal::Nobody),
        };
        stream.set_read_timeout(None).map_err(nobody)?;
        let link = Arc::new(Link {
            stream: Mutex::new(stream),
            waiting: Mutex::default(),
            next: AtomicU64::new(1),
            detached: AtomicBool::new(false),
        });
        let reading = link.clone();
        std::thread::spawn(move || {
            while let Some(message) = receive(&mut input) {
                reading.received(message);
            }
            reading.lost();
        });
        Ok(Self { link, daemon_pid })
    }

    pub fn list(&self) -> Vec<Row> {
        match self.link.ask(|rid| ToDaemon::List { rid }) {
            Some(FromDaemon::List { sessions, .. }) => sessions,
            _ => Vec::new(),
        }
    }

    /// Follows a terminal the daemon holds. Its screen arrives through `events` first.
    pub fn adopt(&self, sid: &str, events: PtyEvents) -> Option<Box<dyn PtyProcess>> {
        self.link.follow(sid, events);
        let reply = self.link.ask(|rid| ToDaemon::Attach {
            rid,
            sid: sid.into(),
        });
        match reply {
            Some(FromDaemon::Attached {
                screen: Some(_),
                pid,
                ..
            }) => Some(Box::new(Remote {
                link: self.link.clone(),
                sid: sid.into(),
                pid,
            })),
            _ => {
                self.link.drop_terminal(sid);
                None
            }
        }
    }

    pub fn set_meta(&self, sid: &str, meta: serde_json::Value) {
        self.link.tell(&ToDaemon::Meta {
            sid: sid.into(),
            meta,
        });
    }

    pub fn forget(&self, sid: &str) {
        self.link.tell(&ToDaemon::Forget { sid: sid.into() });
        self.link.drop_terminal(sid);
    }

    /// Stops every terminal and the daemon itself.
    pub fn shutdown(&self) {
        self.link.ask(|rid| ToDaemon::Shutdown { rid });
    }

    /// Leaves the terminals running and lets go of the connection.
    pub fn detach(&self) {
        self.link.detached.store(true, Ordering::SeqCst);
        let _ = self
            .link
            .stream
            .lock()
            .unwrap()
            .shutdown(std::net::Shutdown::Both);
    }
}

impl PtyBackend for Client {
    fn spawn(
        &self,
        options: SpawnOptions,
        events: PtyEvents,
    ) -> Result<Box<dyn PtyProcess>, String> {
        let sid = options.tag.clone();
        self.link.follow(&sid, events);
        let reply = self.link.ask(|rid| ToDaemon::Spawn { rid, opts: options });
        let failed = match reply {
            Some(FromDaemon::Spawned { pid, .. }) => {
                return Ok(Box::new(Remote {
                    link: self.link.clone(),
                    sid,
                    pid,
                }))
            }
            Some(FromDaemon::Failed { message, .. }) => message,
            _ => "the background process did not answer".into(),
        };
        self.link.drop_terminal(&sid);
        Err(failed)
    }
}
