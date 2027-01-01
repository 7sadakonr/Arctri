//! `ipcRenderer.invoke` and `send` of the page: window-only channels are served here, the rest by the core.

use crate::sink::Transport;
use crate::state::App;
use crate::{clipboard, menu, notify, quit, update, window};
use arctri_core::CoreError;
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tauri::ipc::{Channel, Invoke, InvokeBody, InvokeResponseBody, JavaScriptChannelId};
use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::DialogExt;

pub type Reply = Box<dyn FnOnce(Result<Value, String>) + Send>;

/// Channels whose effects must happen in the order the page sent them.
const ORDERED: &[&str] = &[
    "session:write",
    "session:ack",
    "session:resize",
    "session:submit",
    "workspace:save",
    "workspace:saveBlocks",
    "prefs:set",
    "agentStatus:active",
    "agentStatus:input",
    "agentStatus:signal",
    "git:unsaved",
];

struct PageChannel(Channel<InvokeResponseBody>);

impl Transport for PageChannel {
    fn event(&self, channel: &str, payload: &Value) {
        let message = json!({ "c": channel, "p": payload }).to_string();
        let _ = self.0.send(InvokeResponseBody::Json(message));
    }
    fn data(&self, frame: Vec<u8>) {
        let _ = self.0.send(InvokeResponseBody::Raw(frame));
    }
}

/// The one command of the app. It runs on the main thread in the order the page sent, so it only queues the work.
pub fn handle(invoke: Invoke) -> bool {
    let Invoke {
        message, resolver, ..
    } = invoke;
    if message.command() != "ipc" {
        return false;
    }
    let webview = message.webview();
    let app = webview.app_handle().clone();
    let (channel, payload) = match message.payload() {
        InvokeBody::Json(Value::Object(args)) => (
            args.get("channel").and_then(Value::as_str),
            args.get("payload").cloned().unwrap_or(Value::Null),
        ),
        _ => (None, Value::Null),
    };
    let Some(channel) = channel.map(str::to_owned) else {
        resolver.reject("bad request");
        return true;
    };
    if channel == "shell:connect" {
        crate::carry::done(&app.state::<App>().core.paths.user_data);
        match payload
            .as_str()
            .and_then(|s| s.parse::<JavaScriptChannelId>().ok())
        {
            Some(id) => {
                let page = Arc::new(PageChannel(id.channel_on(webview)));
                app.state::<App>().sink.connect(page);
                resolver.resolve(Value::Null);
            }
            None => resolver.reject("bad channel"),
        }
        return true;
    }
    dispatch(
        &app,
        channel,
        payload,
        Box::new(move |answer| match answer {
            Ok(value) => resolver.resolve(value),
            Err(error) => resolver.reject(error),
        }),
    );
    true
}

pub fn dispatch(app: &AppHandle, channel: String, payload: Value, reply: Reply) {
    let state = app.state::<App>();
    let ordered = ORDERED.contains(&channel.as_str());
    let handle = app.clone();
    let job = move || reply(serve(&handle, &channel, payload));
    if ordered {
        let _ = state.ordered.send(Box::new(job));
    } else {
        tauri::async_runtime::spawn_blocking(job);
    }
}

fn text<'a>(payload: &'a Value, key: &str) -> &'a str {
    payload.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// Runs off the main thread.
