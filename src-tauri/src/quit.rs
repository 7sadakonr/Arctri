//! Asking before running work is ended, by any route: the window button, the menu, Cmd+Q, the Dock, an update.

use crate::state::App;
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use std::time::Duration;
use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

/// How often the native quit dialog would have been shown to a test.
#[cfg(feature = "e2e")]
pub static NATIVE_ASKS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub fn busy_ids(app: &AppHandle) -> Vec<String> {
    // with a background process, closing the app ends nothing, and nothing is listed unless all is to stop
    let state = app.state::<App>();
    let busy = state.ask("shell:busyIds", json!({ "all": state.stopping_all() }));
    let ids = busy.as_array().into_iter().flatten();
    ids.filter_map(Value::as_str).map(str::to_owned).collect()
}

/// Automated runs never wait for a person.
fn unattended() -> bool {
    let set = |name: &str| std::env::var_os(name).is_some();
    (cfg!(feature = "e2e") && set("ARCTRI_E2E") && !set("ARCTRI_E2E_ASK_QUIT"))
        || set("ARCTRI_SMOKE_OUT")
}

/// Quits, after asking when tabs are still running something.
pub fn request(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<App>();
        if state.quit_approved.load(Ordering::SeqCst) || unattended() {
            return finish(&app);
        }
        let busy = busy_ids(&app);
        if busy.is_empty() {
            return finish(&app);
        }
        if state.prompt_ready.load(Ordering::SeqCst) {
            // asking again (a second Cmd+Q) just re-sends the list; the page keeps one prompt
            crate::window::show(&app);
            state
                .core
                .events
                .emit("app:confirm-quit", json!({ "sessionIds": busy }));
        } else if native_confirm(&app, busy.len()) {
            confirmed(&app);
        }
    });
}

fn native_confirm(app: &AppHandle, busy: usize) -> bool {
    // the test bridge has no window: a dialog would land on the developer's screen, so it is counted and cancelled
    #[cfg(feature = "e2e")]
    if std::env::var_os("ARCTRI_E2E_BRIDGE").is_some() {
        NATIVE_ASKS.fetch_add(1, Ordering::SeqCst);
        return false;
    }
    let running = if busy == 1 {
        "1 session is still running.".to_string()
    } else {
        format!("{busy} sessions are still running.")
    };
    app.dialog()
        .message(format!(
            "{running}\nClosing the window ends their processes."
        ))
        .title("Arctri")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "Quit".into(),
            "Cancel".into(),
        ))
        .blocking_show()
}

pub fn confirmed(app: &AppHandle) {
    app.state::<App>()
        .quit_approved
        .store(true, Ordering::SeqCst);
    request(app);
}

/// "Quit and stop everything": the terminals of the background process end too.
pub fn all(app: &AppHandle) {
    app.state::<App>().stop_all();
    request(app);
}

/// Lets the page save what it holds, ends the sessions and leaves. Not on the main thread.
fn finish(app: &AppHandle) {
    crate::window::flush_page(app);
    std::thread::sleep(Duration::from_millis(150));
    app.state::<App>().shutdown_core();
    app.exit(0);
}
