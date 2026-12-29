//! The running core: what `src/main/index.ts` wires together, and the channels of `src/main/ipc/register.ts`.

use crate::log::Logger;
use crate::pty::{NativeBackend, PtyBackend};
use crate::session::{FinishedCommand, Options, SessionHooks, SessionManager, SubmitError};
use crate::shell::registry::ProfileRegistry;
use crate::store::Store;
use crate::types::*;
use crate::wsl::{Wsl, WslManager};
use crate::{CoreError, EventSink, Paths};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::{Arc, Weak};
use std::time::Duration;

/// The parts of the machine a test replaces.
pub struct Machine {
    pub backend: Arc<dyn PtyBackend>,
    pub wsl: Arc<dyn Wsl>,
    /// The environment new shells inherit.
    pub env: crate::shell::launch::Env,
}

impl Default for Machine {
    fn default() -> Self {
        Self {
            backend: Arc::new(NativeBackend),
            wsl: Arc::new(WslManager::default()),
            env: crate::shell::launch::process_env(),
        }
    }
}

pub struct Core {
    pub paths: Paths,
    pub events: Arc<dyn EventSink>,
    pub logger: Arc<Logger>,
    pub store: Arc<Store>,
    pub wsl: Arc<dyn Wsl>,
    pub registry: Arc<ProfileRegistry>,
    pub sessions: Arc<SessionManager>,
}

struct Hooks {
    core: Weak<Core>,
}

impl SessionHooks for Hooks {
    fn profile(&self, id: &str) -> Option<ShellProfile> {
        self.core.upgrade()?.registry.get(id)
    }
    fn to_posix(&self, distro: &str, win_path: &str) -> Option<String> {
        self.core.upgrade()?.wsl.to_posix(distro, win_path)
    }
    fn on_data(&self, id: &str, chunk: &str) {
        if let Some(core) = self.core.upgrade() {
            core.events.data(id, chunk);
        }
    }
    fn on_info(&self, info: &SessionInfo) {
        if let Some(core) = self.core.upgrade() {
            core.emit("session:changed", info);
        }
    }
    fn on_closed(&self, id: &str) {
        if let Some(core) = self.core.upgrade() {
            core.emit("session:closed", id);
        }
    }
    fn on_command(&self, _command: &FinishedCommand) {}
    fn log(&self, level: &str, msg: &str, detail: Value) {
        if let Some(core) = self.core.upgrade() {
            core.logger.write(level, msg, detail);
        }
    }
}

pub(crate) fn args<T: DeserializeOwned>(payload: Value) -> Result<T, CoreError> {
    serde_json::from_value(payload).map_err(|e| CoreError::Failed(format!("invalid request: {e}")))
}

pub(crate) fn answer(value: impl serde::Serialize) -> Result<Value, CoreError> {
    serde_json::to_value(value).map_err(|e| CoreError::Failed(e.to_string()))
}

pub(crate) fn check(ok: bool, what: &str) -> Result<(), CoreError> {
    if ok {
        Ok(())
    } else {
        Err(CoreError::Failed(format!("invalid request: {what}")))
    }
}

#[derive(Deserialize)]
pub(crate) struct Id {
    pub id: String,
}

impl Core {
    pub fn start(paths: Paths, events: Arc<dyn EventSink>, machine: Machine) -> Arc<Self> {
        let logger = Arc::new(Logger::new(&paths.user_data));
        let store = Arc::new(Store::open(&paths.user_data));
        let registry = ProfileRegistry::new(machine.wsl.clone(), store.clone());
        // Windows shells are known at once; WSL is probed in the background so it never delays the window.
        registry.start_background_refresh();
        let mut options = Options::new(paths.resources.clone());
        options.inherited = machine.env;
        Arc::new_cyclic(|weak| Core {
            sessions: SessionManager::new(
                Arc::new(Hooks { core: weak.clone() }),
                machine.backend,
                options,
            ),
            paths,
            events,
            logger,
            store,
            wsl: machine.wsl,
            registry,
        })
    }

    pub(crate) fn emit(&self, channel: &str, payload: impl serde::Serialize) {
        match serde_json::to_value(payload) {
            Ok(v) => self.events.emit(channel, v),
            Err(e) => self.logger.error(
                "event not serialised",
                json!({ "channel": channel, "error": e.to_string() }),
            ),
        }
    }

