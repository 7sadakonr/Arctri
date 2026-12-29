//! `update:*`. Nothing is replaced in place yet: the page offers the release page (`canAutoInstall` is false), as the
//! Electron app does on a Mac.

use crate::state::App;
use semver::Version;
use serde_json::{json, Value};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Manager};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

const RELEASES: &str = "https://github.com/7sadakonr/Arctri/releases";
const FEED: &str = "https://api.github.com/repos/7sadakonr/Arctri/releases?per_page=30";
const FIRST_CHECK: Duration = Duration::from_secs(30);
const INTERVAL: Duration = Duration::from_secs(6 * 3600);

struct Inner {
    phase: Value,
    channel: &'static str,
    auto_check: bool,
    last_checked: Option<u64>,
}

pub struct Updates {
    current: String,
    inner: Mutex<Inner>,
}

/// A version with a prerelease part follows the beta channel until the user picks one.
fn default_channel(version: &str) -> &'static str {
    if version.contains('-') {
        "beta"
    } else {
        "stable"
    }
}

/// `ARCTRI_UPDATE_FAKE` in an end-to-end build: no network, a version that does not exist.
fn fake() -> Option<String> {
    if cfg!(not(feature = "e2e")) {
        return None;
    }
    std::env::var("ARCTRI_UPDATE_FAKE").ok()
}

/// Windows, or a test showing the Windows page.
fn windows() -> bool {
    cfg!(windows)
        || (cfg!(feature = "e2e")
            && std::env::var("ARCTRI_E2E_PLATFORM").is_ok_and(|p| p == "win32"))
}

/// The newest release of the channel that is newer than `current`.
fn newest(releases: &Value, current: &str, beta: bool) -> Option<String> {
    let current = Version::parse(current).ok()?;
    releases
        .as_array()?
        .iter()
        .filter(|r| r["draft"] != json!(true))
        .filter(|r| beta || r["prerelease"] != json!(true))
        .filter_map(|r| Version::parse(r["tag_name"].as_str()?.trim_start_matches('v')).ok())
        .filter(|v| *v > current)
        .max()
        .map(|v| v.to_string())
}

fn fetch(current: &str, beta: bool) -> Result<Option<String>, (&'static str, String)> {
    if let Some(mode) = fake() {
        return match mode.as_str() {
            "error" => Err(("offline", "getaddrinfo ENOTFOUND github.com".into())),
            "available" | "slow" => Ok(Some("99.0.0".into())),
            _ => Ok(None),
        };
    }
    let failed = |e: ureq::Error| {
        let code = match &e {
            ureq::Error::StatusCode(404) => "not-found",
            ureq::Error::Timeout(_) => "timeout",
            ureq::Error::HostNotFound | ureq::Error::ConnectionFailed | ureq::Error::Io(_) => {
                "offline"
            }
            _ => "unknown",
        };
        (code, e.to_string())
    };
    let tls = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    let releases: Value = ureq::get(FEED)
        .config()
        .tls_config(tls)
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .header("User-Agent", "Arctri")
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(failed)?
        .body_mut()
        .read_json()
        .map_err(failed)?;
    Ok(newest(&releases, current, beta))
}

impl Updates {
    pub fn new(current: String) -> Self {
        let inner = Mutex::new(Inner {
            phase: json!({ "kind": "idle" }),
            channel: default_channel(&current),
            auto_check: true,
            last_checked: None,
        });
        Self { current, inner }
    }

    pub fn status(&self) -> Value {
        let inner = self.inner.lock().unwrap();
        json!({
            "phase": inner.phase,
            "currentVersion": self.current,
            "channel": inner.channel,
            "lastCheckedAt": inner.last_checked,
            "canAutoInstall": fake().is_some() && windows(),
        })
    }

    pub fn release_page(&self) -> String {
        match self.inner.lock().unwrap().phase["version"].as_str() {
            Some(v) => format!("{RELEASES}/tag/v{v}"),
            None => RELEASES.to_string(),
        }
    }
}

fn set(app: &AppHandle, phase: Value) {
    let state = app.state::<App>();
    state.update.inner.lock().unwrap().phase = phase;
    state
        .core
        .events
        .emit("update:status", state.update.status());
}

