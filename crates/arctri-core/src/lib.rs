//! Everything Arctri does that is not drawing: what `src/main` does in the Electron app. No UI framework in here.
//!
//! The contract with the window is the one the Electron app already has (`src/shared/ipc/contract.ts`,
//! `src/preload/index.ts`): the same channel names, the same JSON shapes. So the React code and the preload stay as
//! they are, and the shell around them only forwards.
//!
//! Binary values are `{"$bytes": "<base64>"}`. Besides the Electron channels, the shell drives the lifecycle with
//! `shell:busyIds`, `shell:shutdown`, `shell:focus {focused}` and `shell:pageLoaded`.

use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;

pub mod agents;
pub mod attachments;
pub mod completion;
pub mod core;
mod core_agents;
mod core_daemon;
mod core_files;
mod core_spaces;
#[cfg(unix)]
pub mod daemon;
pub use core_agents::install_agent_skills;
pub mod desktop;
pub mod detect;
pub mod env_query;
pub mod file_watcher;
pub mod files;
pub mod git;
pub mod log;
pub mod osc;
pub mod persistence;
pub mod proc;
pub mod pty;
pub mod screens;
pub mod session;
pub mod shell;
pub mod shell_state;
pub mod spaces;
pub mod store;
pub mod text;
pub mod timers;
pub mod tokenize;
pub mod types;
pub mod util;
pub mod wsl;
pub mod wsl_helper;

pub use crate::core::Core;

/// How the core talks back to the window.
pub trait EventSink: Send + Sync {
    /// An event of the old `webContents.send(channel, payload)`.
    fn emit(&self, channel: &str, payload: Value);
    /// Terminal output of one session, batched. Always whole characters. The window acknowledges it with
    /// `session:ack { id, length }`, where `length` counts UTF-16 units (JavaScript's `string.length`).
    /// It may arrive before `session:create` has answered.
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

impl Core {
    pub fn new(paths: Paths, events: Arc<dyn EventSink>) -> Arc<Self> {
        Core::start(paths, events, core::Machine::default())
    }
}
