//! Looking for a newer release (`src-tauri/src/update.rs`). Nothing is replaced in place: the person is offered the
//! release page.
use super::{REPO, VERSION};
use crate::store::Store;
use gpui::{App, BorrowAppContext, Entity, Global, Task};
use semver::Version;
use serde_json::{json, Value};
use std::time::Duration;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

const FEED: &str = "https://api.github.com/repos/7sadakonr/Arctri/releases?per_page=30";
const FIRST_CHECK: Duration = Duration::from_secs(30);
const INTERVAL: Duration = Duration::from_secs(6 * 3600);

#[derive(Clone, PartialEq, Debug, Default)]
pub enum Phase {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available(String),
    /// The key of what went wrong.
    Failed(&'static str),
}

#[derive(Default)]
pub struct Updates {
    pub phase: Phase,
}

impl Global for Updates {}

/// A version with a prerelease part follows the beta channel until the user picks one.
fn beta(chosen: Option<&str>, current: &str) -> bool {
    match chosen {
        Some(channel) => channel == "beta",
        None => current.contains('-'),
    }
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

pub fn release_page(version: &str) -> String {
    format!("{REPO}/releases/tag/v{version}")
}

/// Blocking: not for the main thread.
fn fetch(beta: bool) -> Phase {
    let failed = |e: ureq::Error| {
        Phase::Failed(match e {
            ureq::Error::StatusCode(404) => "update.error.not-found",
            ureq::Error::Timeout(_) => "update.error.timeout",
            ureq::Error::HostNotFound | ureq::Error::ConnectionFailed | ureq::Error::Io(_) => {
                "update.error.offline"
            }
            _ => "update.error.unknown",
        })
    };
    let tls = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    let answer = ureq::get(FEED)
        .config()
        .tls_config(tls)
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .header("User-Agent", "Arctri")
        .header("Accept", "application/vnd.github+json")
        .call()
        .and_then(|mut response| response.body_mut().read_json::<Value>());
    match answer {
        Ok(releases) => match newest(&releases, VERSION, beta) {
            Some(version) => Phase::Available(version),
            None => Phase::UpToDate,
        },
        Err(e) => failed(e),
    }
}

/// One check, unless one is under way.
pub fn check(store: &Entity<Store>, cx: &mut App) -> Task<()> {
    let state = cx.default_global::<Updates>();
    if state.phase == Phase::Checking {
        return Task::ready(());
    }
    state.phase = Phase::Checking;
    let beta = beta(store.read(cx).prefs.updates.channel.as_deref(), VERSION);
    let (send, found) = futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        let _ = send.send(fetch(beta));
    });
    let store = store.clone();
    cx.spawn(async move |cx| {
        let phase = found.await.unwrap_or_default();
        cx.update(|cx| {
            cx.update_global::<Updates, _>(|state, _| state.phase = phase);
            // the title bar is redrawn with the store
            store.update(cx, |_, cx| cx.notify());
        });
    })
}

/// Checks shortly after the start and then every few hours, while the preference says so.
pub fn follow(store: Entity<Store>, cx: &mut App) {
    cx.default_global::<Updates>();
    cx.spawn(async move |cx| {
        let mut wait = FIRST_CHECK;
        loop {
            cx.background_executor().timer(wait).await;
            wait = INTERVAL;
            let checking = cx.update(|cx| {
                store
                    .read(cx)
                    .prefs
                    .updates
                    .auto_check
                    .then(|| check(&store, cx))
            });
            if let Some(checking) = checking {
                checking.await;
            }
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_release_of_the_channel_wins() {
        let releases = json!([
            { "tag_name": "v1.1.0-beta.1", "prerelease": true },
            { "tag_name": "v1.0.1" },
            { "tag_name": "v2.0.0", "draft": true },
            { "tag_name": "not-a-version" },
        ]);
        assert_eq!(newest(&releases, "1.0.0", false).as_deref(), Some("1.0.1"));
        assert_eq!(
            newest(&releases, "1.0.0", true).as_deref(),
            Some("1.1.0-beta.1")
        );
        assert_eq!(newest(&releases, "1.1.0", true), None);
        assert!(beta(None, "1.0.0-beta"));
        assert!(!beta(Some("stable"), "1.0.0-beta"));
    }
}
