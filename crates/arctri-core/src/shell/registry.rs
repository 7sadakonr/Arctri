//! `src/main/shell/registry.ts`: the shell profiles on offer, WSL probed without holding anything up.

use super::discovery::{self, ZshKnown};
use super::{local, wt_settings};
use crate::store::Store;
use crate::types::{EnvRef, ShellKind, ShellProfile};
use crate::wsl::{self, Distro, Wsl, WslStatus};
use serde::Serialize;
use std::sync::{Arc, Condvar, Mutex};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfilesResult {
    pub profiles: Vec<ShellProfile>,
    pub wsl: WslStatus,
    /// The profile Windows Terminal (or the login shell) starts by default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_profile_id: Option<String>,
}

#[derive(Default)]
struct State {
    windows: Vec<ShellProfile>,
    order: Vec<String>,
    wt_default: Option<String>,
    distros: Vec<Distro>,
    status: Option<WslStatus>,
    loaded: bool,
    probing: bool,
    /// The first probe started by `start_background_refresh` has finished (or none was started).
    initial_pending: bool,
}

type Discover = Box<dyn Fn() -> (Vec<ShellProfile>, Vec<String>, Option<String>) + Send + Sync>;

pub struct ProfileRegistry {
    wsl: Arc<dyn Wsl>,
    cache: Arc<Store>,
    state: Mutex<State>,
    changed: Condvar,
    discover: Discover,
}

/// The shells of this computer: (profiles, order, default).
fn discover_machine() -> (Vec<ShellProfile>, Vec<String>, Option<String>) {
    if !cfg!(windows) {
        // macOS and others: the shells of this machine stand where the Windows ones do
        let found = local::discover_local_profiles();
        let def = local::default_local_profile_id(&found, &local::user_shell());
        return (found, Vec::new(), def);
    }
    let base = discovery::discover_windows_profiles();
    match wt_settings::load_windows_terminal_profiles(&base) {
        Some(wt) => (wt.windows, wt.order, wt.default_id),
        None => (base, Vec::new(), None),
    }
}

impl ProfileRegistry {
    pub fn new(wsl: Arc<dyn Wsl>, cache: Arc<Store>) -> Arc<Self> {
        Self::with_discovery(wsl, cache, Box::new(discover_machine))
    }

    pub fn with_discovery(wsl: Arc<dyn Wsl>, cache: Arc<Store>, discover: Discover) -> Arc<Self> {
        let distros: Vec<Distro> = cache.get_as("wslDistros").unwrap_or_default();
        let status = distros
            .iter()
            .any(|d| !d.hidden)
            .then(|| WslStatus::available(&distros));
        let (windows, order, wt_default) = discover();
        Arc::new(Self {
            wsl,
            cache,
            state: Mutex::new(State {
                windows,
                order,
                wt_default,
                distros,
                status,
                ..State::default()
            }),
            changed: Condvar::new(),
            discover,
        })
    }

    /// Probes WSL on a thread of its own; `when_wsl_ready` returns when that has finished.
    pub fn start_background_refresh(self: &Arc<Self>) {
        self.state.lock().unwrap().initial_pending = true;
        let me = self.clone();
        std::thread::spawn(move || {
            me.probe_wsl();
            me.state.lock().unwrap().initial_pending = false;
            me.changed.notify_all();
        });
    }

    pub fn when_wsl_ready(&self) {
        let mut s = self.state.lock().unwrap();
        while s.initial_pending {
            s = self.changed.wait(s).unwrap();
        }
    }

    fn zsh(&self) -> ZshKnown {
        self.cache.get_as("wslZsh").unwrap_or_default()
    }