    /// Serves one `ipcRenderer.invoke` or `ipcRenderer.send` (whose answer is ignored). `payload` is the single
    /// argument the preload passes, `null` when it passes none. May block: call it off the UI thread.
    pub fn invoke(&self, channel: &str, payload: Value) -> Result<Value, CoreError> {
        match channel.split_once(':').map(|c| c.0) {
            Some("session" | "profiles") => self.sessions_channel(channel, payload),
            Some("shell" | "app") => self.app_channel(channel, payload),
            _ => Err(CoreError::Unknown),
        }
    }

    fn sessions_channel(&self, channel: &str, payload: Value) -> Result<Value, CoreError> {
        match channel {
            "profiles:list" => {
                #[derive(Deserialize, Default)]
                #[serde(rename_all = "camelCase", default)]
                struct A {
                    refresh_wsl: bool,
                    wait_wsl: bool,
                }
                let a: Option<A> = args(payload)?;
                let a = a.unwrap_or_default();
                if a.wait_wsl {
                    self.registry.when_wsl_ready();
                }
                answer(self.registry.refresh(a.refresh_wsl))
            }
            "session:create" => {
                let spec: SessionSpec = args(payload)?;
                check((2..=1000).contains(&spec.cols), "cols")?;
                check((1..=1000).contains(&spec.rows), "rows")?;
                check(
                    spec.title.as_ref().is_none_or(|t| t.chars().count() <= 80),
                    "title",
                )?;
                answer(self.sessions.create(spec).map_err(CoreError::Failed)?)
            }
            "session:close" => {
                let a: Id = args(payload)?;
                self.sessions.close(&a.id);
                Ok(Value::Null)
            }
            "session:rename" => {
                #[derive(Deserialize)]
                struct A {
                    id: String,
                    title: String,
                }
                let a: A = args(payload)?;
                self.sessions.rename(&a.id, &a.title);
                Ok(Value::Null)
            }
            "session:resize" => {
                #[derive(Deserialize)]
                struct A {
                    id: String,
                    cols: u16,
                    rows: u16,
                }
                let a: A = args(payload)?;
                check(
                    (2..=1000).contains(&a.cols) && (1..=1000).contains(&a.rows),
                    "size",
                )?;
                self.sessions.resize(&a.id, a.cols, a.rows);
                Ok(Value::Null)
            }
            "session:submit" => {
                #[derive(Deserialize)]
                struct A {
                    id: String,
                    command: String,
                }
                let a: A = args(payload)?;
                check(a.command.len() <= 400_000, "command")?;
                Ok(match self.sessions.submit_command(&a.id, &a.command) {
                    Ok(()) => json!({ "ok": true }),
                    Err(SubmitError::NotAtPrompt) => {
                        json!({ "ok": false, "reason": "not-at-prompt" })
                    }
                    Err(SubmitError::NoIntegration) => {
                        json!({ "ok": false, "reason": "no-integration" })
                    }
                })
            }
            "session:write" => {
                #[derive(Deserialize)]
                struct A {
                    id: String,
                    data: String,
                }
                let a: A = args(payload)?;
                self.sessions.write(&a.id, &a.data);
                Ok(Value::Null)
            }
            "session:ack" => {
                #[derive(Deserialize)]
                struct A {
                    id: String,
                    length: u64,
                }
                let a: A = args(payload)?;
                self.sessions
                    .ack(&a.id, usize::try_from(a.length).unwrap_or(usize::MAX));
                Ok(Value::Null)
            }
            "session:list" => answer(self.sessions.list()),
            "session:saved" => Ok(json!([])),
            _ => Err(CoreError::Unknown),
        }
    }

    fn app_channel(&self, channel: &str, _payload: Value) -> Result<Value, CoreError> {
        match channel {
            "shell:busyIds" => answer(self.sessions.busy_ids()),
            "shell:shutdown" => {
                self.shutdown();
                Ok(Value::Null)
            }
            "shell:focus" | "shell:pageLoaded" => Ok(Value::Null),
            "app:logTail" => answer(self.logger.tail(200)),
            _ => Err(CoreError::Unknown),
        }
    }

    /// The app is quitting: the sessions are ended and waited for.
    pub fn shutdown(&self) {
        self.sessions.close_all(Duration::from_secs(5));
    }
}

#[cfg(all(test, unix))]
#[path = "core_tests.rs"]
mod tests;
