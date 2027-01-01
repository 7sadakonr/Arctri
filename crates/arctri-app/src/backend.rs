//! The running core and the two ways across the thread boundary: calls go to it off the UI thread, its events and
//! terminal output come back on one channel.
use arctri_core::{Core, CoreError, EventSink, Paths};
use futures::channel::{mpsc, oneshot};
use serde_json::Value;
use std::sync::mpsc as std_mpsc;
use std::sync::Arc;

pub enum Incoming {
    Event {
        channel: String,
        payload: Value,
    },
    /// Terminal output of one session.
    Data {
        id: String,
        chunk: String,
    },
}

struct Sink(mpsc::UnboundedSender<Incoming>);

impl EventSink for Sink {
    fn emit(&self, channel: &str, payload: Value) {
        let _ = self.0.unbounded_send(Incoming::Event {
            channel: channel.to_string(),
            payload,
        });
    }
    fn data(&self, session_id: &str, chunk: &str) {
        let _ = self.0.unbounded_send(Incoming::Data {
            id: session_id.to_string(),
            chunk: chunk.to_string(),
        });
    }
}

/// Channels whose effects must happen in the order they were sent.
const ORDERED: &[&str] = &[
    "session:write",
    "session:ack",
    "session:resize",
    "session:submit",
    "workspace:save",
    "workspace:saveBlocks",
    "prefs:set",
    "agentStatus:active",
    "agentStatus:input",
    "agentStatus:signal",
    "git:unsaved",
];

type Job = Box<dyn FnOnce() + Send>;
pub type Answer = Result<Value, CoreError>;

#[derive(Clone)]
pub struct Backend {
    core: Arc<Core>,
    ordered: std_mpsc::Sender<Job>,
    others: std_mpsc::Sender<Job>,
}

impl Backend {
    pub fn new(paths: Paths) -> (Self, mpsc::UnboundedReceiver<Incoming>) {
        let (tx, rx) = mpsc::unbounded();
        let core = Core::new(paths, Arc::new(Sink(tx)));
        (Self::around(core), rx)
    }

    pub(crate) fn around(core: Arc<Core>) -> Self {
        let (ordered, jobs) = std_mpsc::channel::<Job>();
        std::thread::spawn(move || jobs.into_iter().for_each(|job| job()));
        // a slow call (git, a WSL probe) must not hold up the others
        let (others, jobs) = std_mpsc::channel::<Job>();
        std::thread::spawn(move || {
            for job in jobs {
                std::thread::spawn(job);
            }
        });
        Self {
            core,
            ordered,
            others,
        }
    }

    fn queue(&self, channel: &str, job: Job) {
        let queue = if ORDERED.contains(&channel) {
            &self.ordered
        } else {
            &self.others
        };
        let _ = queue.send(job);
    }

    /// A call whose answer the caller awaits.
    pub fn call(&self, channel: &'static str, payload: Value) -> oneshot::Receiver<Answer> {
        let (tx, rx) = oneshot::channel();
        let core = self.core.clone();
        self.queue(
            channel,
            Box::new(move || {
                let _ = tx.send(core.invoke(channel, payload));
            }),
        );
        rx
    }

    /// A call nobody waits for.
    pub fn send(&self, channel: &'static str, payload: Value) {
        let core = self.core.clone();
        self.queue(
            channel,
            Box::new(move || {
                if let Err(e) = core.invoke(channel, payload) {
                    eprintln!("{channel}: {e:?}");
                }
            }),
        );
    }

    /// Types a command into a new shell once its prompt is up.
    pub fn send_when_ready(&self, id: String, command: String) {
        let core = self.core.clone();
        std::thread::spawn(move || {
            for _ in 0..40 {
                std::thread::sleep(std::time::Duration::from_millis(250));
                let payload = serde_json::json!({ "id": id, "command": command });
                match core.invoke("session:submit", payload) {
                    Ok(answer) if answer["ok"] != true => continue,
                    _ => break,
                }
            }
        });
    }

    /// Saves and lets go of the sessions. Blocks: the app is quitting.
    pub fn shutdown(&self, end_terminals: bool) {
        let payload = serde_json::json!({ "endTerminals": end_terminals });
        if let Err(e) = self.core.invoke("shell:shutdown", payload) {
            eprintln!("shutdown: {e:?}");
        }
    }
}