    /// One probe at a time: callers that arrive while one is running share its result.
    fn probe_wsl(&self) {
        {
            let mut s = self.state.lock().unwrap();
            if s.probing {
                while s.probing {
                    s = self.changed.wait(s).unwrap();
                }
                return;
            }
            s.probing = true;
        }
        let (status, distros) = self.wsl.list();
        let visible: Vec<Distro> = distros.into_iter().filter(|d| !d.hidden).collect();
        if status.available {
            let _ = self.cache.set("wslDistros", &visible);
            let known = self.zsh();
            // Nothing is known about zsh yet: wait for it once, so the first menu is complete.
            let first_time = visible.iter().any(|d| !known.contains_key(&d.name));
            {
                let mut s = self.state.lock().unwrap();
                s.distros = visible.clone();
                s.status = Some(status);
            }
            let (wsl, cache) = (self.wsl.clone(), self.cache.clone());
            let probe = std::thread::spawn(move || {
                discovery::probe_zsh_all(&*wsl, &visible, known, |k| {
                    let _ = cache.set("wslZsh", k);
                });
            });
            if first_time {
                let _ = probe.join();
            }
        } else {
            let gone = matches!(
                status.reason.as_deref(),
                Some("not-installed" | "disabled" | "no-distros")
            );
            let mut s = self.state.lock().unwrap();
            if gone {
                s.distros.clear();
                s.status = Some(status);
                drop(s);
                let _ = self.cache.set("wslDistros", Vec::<Distro>::new());
            } else if s.distros.is_empty() {
                // WSL did not answer: what was known stays, instead of every distribution vanishing
                s.status = Some(status);
            }
        }
        let mut s = self.state.lock().unwrap();
        s.loaded = true;
        s.probing = false;
        drop(s);
        self.changed.notify_all();
    }

    pub fn refresh(&self, refresh_wsl: bool) -> ProfilesResult {
        let loaded = self.state.lock().unwrap().loaded;
        if !refresh_wsl && !loaded {
            return self.snapshot(); // WSL not probed yet: what is known from before
        }
        let (windows, order, wt_default) = (self.discover)();
        {
            let mut s = self.state.lock().unwrap();
            s.windows = windows;
            s.order = order;
            s.wt_default = wt_default;
        }
        if refresh_wsl {
            self.probe_wsl();
        }
        self.snapshot()
    }

    pub fn snapshot(&self) -> ProfilesResult {
        let zsh = self.zsh();
        let s = self.state.lock().unwrap();
        let wsl_profiles = discovery::wsl_profiles_for(&s.distros, &wsl::exe_path(), &zsh);
        let norm = |p: &ShellProfile| match &p.env {
            EnvRef::Wsl { distro } => wt_settings::normalize_distro(distro),
            _ => String::new(),
        };
        // A Store distribution in Windows Terminal (`wslapp:ubuntu`) stands for the distribution whose name matches.
        let resolve = |id: &str| -> String {
            let Some(key) = id.strip_prefix("wslapp:") else {
                return id.to_lowercase();
            };
            let autos = || wsl_profiles.iter().filter(|p| p.auto_shell);
            autos()
                .find(|p| norm(p) == key)
                .or_else(|| autos().find(|p| norm(p).starts_with(key) || key.starts_with(&norm(p))))
                .map(|p| p.id.to_lowercase())
                .unwrap_or_else(|| id.to_string())
        };
        let order: Vec<String> = s.order.iter().map(|id| resolve(id)).collect();
        let mut profiles: Vec<ShellProfile> =
            s.windows.iter().chain(&wsl_profiles).cloned().collect();
        if !order.is_empty() {
            let at = |id: &str| order.iter().position(|o| o == id);
            // `wsl:<distro>:zsh|bash` stay right below their distribution (twice the index, plus one)
            profiles.sort_by_key(|p| {
                let id = p.id.to_lowercase();
                let parent = id.strip_suffix(":zsh").or_else(|| id.strip_suffix(":bash"));
                at(&id)
                    .map(|i| i * 2)
                    .or_else(|| parent.and_then(at).map(|i| i * 2 + 1))
                    .unwrap_or(order.len() * 2)
            });
        }
        let wanted = s.wt_default.as_deref().map(resolve);
        let default_profile_id = wanted
            .and_then(|w| profiles.iter().find(|p| p.id.to_lowercase() == w))
            .map(|p| p.id.clone())
            // reported even while the profile is not discovered yet, so the caller knows to wait for it
            .or_else(|| s.wt_default.clone());
        ProfilesResult {
            profiles,
            wsl: s
                .status
                .clone()
                .unwrap_or_else(|| WslStatus::unavailable("loading", None)),
            default_profile_id,
        }
    }

