//! The one window: its size and place, zoom, theme and the title bar.

use crate::state::App;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tauri::webview::{NewWindowResponse, PageLoadEvent};
use tauri::{
    AppHandle, LogicalPosition, LogicalSize, Manager, Theme, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, WindowEvent,
};

const LABEL: &str = "main";
const MIN_SIZE: (f64, f64) = (640.0, 400.0);

fn main_window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window(LABEL)
}

pub fn show(app: &AppHandle) {
    if let Some(window) = main_window(app) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// `shell:window`, from the title bar and the caption buttons of the page.
pub fn action(app: &AppHandle, action: &str) {
    let Some(window) = main_window(app) else {
        return;
    };
    let _ = match action {
        "drag" => window.start_dragging(),
        "minimize" => window.minimize(),
        "toggleMaximize" => match window.is_maximized() {
            Ok(true) => window.unmaximize(),
            _ => window.maximize(),
        },
        "close" => window.close(),
        _ => Ok(()),
    };
}

/// Lets the page save what it only holds in memory, as closing an Electron window does.
pub fn flush_page(app: &AppHandle) {
    if let Some(window) = main_window(app) {
        let _ = window.eval("window.dispatchEvent(new Event('pagehide'))");
    }
}

pub fn platform_name() -> &'static str {
    if cfg!(target_os = "macos") {
        "darwin"
    } else if cfg!(windows) {
        "win32"
    } else {
        "linux"
    }
}

fn ui_scale(prefs: &Value) -> f64 {
    prefs["uiScale"].as_f64().unwrap_or(1.1).clamp(0.8, 1.5)
}

fn light(prefs: &Value) -> bool {
    prefs["theme"] == json!("light")
}

fn theme(prefs: &Value) -> Theme {
    if light(prefs) {
        Theme::Light
    } else {
        Theme::Dark
    }
}

/// Zooms the whole interface; the traffic lights stay centred in the title bar.
fn apply_scale(window: &WebviewWindow, scale: f64) {
    let _ = window.set_zoom(scale);
    crate::platform::place_traffic_lights(window, scale);
}

pub fn prefs_changed(app: &AppHandle, prefs: &Value, zoomed: bool) {
    let Some(window) = main_window(app) else {
        return;
    };
    let _ = window.set_theme(Some(theme(prefs)));
    if zoomed {
        apply_scale(&window, ui_scale(prefs));
    }
}

/// The saved place, if enough of its title bar is still on a screen to be grabbed.
fn saved_position(app: &AppHandle, x: f64, y: f64) -> Option<(f64, f64)> {
    let monitors = app.available_monitors().ok()?;
    let visible = monitors.iter().any(|m| {
        let scale = m.scale_factor();
        let area = m.work_area();
        let at = area.position.to_logical::<f64>(scale);
        let size = area.size.to_logical::<f64>(scale);
        x + 80.0 > at.x
            && x + 80.0 < at.x + size.width
            && y + 20.0 > at.y
            && y + 20.0 < at.y + size.height
    });
    visible.then_some((x, y))
}

/// Writes size and place to the preferences, once they have stopped changing.
fn save_bounds_later(window: &WebviewWindow) {
    static LATEST: AtomicU64 = AtomicU64::new(0);
    let turn = LATEST.fetch_add(1, Ordering::SeqCst) + 1;
    let window = window.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(400));
        if LATEST.load(Ordering::SeqCst) != turn || window.is_minimized().unwrap_or(false) {
            return;
        }
        let state = window.state::<App>();
        let maximized =
            window.is_maximized().unwrap_or(false) || window.is_fullscreen().unwrap_or(false);
        // a maximized window keeps the size it had before
        let mut bounds = state.prefs()["window"].clone();
        if !bounds.is_object() {
            return;
        }
        bounds["maximized"] = json!(maximized);
        if let (false, Ok(scale), Ok(size), Ok(position)) = (
            maximized,
            window.scale_factor(),
            window.inner_size(),
            window.outer_position(),
        ) {
            let size = size.to_logical::<f64>(scale);
            let position = position.to_logical::<f64>(scale);
            bounds["width"] = json!(size.width.max(MIN_SIZE.0).round() as i64);
            bounds["height"] = json!(size.height.max(MIN_SIZE.1).round() as i64);
            bounds["x"] = json!(position.x.round() as i64);
            bounds["y"] = json!(position.y.round() as i64);
        }
        state.ask("prefs:set", json!({ "window": bounds }));
    });
}

