//! `fs:watch` replaces the folders watched for a session, so the file tree and the open files ask together here.
use crate::backend::{Answer, Backend};
use futures::channel::oneshot;
use gpui::{App, Global};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
struct Watches(BTreeMap<(String, String), Vec<String>>);

impl Global for Watches {}

/// What `owner` wants watched in the session's folder; nothing to stop. The answer is `fs:watch`'s.
pub fn watch(
    backend: &Backend,
    session: &str,
    owner: &str,
    dirs: Vec<String>,
    cx: &mut App,
) -> oneshot::Receiver<Answer> {
    let watches = &mut cx.default_global::<Watches>().0;
    let key = (session.to_string(), owner.to_string());
    if dirs.is_empty() {
        watches.remove(&key);
    } else {
        watches.insert(key, dirs);
    }
    let all: BTreeSet<&String> = watches
        .iter()
        .filter(|((s, _), _)| s == session)
        .flat_map(|(_, dirs)| dirs)
        .collect();
    backend.call("fs:watch", json!({ "sessionId": session, "dirs": all }))
}
