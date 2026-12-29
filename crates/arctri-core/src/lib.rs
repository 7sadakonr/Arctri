//! Everything Arctri does that is not drawing: what `src/main` does in the Electron app. No UI framework in here.
//!
//! The contract with the window is the one the Electron app already has (`src/shared/ipc/contract.ts`,
//! `src/preload/index.ts`): the same channel names, the same JSON shapes. So the React code and the preload stay as
//! they are, and the shell around them only forwards.

use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;

/// How the core talks back to the window.
pub trait EventSink: Send + Sync {
    /// An event of the old `webContents.send(channel, payload)`.
    fn emit(&self, channel: &str, payload: Value);
    /// Terminal output of one session, batched. Always whole characters. The window acknowledges it with
    /// `session:ack { id, length }`, where `length` counts UTF-16 units (JavaScript's `string.length`).
    fn data(&self, session_id: &str, chunk: &str);
}

/// Where the app keeps its things.
pub struct Paths {
    /// The same folder the Electron app used (`userData`), so existing data is found.
    pub user_data: PathBuf,
    /// The files shipped with the app: `bin`, `agent-hooks`, `plugin-marketplace`, `shell-integration`.
    pub resources: PathBuf,
}

#[derive(Debug, PartialEq, Eq)]
pub enum CoreError {
    /// Not a channel the core serves (the shell may serve it: window, dialog, clipboard, ...).
    Unknown,
    /// Listed in the contract and not ported yet.
    NotPorted,
    Failed(String),
}

pub struct Core {
    pub paths: Paths,
    pub events: Arc<dyn EventSink>,
}

impl Core {
    pub fn new(paths: Paths, events: Arc<dyn EventSink>) -> Arc<Self> {
        Arc::new(Self { paths, events })
    }

    /// Serves one `ipcRenderer.invoke` or `ipcRenderer.send` (whose answer is ignored). `payload` is the single
    /// argument the preload passes, `null` when it passes none. May block: call it off the UI thread.
    pub fn invoke(&self, _channel: &str, _payload: Value) -> Result<Value, CoreError> {
        Err(CoreError::Unknown)
    }
}