/// The page's own address; everything else is refused, as `will-navigate` does in the Electron app.
fn is_app_url(url: &tauri::Url) -> bool {
    url.scheme() == "tauri" || url.host_str() == Some("tauri.localhost")
}

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let prefs = app.state::<App>().prefs();
    let saved = &prefs["window"];
    let width = saved["width"].as_f64().unwrap_or(1100.0).max(MIN_SIZE.0);
    let height = saved["height"].as_f64().unwrap_or(700.0).max(MIN_SIZE.1);
    let shade = if light(&prefs) { 0xed } else { 0x0a };

    let mut builder = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("index.html".into()))
        .title("Arctri")
        .inner_size(width, height)
        .min_inner_size(MIN_SIZE.0, MIN_SIZE.1)
        .background_color((shade, shade, shade, 255).into())
        .theme(Some(theme(&prefs)))
        .visible(false)
        .initialization_script(format!(
            "window.__ARCTRI_PLATFORM__ = '{}';",
            platform_name()
        ))
        // files dropped from the desktop reach the page as ordinary drop events, and so does its own drag and drop
        .disable_drag_drop_handler()
        .on_navigation(is_app_url)
        .on_new_window(|url, _| {
            if crate::ipc::is_web(url.as_str()) {
                let _ = open::that_detached(url.as_str());
            }
            NewWindowResponse::Deny
        });

    #[cfg(target_os = "macos")]
    {
        builder = builder
            .title_bar_style(tauri::TitleBarStyle::Overlay)
            .hidden_title(true)
            .accept_first_mouse(true);
    }
    #[cfg(windows)]
    {
        builder = builder.decorations(false).shadow(true);
    }
    if let Some(script) = crate::carry::script(&app.state::<App>().core.paths.user_data) {
        builder = builder.initialization_script(script);
    }
    // a test or development profile must not share web storage with the installed app
    if crate::paths::custom_profile() {
        let data = app.state::<App>().core.paths.user_data.join("webview");
        builder = builder.data_directory(data);
        #[cfg(target_os = "macos")]
        {
            builder = builder.incognito(true);
        }
    }

    let position = saved["x"].as_f64().zip(saved["y"].as_f64());
    builder = match position.and_then(|(x, y)| saved_position(app, x, y)) {
        Some((x, y)) => builder.position(x, y),
        None => builder.center(),
    };

    let scale = ui_scale(&prefs);
    let maximized = saved["maximized"] == json!(true);
    let window = builder
        .on_page_load(move |window, load| {
            let state = window.state::<App>();
            match load.event() {
                PageLoadEvent::Started => {
                    state.sink.disconnect();
                    state.prompt_ready.store(false, Ordering::SeqCst);
                }
                PageLoadEvent::Finished => {
                    let app = window.app_handle().clone();
                    let scale = app.state::<App>().prefs();
                    apply_scale(&window, ui_scale(&scale));
                    let _ = window.show();
                    let _ = window.set_focus();
                    tauri::async_runtime::spawn_blocking(move || {
                        app.state::<App>().ask("shell:pageLoaded", Value::Null)
                    });
                }
            }
        })
        .build()?;
    // inner_size and position are logical pixels, as Electron saved them
    let _ = window.set_min_size(Some(LogicalSize::new(MIN_SIZE.0, MIN_SIZE.1)));
    if let Some((x, y)) = position.and_then(|(x, y)| saved_position(app, x, y)) {
        let _ = window.set_position(LogicalPosition::new(x, y));
    }
    if maximized {
        let _ = window.maximize();
    }
    apply_scale(&window, scale);
    crate::platform::prepare_window(&window);
    #[cfg(feature = "bench")]
    crate::bench::from_env(&window);

    let watched = window.clone();
    window.on_window_event(move |event| match event {
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            crate::quit::request(watched.app_handle());
        }
        WindowEvent::Resized(_) => {
            let scale = ui_scale(&watched.state::<App>().prefs());
            crate::platform::place_traffic_lights(&watched, scale);
            save_bounds_later(&watched);
        }
        WindowEvent::Moved(_) => save_bounds_later(&watched),
        WindowEvent::Focused(focused) => {
            let app = watched.app_handle().clone();
            let focused = *focused;
            let state = app.state::<App>();
            let core = state.core.clone();
            let _ = state.ordered.send(Box::new(move || {
                let _ = core.invoke("shell:focus", json!({ "focused": focused }));
            }));
        }
        _ => {}
    });
    Ok(())
}
