//! What `src/main/index.ts` does with the background process: whether one is wanted, taking its terminals over,
//! keeping what is needed to take them over again, and leaving or ending them on quit.

use crate::core::{Core, Machine};
use crate::log::Logger;
use crate::persistence::prefs::PrefsStore;
use crate::pty::PtyBackend;
use crate::types::SessionInfo;
use std::path::Path;
use std::sync::Arc;

#[derive(Default)]
pub(crate) struct Background {
    #[cfg(unix)]
    client: Option<Arc<crate::daemon::Client>>,
}

impl Background {
    /// The setting (or `ARCTRI_E2E_DAEMON=1`) asks for it; `ARCTRI_NO_DAEMON=1` and test runs do without.
    #[cfg(unix)]
    pub fn wanted(machine: &Machine, prefs: &PrefsStore) -> bool {
        let is_one = |name: &str| machine.env.get(name).is_some_and(|v| v == "1");
        let testing = machine.env.get("ARCTRI_E2E").is_some_and(|v| !v.is_empty());
        cfg!(unix)
            && (prefs.bool("backgroundDaemon") || is_one("ARCTRI_E2E_DAEMON"))
            && !is_one("ARCTRI_NO_DAEMON")
            && (!testing || is_one("ARCTRI_E2E_DAEMON"))
    }

    #[cfg(unix)]
    pub fn connect(
        machine: &Machine,
        prefs: &PrefsStore,
        user_data: &Path,
        logger: &Logger,
    ) -> Self {
        let Some(command) = machine
            .daemon
            .as_ref()
            .filter(|_| Self::wanted(machine, prefs))
        else {
            return Self::default();
        };
        let found = crate::daemon::connect(&crate::daemon::Connect {
            user_data,
            command,
            idle_ms: machine.env.get("ARCTRI_DAEMON_IDLE_MS").cloned(),
        });
        match found {
            Ok(client) => Self {
                client: Some(Arc::new(client)),
            },
            Err(why) => {
                logger.warn(
                    "terminals will run inside the app this time",
                    serde_json::json!({ "why": why }),
                );
                Self::default()
            }
        }
    }

    #[cfg(not(unix))]
    pub fn connect(_: &Machine, _: &PrefsStore, _: &Path, _: &Logger) -> Self {
        Self::default()
    }

    /// The terminals are held outside the app.
    pub fn holds(&self) -> bool {
        #[cfg(unix)]
        return self.client.is_some();
        #[cfg(not(unix))]
        false
    }

    pub fn backend(&self) -> Option<Arc<dyn PtyBackend>> {
        #[cfg(unix)]
        return self.client.clone().map(|c| c as Arc<dyn PtyBackend>);
        #[cfg(not(unix))]
        None
    }

    /// What the app needs to take the terminal over again.
    pub fn remember(&self, info: &SessionInfo) {
        #[cfg(unix)]
        if let (Some(client), Ok(meta)) = (&self.client, serde_json::to_value(info)) {
            client.set_meta(&info.id, meta);
        }
        #[cfg(not(unix))]
        let _ = info;
    }

    pub fn forget(&self, id: &str) {
        #[cfg(unix)]
        if let Some(client) = &self.client {
            client.forget(id);
        }
        #[cfg(not(unix))]
        let _ = id;
    }

    /// Lets go and leaves the terminals running.
    pub fn detach(&self) {
        #[cfg(unix)]
        if let Some(client) = &self.client {
            client.detach();
        }
    }

    pub fn shutdown(&self) {
        #[cfg(unix)]
        if let Some(client) = &self.client {
            client.shutdown();
        }
    }

    /// Takes over the terminals that kept running while the app was closed, before the window asks for them.
    pub fn take_over(&self, core: &Core) {
        #[cfg(unix)]
        if let Some(client) = &self.client {
            for row in client.list() {
                let stored = serde_json::from_value::<SessionInfo>(row.meta);
                let Some(stored) = stored.ok().filter(|i| i.id == row.sid) else {
                    client.forget(&row.sid); // nothing is known about it
                    continue;
                };
                if stored.has_agent() {
                    core.agent_status.watch(&stored.id, &stored.nonce);
                }
                let space = stored.space_id.clone();
                let Some(info) = core
                    .sessions
                    .adopt(stored, |events| client.adopt(&row.sid, events))
                else {
                    continue;
                };
                // its Space has it again, so its agent is not started a second time
                if let Some(space) = space {
                    core.spaces.assign_session(&info.id, &space);
                }
                core.logger.info(
                    "took over a terminal from the background process",
                    serde_json::json!({ "session": info.id, "pid": info.pid }),
                );
            }
        }
        #[cfg(not(unix))]
        let _ = core;
    }
}