fn serve(app: &AppHandle, channel: &str, payload: Value) -> Result<Value, String> {
    let state = app.state::<App>();
    match channel {
        "shell:window" => window::action(app, text(&payload, "action")),
        "shell:clipboard" => return clipboard::serve(text(&payload, "op"), text(&payload, "text")),
        "shell:report" => eprintln!("ARCTRI_INFO {}", text(&payload, "line")),
        "app:openExternal" => open_external(text(&payload, "url"))?,
        "app:openPath" => return open_session_folder(app, text(&payload, "sessionId")),
        "app:openAttachment" => {
            let path = text(&payload, "path");
            let handed_out = core(app, "app:isHandedOut", json!({ "path": path }))?;
            return Ok(json!(
                handed_out == json!(true) && open::that_detached(path).is_ok()
            ));
        }
        "app:pickFiles" => return pick_files(app, text(&payload, "sessionId")),
        "app:pickFolder" => return Ok(pick_folder(app)),
        "app:clipboardAttachments" => {
            let paths = clipboard::files();
            return attach(app, text(&payload, "sessionId"), paths);
        }
        "app:attachPaths" => return attach_dropped(app, payload),
        "app:notify" => notify::show(app, &payload),
        "app:setMenu" => menu::set(app, &payload),
        // `false`: the page stopped listening (the dialog is gone), so quitting asks with the native one again
        "app:quitPromptReady" => state
            .prompt_ready
            .store(payload != json!(false), Ordering::SeqCst),
        "app:quitAll" => quit::all(app),
        "app:quitConfirmed" => quit::confirmed(app),
        "app:diagnostics" => {
            return Ok(diagnostics(app, payload));
        }
        "update:getStatus" => return Ok(state.update.status()),
        "update:check" => return Ok(update::check(app)),
        "update:download" => return Ok(update::download(app)),
        "update:install" => {
            let confirmed = payload.get("confirmBusy") == Some(&json!(true));
            return Ok(update::install(app, confirmed));
        }
        "update:openReleasePage" => open_external(&state.update.release_page())?,
        "prefs:set" => {
            let zoomed = payload.get("uiScale").is_some();
            let prefs = core(app, channel, payload)?;
            window::prefs_changed(app, &prefs, zoomed);
            update::configure(app, &prefs);
            return Ok(prefs);
        }
        _ => return core(app, channel, payload),
    }
    Ok(Value::Null)
}

fn core(app: &AppHandle, channel: &str, payload: Value) -> Result<Value, String> {
    let state = app.state::<App>();
    let answer = state.core.invoke(channel, payload);
    #[cfg(feature = "bench")]
    if channel == "session:ack" {
        crate::bench::first_output_drawn();
    }
    answer.map_err(|e| match e {
        CoreError::Unknown => format!("No handler registered for '{channel}'"),
        CoreError::NotPorted => format!("'{channel}' is not ported yet"),
        // the code the Electron app puts in front of a request it cannot read
        CoreError::Failed(message) if message.starts_with("invalid request") => {
            format!("E_INVALID_ARGS: {message}")
        }
        CoreError::Failed(message) => message,
    })
}

/// What the shell knows about the run, completed by what the core knows.
fn diagnostics(app: &AppHandle, payload: Value) -> Value {
    let flag = |name: &str| cfg!(feature = "e2e") && std::env::var_os(name).is_some();
    let mut answer = json!({
        "app": app.package_info().version.to_string(),
        "shell": format!("tauri {}", tauri::VERSION),
        "arch": std::env::consts::ARCH,
        "e2e": flag("ARCTRI_E2E"),
        "welcome": flag("ARCTRI_E2E_WELCOME"),
    });
    if let (Some(map), Ok(Value::Object(more))) = (
        answer.as_object_mut(),
        core(app, "app:diagnostics", payload),
    ) {
        map.extend(more);
    }
    notify::add_to_diagnostics(&mut answer);
    answer
}

/// Only web pages: a link in a terminal must not start whatever else the system knows how to open.
pub fn is_web(url: &str) -> bool {
    let scheme = url.split_once("://").map(|(scheme, _)| scheme);
    matches!(scheme, Some(s) if s.eq_ignore_ascii_case("http") || s.eq_ignore_ascii_case("https"))
}