/// Blocking: not for the main thread.
pub fn check(app: &AppHandle) -> Value {
    let state = app.state::<App>();
    let beta = {
        let mut inner = state.update.inner.lock().unwrap();
        // one check at a time; a downloaded update stays
        if matches!(
            inner.phase["kind"].as_str(),
            Some("checking" | "downloading" | "downloaded")
        ) {
            drop(inner);
            return state.update.status();
        }
        inner.phase = json!({ "kind": "checking" });
        inner.channel == "beta"
    };
    state
        .core
        .events
        .emit("update:status", state.update.status());
    let found = fetch(&state.update.current, beta);
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok();
    state.update.inner.lock().unwrap().last_checked = now.map(|d| d.as_millis() as u64);
    set(
        app,
        match found {
            Ok(Some(version)) => json!({ "kind": "available", "version": version }),
            Ok(None) => json!({ "kind": "up-to-date" }),
            Err((code, message)) => json!({ "kind": "error", "code": code, "message": message }),
        },
    );
    state.update.status()
}

/// Only the scripted updater of the tests downloads; see the note at the top.
pub fn download(app: &AppHandle) -> Value {
    let state = app.state::<App>();
    let phase = state.update.inner.lock().unwrap().phase.clone();
    if fake().is_some() && phase["kind"] == "available" {
        set(
            app,
            json!({ "kind": "downloaded", "version": phase["version"] }),
        );
    }
    state.update.status()
}

pub fn install(app: &AppHandle, confirm_busy: bool) -> Value {
    let phase = app
        .state::<App>()
        .update
        .inner
        .lock()
        .unwrap()
        .phase
        .clone();
    if fake().is_none() || phase["kind"] != "downloaded" {
        return json!({ "started": false, "blocked": "not-ready" });
    }
    let busy = crate::quit::busy_ids(app).len();
    if busy > 0 && !confirm_busy {
        return json!({ "started": false, "blocked": "busy", "busy": busy });
    }
    json!({ "started": true })
}

/// Applies the user's preferences after `prefs:set` (and at startup).
pub fn configure(app: &AppHandle, prefs: &Value) {
    let state = app.state::<App>();
    let channel = match prefs["updates"]["channel"].as_str() {
        Some("beta") => "beta",
        Some("stable") => "stable",
        _ => default_channel(&state.update.current),
    };
    let stale = {
        let mut inner = state.update.inner.lock().unwrap();
        inner.auto_check = prefs["updates"]["autoCheck"] != json!(false);
        let changed = inner.channel != channel;
        inner.channel = channel;
        changed
            && matches!(
                inner.phase["kind"].as_str(),
                Some("available" | "up-to-date")
            )
    };
    if stale {
        set(app, json!({ "kind": "idle" }));
    }
}

/// One check shortly after startup, then a slow interval.
pub fn start(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let state = app.state::<App>();
        configure(&app, &state.prefs());
        let mut wait = FIRST_CHECK;
        loop {
            std::thread::sleep(wait);
            wait = INTERVAL;
            let due = state.update.inner.lock().unwrap().auto_check;
            if due {
                check(&app);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs the network: `cargo test -p arctri-shell -- --ignored` checks the TLS setup against GitHub.
    #[test]
    #[ignore = "network"]
    fn the_release_feed_is_readable() {
        fetch("0.0.1", true).expect("GitHub answers");
    }

    #[test]
    fn the_newest_release_of_the_channel_is_offered() {
        let releases = json!([
            { "tag_name": "v1.1.0-beta", "prerelease": true },
            { "tag_name": "v1.0.1" },
            { "tag_name": "v2.0.0", "draft": true },
            { "tag_name": "nightly" },
        ]);
        assert_eq!(newest(&releases, "1.0.0", false).as_deref(), Some("1.0.1"));
        assert_eq!(
            newest(&releases, "1.0.0", true).as_deref(),
            Some("1.1.0-beta")
        );
        assert_eq!(newest(&releases, "1.1.0", true), None);
    }
}
