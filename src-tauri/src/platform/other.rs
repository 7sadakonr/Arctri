use tauri::{AppHandle, WebviewWindow};

pub fn init(_: &AppHandle) {}

pub fn prepare_window(_: &WebviewWindow) {}

pub fn place_traffic_lights(_: &WebviewWindow, _scale: f64) {}

/// Paths of files being dropped on the page. Windows: not available yet, so a drop attaches nothing.
pub fn dragged_files(_: &AppHandle) -> Vec<String> {
    Vec::new()
}

#[cfg(windows)]
pub fn notify(app: &AppHandle, session_id: &str, title: &str, body: &str, silent: bool) {
    use tauri_winrt_notification::{Sound, Toast};
    let (app, session) = (app.clone(), session_id.to_owned());
    let identifier = app.config().identifier.clone();
    let shown = Toast::new(&identifier)
        .title(title)
        .text1(body)
        .sound((!silent).then_some(Sound::Default))
        .on_activated(move |_| {
            crate::notify::clicked(&app, &session);
            Ok(())
        })
        .show();
    if let Err(e) = shown {
        eprintln!("notification failed: {e}");
    }
}

#[cfg(not(windows))]
pub fn notify(_: &AppHandle, _: &str, _: &str, _: &str, _: bool) {}
