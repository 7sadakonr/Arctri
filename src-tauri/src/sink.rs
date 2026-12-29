//! What the core says to the window: events and terminal output, in one ordered stream.

use arctri_core::EventSink;
use serde_json::Value;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

/// Where the stream goes: the Tauri channel of the page, or the queue of the test bridge.
pub trait Transport: Send + Sync {
    fn event(&self, channel: &str, payload: &Value);
    fn data(&self, frame: Vec<u8>);
}

/// Output held while no page is attached is capped, keeping the newest.
const MAX_QUEUED: usize = 8 * 1024 * 1024;

#[derive(Default)]
struct State {
    transport: Option<Arc<dyn Transport>>,
    backlog: VecDeque<Vec<u8>>,
    queued: usize,
}

#[derive(Default)]
pub struct Sink {
    state: Mutex<State>,
}

/// `[length of the session id][session id][UTF-8 output]`, as `src/tauri-shim/electron.ts` reads it.
fn frame(session_id: &str, chunk: &str) -> Vec<u8> {
    let id = &session_id.as_bytes()[..session_id.len().min(u8::MAX as usize)];
    let mut frame = Vec::with_capacity(1 + id.len() + chunk.len());
    frame.push(id.len() as u8);
    frame.extend_from_slice(id);
    frame.extend_from_slice(chunk.as_bytes());
    frame
}

impl Sink {
    pub fn connect(&self, transport: Arc<dyn Transport>) {
        let mut state = self.state.lock().unwrap();
        for held in state.backlog.drain(..) {
            transport.data(held);
        }
        state.queued = 0;
        state.transport = Some(transport);
    }

    pub fn disconnect(&self) {
        self.state.lock().unwrap().transport = None;
    }
}

impl EventSink for Sink {
    fn emit(&self, channel: &str, payload: Value) {
        // an event nobody listens for is dropped, as `webContents.send` does
        if let Some(transport) = &self.state.lock().unwrap().transport {
            transport.event(channel, &payload);
        }
    }

    fn data(&self, session_id: &str, chunk: &str) {
        let frame = frame(session_id, chunk);
        let mut state = self.state.lock().unwrap();
        match &state.transport {
            Some(transport) => transport.data(frame),
            None => {
                state.queued += frame.len();
                state.backlog.push_back(frame);
                while state.queued > MAX_QUEUED && state.backlog.len() > 1 {
                    let dropped = state.backlog.pop_front().map_or(0, |f| f.len());
                    state.queued -= dropped;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Seen(Mutex<Vec<Vec<u8>>>);
    impl Transport for Seen {
        fn event(&self, _: &str, _: &Value) {}
        fn data(&self, frame: Vec<u8>) {
            self.0.lock().unwrap().push(frame);
        }
    }

    #[test]
    fn output_before_the_page_attaches_is_delivered_in_order_and_capped() {
        let sink = Sink::default();
        let big = "x".repeat(MAX_QUEUED / 2);
        sink.data("a", "old");
        sink.data("a", &big);
        sink.data("a", &big);
        sink.data("b", "ก");
        let seen = Arc::new(Seen::default());
        sink.connect(seen.clone());
        sink.data("b", "live");
        let frames = seen.0.lock().unwrap();
        assert_eq!(frames.len(), 3, "the oldest two were dropped");
        assert_eq!(frames[1], [&[1, b'b'], "ก".as_bytes()].concat());
        assert_eq!(frames[2], frame("b", "live"));
    }
}
