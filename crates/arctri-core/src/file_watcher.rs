//! `src/main/files/watcher.ts`: tells the file panel which of its open folders changed, one level each, so a closed
//! `node_modules` costs nothing. A burst of events becomes one message.

use crate::files::resolve_within;
use crate::timers::Timers;
use crate::types::EnvRef;
use notify::{RecursiveMode, Watcher};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const MAX_DIRS: usize = 200;
const DEBOUNCE: Duration = Duration::from_millis(150);

type Emit = Arc<dyn Fn(&str, Vec<String>) + Send + Sync>;

#[derive(Default)]
struct Shared {
    /// Watched folder (resolved) -> the name the panel knows it by.
    dirs: HashMap<PathBuf, String>,
    pending: BTreeSet<String>,
}

struct Watched {
    watcher: notify::RecommendedWatcher,
    shared: Arc<Mutex<Shared>>,
}

pub struct FileWatcher {
    emit: Emit,
    timers: Arc<Timers>,
    sessions: Mutex<BTreeMap<String, Watched>>,
}

impl FileWatcher {
    pub fn new(emit: impl Fn(&str, Vec<String>) + Send + Sync + 'static) -> Self {
        Self {
            emit: Arc::new(emit),
            timers: Arc::new(Timers::new()),
            sessions: Mutex::default(),
        }
    }

    fn open(&self, session: &str) -> Option<Watched> {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (state, timers, emit, id) = (
            shared.clone(),
            Arc::downgrade(&self.timers),
            self.emit.clone(),
            session.to_string(),
        );
        let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            let Ok(event) = event else { return };
            if event.kind.is_access() {
                return;
            }
            let mut s = state.lock().unwrap();
            let hit: Vec<String> = event
                .paths
                .iter()
                .flat_map(|p| [Some(p.as_path()), p.parent()])
                .flatten()
                .filter_map(|p| s.dirs.get(p).cloned())
                .collect();
            if hit.is_empty() {
                return;
            }
            s.pending.extend(hit);
            drop(s);
            let Some(timers) = timers.upgrade() else {
                return;
            };
            let (state, emit, id) = (state.clone(), emit.clone(), id.clone());
            timers.set_if_absent(id.clone(), DEBOUNCE, move || {
                let dirs: Vec<String> = std::mem::take(&mut state.lock().unwrap().pending)
                    .into_iter()
                    .collect();
                if !dirs.is_empty() {
                    emit(&id, dirs);
                }
            });
        })
        .ok()?;
        Some(Watched { watcher, shared })
    }

    /// Makes `dirs` (relative to `root`) the folders being watched. `false` where watching is not used (a WSL
    /// folder is read through the network share, which does not report changes: the panel polls there).
    pub fn set_dirs(&self, session: &str, env: &EnvRef, root: &str, dirs: &[String]) -> bool {
        if matches!(env, EnvRef::Wsl { .. }) {
            self.clear(session);
            return false;
        }
        let want: HashMap<PathBuf, String> = dirs
            .iter()
            .take(MAX_DIRS)
            .filter_map(|rel| {
                let abs = resolve_within(root, rel, env.kind_name())?;
                Some((std::fs::canonicalize(abs).ok()?, rel.clone()))
            })
            .collect();
        let mut sessions = self.sessions.lock().unwrap();
        if !sessions.contains_key(session) {
            let Some(watched) = self.open(session) else {
                return false;
            };
            sessions.insert(session.to_string(), watched);
        }
        let Some(w) = sessions.get_mut(session) else {
            return false;
        };
        let have: Vec<PathBuf> = w.shared.lock().unwrap().dirs.keys().cloned().collect();
        // the lock is not held while the watcher is changed: it waits for the event thread
        w.shared.lock().unwrap().dirs = want.clone();
        for gone in have.iter().filter(|p| !want.contains_key(*p)) {
            let _ = w.watcher.unwatch(gone);
        }
        for new in want.keys().filter(|p| !have.contains(p)) {
            if w.watcher.watch(new, RecursiveMode::NonRecursive).is_err() {
                w.shared.lock().unwrap().dirs.remove(new);
            }
        }
        true
    }

    pub fn clear(&self, session: &str) {
        let watched = self.sessions.lock().unwrap().remove(session);
        self.timers.cancel(session);
        drop(watched);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_the_open_folder_that_changed() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let tx = Mutex::new(tx);
        let watcher = FileWatcher::new(move |id, dirs| {
            let _ = tx.lock().unwrap().send((id.to_string(), dirs));
        });
        let root = dir.path().to_str().unwrap();
        assert!(watcher.set_dirs(
            "s",
            &EnvRef::Local,
            root,
            &[".".into(), "sub".into(), "../x".into()]
        ));
        // the platform may still be reporting the folders' own creation
        while rx.recv_timeout(Duration::from_millis(500)).is_ok() {}
        std::fs::write(dir.path().join("sub/a"), "1").unwrap();
        let (id, dirs) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(id == "s" && dirs.contains(&"sub".to_string()), "{dirs:?}");
        watcher.clear("s");
    }
}
