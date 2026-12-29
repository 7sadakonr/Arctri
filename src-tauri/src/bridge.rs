//! For end-to-end tests where no driver can reach the webview (macOS): with `ARCTRI_E2E_BRIDGE=<port>` the app opens no
//! window and serves its own page over loopback HTTP, so that a browser can run it against this process. Everything
//! behind `ipcRenderer` is the app's; only the window is missing. Compiled out of release builds.

use crate::sink::Transport;
use crate::state::App;
use crate::{clipboard, ipc, quit};
use base64::Engine;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::hash::{BuildHasher, RandomState};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Manager};
use tiny_http::{Header, Method, Request, Response, Server};

const BRIDGE_JS: &str = include_str!("bridge.js");
/// How long a poll waits for something to say.
const POLL: Duration = Duration::from_secs(10);

/// What the page has not fetched yet. `generation` counts page loads, so a poll of an old page takes nothing.
#[derive(Default)]
struct Queue {
    frames: Mutex<(u64, VecDeque<Value>)>,
    changed: Condvar,
}

impl Queue {
    fn push(&self, frame: Value) {
        self.frames.lock().unwrap().1.push_back(frame);
        self.changed.notify_all();
    }

    fn reset(&self) {
        let mut frames = self.frames.lock().unwrap();
        frames.0 += 1;
        frames.1.clear();
        self.changed.notify_all();
    }

    fn take(&self) -> Vec<Value> {
        let frames = self.frames.lock().unwrap();
        let generation = frames.0;
        let (mut frames, _) = self
            .changed
            .wait_timeout_while(frames, POLL, |f| f.0 == generation && f.1.is_empty())
            .unwrap();
        if frames.0 != generation {
            return Vec::new();
        }
        frames.1.drain(..).collect()
    }
}

impl Transport for Queue {
    fn event(&self, channel: &str, payload: &Value) {
        self.push(json!({ "c": channel, "p": payload }));
    }
    fn data(&self, frame: Vec<u8>) {
        let data = base64::engine::general_purpose::STANDARD.encode(frame);
        self.push(json!({ "d": data }));
    }
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("a plain ASCII header")
}

fn reply(request: Request, status: u16, kind: &str, body: Vec<u8>) {
    let response = Response::from_data(body)
        .with_status_code(status)
        .with_header(header("Content-Type", kind))
        .with_header(header("Cache-Control", "no-store"));
    let _ = request.respond(response);
}

fn reply_json(request: Request, value: &Value) {
    reply(
        request,
        200,
        "application/json",
        value.to_string().into_bytes(),
    );
}