fn open_external(url: &str) -> Result<(), String> {
    if is_web(url) {
        open::that_detached(url).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn session(app: &AppHandle, id: &str) -> Result<Option<Value>, String> {
    let list = core(app, "session:list", Value::Null)?;
    Ok(list
        .as_array()
        .and_then(|l| l.iter().find(|s| text(s, "id") == id).cloned()))
}

/// A folder as the desktop reaches it: a WSL folder goes through its share.
fn desktop_path(cwd: &Value) -> String {
    let path = text(cwd, "path");
    if text(cwd, "env") == "wsl" {
        let share = path.replace('/', "\\");
        format!("\\\\wsl.localhost\\{}{share}", text(cwd, "distro"))
    } else {
        path.to_owned()
    }
}

fn open_session_folder(app: &AppHandle, id: &str) -> Result<Value, String> {
    if let Some(cwd) = session(app, id)?.and_then(|s| s.get("cwd").cloned()) {
        open::that_detached(desktop_path(&cwd)).map_err(|e| e.to_string())?;
    }
    Ok(Value::Null)
}

/// Tests answer the file dialogs through `ARCTRI_E2E_PICK`.
fn forced_pick() -> Option<Vec<String>> {
    if cfg!(not(feature = "e2e")) {
        return None;
    }
    serde_json::from_str(&std::env::var("ARCTRI_E2E_PICK").ok()?).ok()
}

fn attach(app: &AppHandle, session_id: &str, paths: Vec<String>) -> Result<Value, String> {
    if paths.is_empty() {
        return Ok(json!([]));
    }
    core(
        app,
        "app:attachPaths",
        json!({ "sessionId": session_id, "paths": paths }),
    )
}

/// Files dropped on the page arrive as `arctri-drop:<name>`; their paths are still on the drag pasteboard.
fn attach_dropped(app: &AppHandle, mut payload: Value) -> Result<Value, String> {
    let Some(paths) = payload.get_mut("paths").and_then(Value::as_array_mut) else {
        return core(app, "app:attachPaths", payload);
    };
    let mut dropped = crate::platform::dragged_files(app);
    *paths = std::mem::take(paths)
        .into_iter()
        .filter_map(|p| {
            let Some(name) = p.as_str().and_then(|p| p.strip_prefix("arctri-drop:")) else {
                return Some(p);
            };
            let found = dropped.iter().position(|d| {
                std::path::Path::new(d).file_name().and_then(|n| n.to_str()) == Some(name)
            })?;
            Some(json!(dropped.remove(found)))
        })
        .collect();
    if paths.is_empty() {
        return Ok(json!([]));
    }
    core(app, "app:attachPaths", payload)
}

fn pick_files(app: &AppHandle, session_id: &str) -> Result<Value, String> {
    let Some(cwd) = session(app, session_id)?.and_then(|s| s.get("cwd").cloned()) else {
        return Ok(json!([]));
    };
    let picked = forced_pick().unwrap_or_else(|| {
        app.dialog()
            .file()
            .set_directory(desktop_path(&cwd))
            .blocking_pick_files()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|f| f.into_path().ok())
            .map(|p| p.to_string_lossy().into_owned())
            .collect()
    });
    attach(app, session_id, picked)
}

/// The folder as the environment it lives in (a `\\wsl.localhost` path is a WSL folder).
fn folder_ref(dir: &str) -> Value {
    let unc = dir
        .strip_prefix("\\\\wsl.localhost\\")
        .or_else(|| dir.strip_prefix("\\\\wsl$\\"));
    if let Some(rest) = unc {
        let (distro, path) = rest.split_once('\\').unwrap_or((rest, ""));
        let path = format!("/{}", path.replace('\\', "/"));
        return json!({ "env": "wsl", "distro": distro, "path": path });
    }
    let env = if cfg!(windows) { "windows" } else { "local" };
    json!({ "env": env, "path": dir })
}

fn pick_folder(app: &AppHandle) -> Value {
    let dir = match forced_pick() {
        Some(paths) => paths.into_iter().next(),
        None => app
            .dialog()
            .file()
            .blocking_pick_folder()
            .and_then(|f| f.into_path().ok())
            .map(|p| p.to_string_lossy().into_owned()),
    };
    dir.map_or(Value::Null, |d| folder_ref(&d))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_links_are_opened() {
        assert!(is_web("https://example.com") && is_web("HTTP://x"));
        for no in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "http:x",
            "/bin/sh",
        ] {
            assert!(!is_web(no), "{no}");
        }
    }

    #[test]
    fn a_wsl_share_is_a_wsl_folder() {
        assert_eq!(
            folder_ref("\\\\wsl.localhost\\Ubuntu\\home\\a"),
            json!({ "env": "wsl", "distro": "Ubuntu", "path": "/home/a" })
        );
        assert_eq!(folder_ref("\\\\wsl$\\Debian")["path"], "/");
        assert_eq!(
            desktop_path(&json!({ "env": "wsl", "distro": "U", "path": "/a/b" })),
            "\\\\wsl.localhost\\U\\a\\b"
        );
    }
}
