//! System notifications of agents. A click brings the window forward on the tab that raised it.

use crate::state::App;
use serde_json::{json, Value};
use std::sync::Mutex;
use tauri::{AppHandle, Manager};

/// Notifications raised so far; recorded only in end-to-end runs so tests can look at them.
static NOTIFIED: Mutex<Vec<Value>> = Mutex::new(Vec::new());

fn testing() -> bool {
    cfg!(feature = "e2e") && std::env::var_os("ARCTRI_E2E").is_some()
}

pub fn add_to_diagnostics(diagnostics: &mut Value) {
    if let (true, Some(map)) = (testing(), diagnostics.as_object_mut()) {
        map.insert("notifications".into(), json!(*NOTIFIED.lock().unwrap()));
    }
}

/// The user clicked a notification of this session.
pub fn clicked(app: &AppHandle, session_id: &str) {
    crate::window::show(app);
    let core = &app.state::<App>().core;
    core.events.emit("app:focus-session", json!(session_id));
}

pub fn show(app: &AppHandle, payload: &Value) {
    if testing() {
        NOTIFIED.lock().unwrap().push(payload.clone());
        return;
    }
    let prefs = app.state::<App>().prefs();
    if prefs["agentNotifications"] == json!(false) {
        return;
    }
    // the page plays the app's own sound; the system one only when that is off
    let silent =
        prefs["agentSoundAttention"] != json!(false) || prefs["agentSoundDone"] != json!(false);
    let field = |name: &str| payload[name].as_str().unwrap_or_default();
    crate::platform::notify(
        app,
        field("sessionId"),
        field("title"),
        field("body"),
        silent,
    );
}