fn serve(app: &AppHandle, queue: &Arc<Queue>, token: &str, mut request: Request) {
    let path = request.url().split('?').next().unwrap_or("/").to_owned();
    if !path.starts_with("/__") {
        return page(app, queue, &path, request);
    }
    if path == "/__bridge.js" {
        return reply(
            request,
            200,
            "text/javascript",
            BRIDGE_JS.as_bytes().to_vec(),
        );
    }
    let allowed = request
        .headers()
        .iter()
        .any(|h| h.field.equiv("x-arctri-token") && h.value.as_str() == token);
    if !allowed {
        return reply(request, 403, "text/plain", Vec::new());
    }
    if path == "/__events" {
        return reply_json(request, &Value::Array(queue.take()));
    }
    let mut body = String::new();
    if request.method() != &Method::Post || request.as_reader().read_to_string(&mut body).is_err() {
        return reply(request, 400, "text/plain", Vec::new());
    }
    let body: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
    match path.as_str() {
        "/__ipc" => {
            for call in body.as_array().into_iter().flatten() {
                let id = call["id"].clone();
                let queue = queue.clone();
                ipc::dispatch(
                    app,
                    call["channel"].as_str().unwrap_or_default().to_owned(),
                    call["payload"].clone(),
                    Box::new(move |answer| {
                        queue.push(match answer {
                            Ok(value) => json!({ "r": id, "ok": value }),
                            Err(error) => json!({ "r": id, "err": error }),
                        })
                    }),
                );
            }
            reply_json(request, &Value::Null);
        }
        // what a test does to an Electron app through its main process
        "/__control" => match body["op"].as_str() {
            Some("quit") => {
                reply_json(request, &Value::Null);
                quit::request(app);
            }
            Some("clipboard") => reply_json(
                request,
                &clipboard::serve("readText", "").unwrap_or_default(),
            ),
            // a message the app sends its page
            Some("emit") => {
                let channel = body["channel"].as_str().unwrap_or_default();
                app.state::<App>()
                    .core
                    .events
                    .emit(channel, body["payload"].clone());
                reply_json(request, &Value::Null);
            }
            // the window's close button, and how many native dialogs that brought up
            Some("close") => {
                let before = quit::NATIVE_ASKS.load(Ordering::SeqCst);
                quit::request(app);
                std::thread::sleep(Duration::from_secs(1));
                let asked = quit::NATIVE_ASKS.load(Ordering::SeqCst) - before;
                reply_json(request, &json!({ "asked": asked }));
            }
            _ => reply(request, 400, "text/plain", Vec::new()),
        },
        _ => reply(request, 404, "text/plain", Vec::new()),
    }
}

/// Most specs press the Windows keys and use the Windows menu bar; `ARCTRI_E2E_PLATFORM=win32` shows them that page.
/// Only the page is told: the backend stays what it is.
pub fn page_platform() -> String {
    std::env::var("ARCTRI_E2E_PLATFORM").unwrap_or_else(|_| crate::window::platform_name().into())
}

/// The page and its files, from what is built into the app.
fn page(app: &AppHandle, queue: &Arc<Queue>, path: &str, request: Request) {
    let index = path == "/" || path == "/index.html";
    let name = if index { "index.html" } else { &path[1..] };
    let Some(asset) = app.asset_resolver().get(name.to_owned()) else {
        return reply(request, 404, "text/plain", Vec::new());
    };
    let mut bytes = asset.bytes;
    if index {
        // a new page: forget what the last one had not read, and attach the output to this one
        let state = app.state::<App>();
        state.sink.disconnect();
        state.prompt_ready.store(false, Ordering::SeqCst);
        queue.reset();
        state.sink.connect(queue.clone());
        let platform = page_platform();
        let head = format!(
            "<head><script>window.__ARCTRI_PLATFORM__ = '{platform}';</script><script src=\"/__bridge.js\"></script>"
        );
        bytes = String::from_utf8_lossy(&bytes)
            .replacen("<head>", &head, 1)
            .into_bytes();
        let core = state.core.clone();
        std::thread::spawn(move || core.invoke("shell:pageLoaded", Value::Null));
    }
    reply(request, 200, &asset.mime_type, bytes);
}

/// Starts the bridge when the environment asks for it; true then means the app opens no window.
pub fn start(app: &AppHandle) -> Result<bool, Box<dyn std::error::Error>> {
    let Ok(port) = std::env::var("ARCTRI_E2E_BRIDGE") else {
        return Ok(false);
    };
    let port: u16 = port.parse()?;
    let server = Server::http(("127.0.0.1", port)).map_err(|e| e.to_string())?;
    let port = server.server_addr().to_ip().map_or(port, |a| a.port());
    // random enough to keep another local process from guessing it during a test run
    let token = format!("{:016x}", RandomState::new().hash_one(std::process::id()));
    println!("ARCTRI_BRIDGE http://127.0.0.1:{port}/?token={token}");
    let queue = Arc::new(Queue::default());
    let app = app.clone();
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            let (app, queue, token) = (app.clone(), queue.clone(), token.clone());
            std::thread::spawn(move || serve(&app, &queue, &token, request));
        }
    });
    Ok(true)
}