    pub fn get(&self, id: &str) -> Option<ShellProfile> {
        let profiles = self.snapshot().profiles;
        if let Some(hit) = profiles.iter().find(|p| p.id == id) {
            return Some(hit.clone());
        }
        // Ids from earlier versions (`wsl:<distro>:bash|zsh`) keep working.
        let (distro, shell) = id.strip_prefix("wsl:")?.rsplit_once(':')?;
        let kind = match shell {
            "bash" => ShellKind::Bash,
            "zsh" => ShellKind::Zsh,
            _ => return None,
        };
        let wanted = format!("wsl:{distro}").to_lowercase();
        let found = profiles.iter().find(|p| p.id.to_lowercase() == wanted)?;
        Some(ShellProfile {
            id: id.to_string(),
            label: format!("{} · {shell}", found.label),
            shell: kind,
            auto_shell: false,
            ..found.clone()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wsl::DistroState;
    use std::time::Duration;

    struct Fake(Mutex<(WslStatus, Vec<Distro>)>);
    impl Wsl for Fake {
        fn list(&self) -> (WslStatus, Vec<Distro>) {
            self.0.lock().unwrap().clone()
        }
        fn exec(&self, _: &str, _: &[&str], _: Duration) -> (i32, String) {
            (0, "yes".into())
        }
        fn to_posix(&self, _: &str, _: &str) -> Option<String> {
            None
        }
    }

    #[test]
    fn keeps_known_distributions_when_wsl_does_not_answer_and_orders_like_terminal() {
        let dir = tempfile::tempdir().unwrap();
        let ubuntu = Distro {
            name: "Ubuntu".into(),
            state: DistroState::Stopped,
            version: 2,
            is_default: true,
            hidden: false,
        };
        let fake = Arc::new(Fake(Mutex::new((
            WslStatus::available(std::slice::from_ref(&ubuntu)),
            vec![ubuntu],
        ))));
        let registry = ProfileRegistry::with_discovery(
            fake.clone(),
            Arc::new(Store::open(dir.path())),
            Box::new(|| {
                (
                    local::discover_with(|p| p == "/bin/zsh", |_| None, "/bin/zsh"),
                    vec!["wslapp:ubuntu".into(), "local:zsh".into()],
                    Some("wslapp:ubuntu".into()),
                )
            }),
        );
        assert_eq!(registry.snapshot().wsl.reason.as_deref(), Some("loading"));
        registry.start_background_refresh();
        registry.when_wsl_ready();
        let got = registry.refresh(false);
        let ids: Vec<&str> = got.profiles.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "wsl:Ubuntu",
                "wsl:Ubuntu:zsh",
                "wsl:Ubuntu:bash",
                "local:zsh"
            ]
        );
        assert_eq!(got.default_profile_id.as_deref(), Some("wsl:Ubuntu"));

        *fake.0.lock().unwrap() = (WslStatus::unavailable("error", None), vec![]);
        let again = registry.refresh(true);
        assert!(again.wsl.available);
        assert_eq!(again.profiles.len(), 4);
        *fake.0.lock().unwrap() = (WslStatus::unavailable("no-distros", None), vec![]);
        assert_eq!(registry.refresh(true).profiles.len(), 1);
        assert_eq!(registry.get("wsl:Ubuntu:zsh"), None);
    }
}
