//! `mcp/server.ts`: MCP over plain HTTP on 127.0.0.1. A bearer token, issued per agent session, says who is
//! calling. `POST /cli/<tool>` is the same for the `arctri` command: a form in, plain text out.

use super::tools::{call_tool, call_tool_text, is_tool, tool_list, ToolDeps};
use crate::util::{hex, random_bytes};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Read;
use std::sync::{Arc, Mutex};
use tiny_http::{Header, Method, Request, Response, Server};

const MAX_BODY: u64 = 1_000_000;
const PROTOCOL: &str = "2025-03-26";
/// Read by the agent when it connects: how to split work into other agents.
const INSTRUCTIONS: &str = include_str!("instructions.txt");

fn rpc_error(id: Value, code: i32, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// One JSON-RPC message from `caller`. A notification has no answer (HTTP 202).
pub fn handle_rpc(deps: &dyn ToolDeps, caller: &str, msg: &Value) -> Option<Value> {
    if !msg.is_object() && !msg.is_array() {
        return Some(rpc_error(Value::Null, -32600, "Invalid request"));
    }
    let id = msg.get("id");
    let Some(method) = msg["method"].as_str() else {
        let id = id.cloned().unwrap_or(Value::Null);
        return Some(rpc_error(id, -32600, "Invalid request"));
    };
    let id = id?.clone(); // a notification such as notifications/initialized
    let result = match method {
        "initialize" => {
            json!({ "protocolVersion": PROTOCOL, "capabilities": { "tools": {} },
            "serverInfo": { "name": "arctri", "version": "1" }, "instructions": INSTRUCTIONS })
        }
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tool_list() }),
        "tools/call" => {
            let p = &msg["params"];
            let name = p["name"].as_str().unwrap_or("undefined");
            match call_tool(deps, caller, name, &p["arguments"]) {
                Ok(out) => {
                    let text = serde_json::to_string_pretty(&out).unwrap_or_default();
                    json!({ "content": [{ "type": "text", "text": text }] })
                }
                Err(why) => {
                    json!({ "isError": true, "content": [{ "type": "text", "text": why }] })
                }
            }
        }
        _ => return Some(rpc_error(id, -32601, "Method not found")),
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

#[derive(Default)]
struct Tokens {
    by_session: HashMap<String, String>,
}

pub struct McpServer {
    server: Option<Arc<Server>>,
    tokens: Arc<Mutex<Tokens>>,
    pub port: u16,
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("a plain header")
}

/// Compares without stopping at the first difference.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

fn who(tokens: &Mutex<Tokens>, request: &Request) -> Option<String> {
    let sent = request
        .headers()
        .iter()
        .find(|h| h.field.equiv("Authorization"))?
        .value
        .as_str()
        .strip_prefix("Bearer ")?
        .to_string();
    let tokens = tokens.lock().unwrap();
    tokens
        .by_session
        .iter()
        .find(|(_, t)| same(t, &sent))
        .map(|(id, _)| id.clone())
}

fn form(body: &str) -> Vec<(String, String)> {
    let decode = |s: &str| {
        let s = s.replace('+', " ");
        let b = s.as_bytes();
        let mut out = Vec::with_capacity(b.len());
        let mut i = 0;
        while i < b.len() {
            let pair = (b[i] == b'%')
                .then(|| s.get(i + 1..i + 3))
                .flatten()
                .and_then(|h| u8::from_str_radix(h, 16).ok());
            match pair {
                Some(byte) => {
                    out.push(byte);
                    i += 3;
                }
                None => {
                    out.push(b[i]);
                    i += 1;
                }
            }
        }
        String::from_utf8_lossy(&out).into_owned()
    };
    body.split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (decode(k), decode(v))
        })
        .collect()
}

/// `None`: over the limit, or the connection broke.
fn body(request: &mut Request) -> Option<String> {
    let mut out = Vec::new();
    request
        .as_reader()
        .take(MAX_BODY + 1)
        .read_to_end(&mut out)
        .ok()?;
    (out.len() as u64 <= MAX_BODY).then(|| String::from_utf8_lossy(&out).into_owned())
}

fn reply(request: Request, code: u16, kind: &str, text: String) {
    let response = Response::from_string(text)
        .with_status_code(code)
        .with_header(header("Content-Type", kind));
    let _ = request.respond(response);
}

