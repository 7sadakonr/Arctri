//! `src/main/spaces/screen-reader.ts`: the page has the screen, the core only the byte stream.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::mpsc::{channel, Sender};
use std::sync::Mutex;
use std::time::Duration;

type Waiting = HashMap<u64, Sender<Option<String>>>;

#[derive(Default)]
pub struct Screens {
    pending: Mutex<(u64, Waiting)>,
}

impl Screens {
    /// Asks the page (through `send`, the `screen:request` event) and waits for `screen:reply`.
    pub fn request(
        &self,
        session: &str,
        lines: u32,
        send: impl FnOnce(Value),
        timeout: Duration,
    ) -> Option<String> {
        let (tx, rx) = channel();
        let id = {
            let mut p = self.pending.lock().unwrap();
            p.0 += 1;
            let id = p.0;
            p.1.insert(id, tx);
            id
        };
        send(json!({ "requestId": id, "sessionId": session, "lines": lines }));
        let out = rx.recv_timeout(timeout).ok().flatten();
        self.pending.lock().unwrap().1.remove(&id);
        out
    }

    pub fn reply(&self, request: u64, text: Option<String>) {
        if let Some(tx) = self.pending.lock().unwrap().1.remove(&request) {
            let _ = tx.send(text);
        }
    }
}