fn serve(deps: &dyn ToolDeps, tokens: &Mutex<Tokens>, mut request: Request) {
    const PLAIN: &str = "text/plain; charset=utf-8";
    const JSON: &str = "application/json";
    let Some(caller) = who(tokens, &request) else {
        let _ = request.respond(Response::empty(401));
        return;
    };
    if *request.method() != Method::Post {
        let response = Response::empty(405).with_header(header("Allow", "POST"));
        let _ = request.respond(response);
        return;
    }
    let command = request
        .url()
        .strip_prefix("/cli/")
        .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'))
        .map(String::from);
    let text = body(&mut request);
    if let Some(name) = command {
        // the plugin's own hook asks for it: not a tool an agent is offered
        if name == "task_gate" {
            let dir = text
                .map(|t| form(&t))
                .unwrap_or_default()
                .into_iter()
                .find(|(k, _)| k == "dir")
                .map_or(String::new(), |(_, v)| v);
            return reply(request, 200, PLAIN, deps.task_gate(&caller, &dir));
        }
        let (code, out) = if name != "whoami" && !is_tool(&name) {
            (404, format!("Unknown command {name}"))
        } else {
            match text {
                None => (413, "Too large: the message must be under 1 MB".into()),
                Some(t) => match call_tool_text(deps, &caller, &name, &form(&t)) {
                    Ok(out) => (200, out),
                    Err(why) => (422, why),
                },
            }
        };
        return reply(request, code, PLAIN, format!("{out}\n"));
    }
    let Some(parsed) = text.and_then(|t| serde_json::from_str::<Value>(&t).ok()) else {
        let error = rpc_error(Value::Null, -32700, "Parse error");
        return reply(request, 400, JSON, error.to_string());
    };
    let batch = parsed.is_array();
    let messages: Vec<&Value> = match &parsed {
        Value::Array(a) => a.iter().collect(),
        one => vec![one],
    };
    let mut out: Vec<Value> = std::thread::scope(|scope| {
        let running: Vec<_> = messages
            .into_iter()
            .map(|m| {
                let caller = &caller;
                scope.spawn(move || handle_rpc(deps, caller, m))
            })
            .collect();
        running
            .into_iter()
            .filter_map(|t| t.join().ok().flatten())
            .collect()
    });
    if out.is_empty() {
        let _ = request.respond(Response::empty(202));
        return;
    }
    let answer = if batch {
        Value::Array(out)
    } else {
        out.remove(0)
    };
    reply(request, 200, JSON, answer.to_string());
}

impl McpServer {
    /// Listens on a free port of this computer only. `port` is 0 when that failed.
    pub fn start(deps: Arc<dyn ToolDeps>) -> (Self, Option<String>) {
        let tokens = Arc::new(Mutex::new(Tokens::default()));
        let server = Server::http("127.0.0.1:0").map(Arc::new);
        let (server, port, error) = match server {
            Ok(s) => {
                let port = s.server_addr().to_ip().map_or(0, |a| a.port());
                let (listening, known) = (s.clone(), tokens.clone());
                std::thread::spawn(move || {
                    for request in listening.incoming_requests() {
                        let (deps, known) = (deps.clone(), known.clone());
                        std::thread::spawn(move || serve(deps.as_ref(), &known, request));
                    }
                });
                (Some(s), port, None)
            }
            Err(e) => (None, 0, Some(e.to_string())),
        };
        (
            Self {
                server,
                tokens,
                port,
            },
            error,
        )
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/mcp", self.port)
    }

    /// The token an agent session presents; stable for the life of the session.
    pub fn issue(&self, session: &str) -> String {
        self.tokens
            .lock()
            .unwrap()
            .by_session
            .entry(session.into())
            .or_insert_with(|| hex(&random_bytes::<24>()))
            .clone()
    }

    pub fn revoke(&self, session: &str) {
        self.tokens.lock().unwrap().by_session.remove(session);
    }

    pub fn stop(&self) {
        if let Some(s) = &self.server {
            s.unblock();
        }
    }
}

impl Drop for McpServer {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(all(test, unix))]
#[path = "server_tests.rs"]
mod tests;
