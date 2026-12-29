//! `mcp/tools.ts`: the tools an agent is offered, over MCP and (the same ones) as the `arctri` command.

use super::service::{CreateArgs, SpaceService, WaitUntil};
use crate::agents::parse::State as AgentState;
use crate::osc::{clean_report_message, AgentReport, ReportedState};
use crate::types::*;
use serde_json::{json, Map, Value};
use std::sync::LazyLock;
use std::time::Duration;

pub trait ToolDeps: Send + Sync {
    fn service(&self) -> &SpaceService;
    /// The folder the calling session is in (a tab's cwd).
    fn cwd_of(&self, session: &str) -> Option<EnvPath>;
    fn status_of(&self, session: &str) -> Option<AgentState>;
    /// The caller reports its own status; false when no agent runs in that tab.
    fn report(&self, session: &str, report: AgentReport) -> bool;
    /// The caller asks for a notification; false when it was held back.
    fn notify(&self, session: &str, title: &str, body: &str) -> bool;
    /// The command the person set to check a task in the folder; empty when there is none.
    fn task_gate(&self, session: &str, dir: &str) -> String;
}

/// Name, description, inputs (the words say the type) and required inputs, as the Electron app has them.
static DEFS: LazyLock<Vec<Value>> =
    LazyLock::new(|| serde_json::from_str(include_str!("tools.json")).expect("the tool list"));

pub fn is_tool(name: &str) -> bool {
    DEFS.iter().any(|d| d["name"] == name)
}

/// `boolean?`, `number?`, `"a" | "b"?` (an enum), else a string.
fn property_schema(v: &str) -> Value {
    let choices: Vec<&str> = v
        .split('"')
        .skip(1)
        .step_by(2)
        .filter(|s| !s.is_empty())
        .collect();
    if choices.len() > 1 {
        let mut out = json!({ "type": "string", "enum": choices });
        if let Some((_, rest)) = v.split_once(':') {
            out["description"] = rest.trim().into();
        }
        out
    } else if v.starts_with("boolean") {
        json!({ "type": "boolean" })
    } else if v.starts_with("number") {
        json!({ "type": "number", "description": v })
    } else {
        json!({ "type": "string", "description": v })
    }
}

pub fn tool_list() -> Vec<Value> {
    DEFS.iter()
        .map(|d| {
            let properties: Map<String, Value> = d["input"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(k, v)| (k.clone(), property_schema(v.as_str().unwrap_or(""))))
                .collect();
            json!({ "name": d["name"], "description": d["description"],
                "inputSchema": { "type": "object", "properties": properties, "required": d["required"] } })
        })
        .collect()
}

type Answer<T> = Result<T, String>;

fn invalid(why: impl std::fmt::Display) -> String {
    format!("Invalid arguments: {why}")
}

struct Args<'a>(&'a Map<String, Value>);

impl<'a> Args<'a> {
    fn text(&self, key: &str, min: usize, max: usize) -> Answer<Option<&'a str>> {
        let Some(v) = self.0.get(key) else {
            return Ok(None);
        };
        let s = v
            .as_str()
            .ok_or_else(|| invalid(format!("{key} must be a string")))?;
        let length = s.encode_utf16().count();
        if length < min || length > max {
            return Err(invalid(format!(
                "{key} must be {min} to {max} characters long"
            )));
        }
        Ok(Some(s))
    }
    fn need(&self, key: &str, min: usize, max: usize) -> Answer<&'a str> {
        self.text(key, min, max)?
            .ok_or_else(|| invalid(format!("{key} is required")))
    }
    fn id(&self) -> Answer<&'a str> {
        self.need("id", 1, 100)
    }
    fn choice(&self, key: &str, all: &[&str]) -> Answer<Option<&'a str>> {
        match self.text(key, 0, 100)? {
            Some(s) if !all.contains(&s) => {
                Err(invalid(format!("{key} must be one of {}", all.join(", "))))
            }
            other => Ok(other),
        }
    }
    fn flag(&self, key: &str) -> Answer<bool> {
        match self.0.get(key) {
            None => Ok(false),
            Some(Value::Bool(b)) => Ok(*b),
            Some(_) => Err(invalid(format!("{key} must be true or false"))),
        }
    }
    fn number(&self, key: &str, min: u64, max: u64) -> Answer<Option<u64>> {
        let Some(v) = self.0.get(key) else {
            return Ok(None);
        };
        v.as_f64()
            .filter(|n| n.fract() == 0.0 && *n >= min as f64 && *n <= max as f64)
            .map(|n| Some(n as u64))
            .ok_or_else(|| invalid(format!("{key} must be a whole number from {min} to {max}")))
    }
    fn agent(&self) -> Answer<Option<AgentId>> {
        let found = self.choice("agent", &["claude-code", "codex", "antigravity"])?;
        Ok(found.and_then(|a| serde_json::from_value(a.into()).ok()))
    }
}

fn brief(deps: &dyn ToolDeps, s: &Space) -> Value {
    let agent = s.session_ids.iter().find_map(|x| deps.status_of(x));
    let mut out = json!({ "id": s.id, "name": s.name, "branch": s.branch, "base": s.base_branch,
        "createdBy": s.created_by });
    if let Some(p) = &s.parent_id {
        out["parent"] = p.clone().into();
    }
    out["state"] = json!(s.state);
    out["agent"] = agent.map_or_else(|| "unknown".into(), |a| json!(a));
    out
}

fn to_value(v: impl serde::Serialize) -> Answer<Value> {
    serde_json::to_value(v).map_err(|e| e.to_string())
}

/// Runs one tool for the agent in session `caller`. The error is a message the agent can act on.
pub fn call_tool(deps: &dyn ToolDeps, caller: &str, name: &str, raw: &Value) -> Answer<Value> {
    if !is_tool(name) {
        return Err(format!("Unknown tool {name}"));
    }
    let empty = Map::new();
    let a = Args(match raw {
        Value::Null => &empty,
        Value::Object(o) => o,
        _ => return Err(invalid("expected an object")),
    });
    let service = deps.service();
    let own = service.space_of_session(caller);
    let cwd = own
        .as_ref()
        .map(|o| o.path.clone())
        .or_else(|| deps.cwd_of(caller));

    let need = |id: &str| service.get(id).ok_or_else(|| "No such Space.".to_string());
    let inside = |root: &str| {
        cwd.as_ref().is_some_and(|c| {
            let at = c.path();
            at == root
                || at.starts_with(&format!("{root}/"))
                || at.starts_with(&format!("{root}\\"))
        })
    };
    let same_repo = |s: &Space| match &own {
        Some(o) => s.repo_root.path() == o.repo_root.path(),
        None => inside(s.repo_root.path()),
    };

    match name {
        "space_create" => {
            let prompt = a.need("prompt", 1, 20_000)?;
            let title = a.text("name", 0, 60)?;
            let agent = a.agent()?;
            let base = a.text("base", 0, 200)?;
            let isolate = a.0.get("isolate").is_none() || a.flag("isolate")?;
            if !isolate {
                let (space, tab) =
                    service.open_agent_here(caller, cwd.as_ref(), prompt, agent, false)?;
                return Ok(
                    json!({ "opened": "agent beside you", "space": space.name, "tab": tab }),
                );
            }
            let cwd = cwd.ok_or("Cannot tell which repository you are in.")?;
            let s = service.create(CreateArgs {
                cwd: Some(cwd),
                prompt: Some(prompt.into()),
                caller: Some(caller.into()),
                name: title.filter(|s| !s.is_empty()).map(String::from),
                agent_id: agent,
                base_branch: base.filter(|s| !s.is_empty()).map(String::from),
                ..Default::default()
            })?;
            Ok(brief(deps, &s))
        }
        "agent_spawn" => {
            let prompt = a.need("prompt", 1, 20_000)?;
            let agent = a.agent()?;
            let down = a.choice("direction", &["right", "down"])? == Some("down");
            let (space, id) = service.open_agent_here(caller, cwd.as_ref(), prompt, agent, down)?;
            Ok(
                json!({ "id": id, "workspace": space.name, "next": "agent_wait with this id, then agent_read" }),
            )
        }
        "agent_list" => Ok(service.list_agents(caller).into()),
        "agent_read" => {
            let id = a.id()?;
            let lines = a.number("lines", 1, 500)?.unwrap_or(80);
            Ok(service.read_agent(caller, id, lines as u32)?.into())
        }
        "agent_wait" => {
            let id = a.id()?;
            let until = match a.choice("until", &["stopped", "blocked", "done"])? {
                Some("blocked") => WaitUntil::Blocked,
                Some("done") => WaitUntil::Done,
                _ => WaitUntil::Stopped,
            };
            let ms = a.number("timeoutMs", 1000, 600_000)?.unwrap_or(120_000);
            to_value(service.wait_agent(caller, id, until, Duration::from_millis(ms))?)
        }
        "agent_send" => {
            let id = a.id()?;
            let message = a.need("message", 1, 20_000)?;
            let queued = service.send_to_agent(caller, id, message)?;
            Ok(json!({ "queued": queued }))
        }
        "agent_close" => {
            let id = a.id()?;
            service.close_agent(caller, id)?;
            Ok(json!({ "closed": id }))
        }
        "agent_report_status" => {
            let word = a
                .choice("state", &["working", "blocked", "done", "idle"])?
                .ok_or_else(|| invalid("state is required"))?;
            let message = a.text("message", 0, 1000)?.and_then(clean_report_message);
            let state = match word {
                "working" => ReportedState::Working,
                "blocked" => ReportedState::Blocked,
                "done" => ReportedState::Done,
                _ => ReportedState::Idle,
            };
            if !deps.report(caller, AgentReport { state, message }) {
                return Err(
                    "Arctri cannot tell which tab you run in, so the status was not shown.".into(),
                );
            }
            Ok(json!({ "reported": word }))
        }
        "notify" => {
            let title =
                clean_report_message(a.need("title", 1, 200)?).ok_or("The title is empty.")?;
            let body = a
                .text("body", 0, 1000)?
                .and_then(clean_report_message)
                .unwrap_or_default();
            let short: String = title.chars().take(80).collect();
            Ok(if deps.notify(caller, &short, &body) {
                json!({ "sent": true })
            } else {
                json!({ "sent": false, "note": "Held back: too soon after the last notification." })
            })
        }
        "space_list" => Ok(service
            .list()
            .iter()
            .filter(|s| same_repo(s))
            .map(|s| {
                let mut out = brief(deps, s);
                out["mine"] = service.can_manage(s, Some(caller)).into();
                out
            })
            .collect::<Vec<_>>()
            .into()),
        "space_status" => {
            let s = need(a.id()?)?;
            if !same_repo(&s) {
                return Err("No such Space.".into());
            }
            let mut out = brief(deps, &s);
            if let (Some(o), Value::Object(diff)) =
                (out.as_object_mut(), to_value(service.diff(&s.id)?)?)
            {
                o.extend(diff);
            }
            Ok(out)
        }
        "space_diff" => {
            let id = a.id()?;
            let full = a.flag("full")?;
            let s = need(id)?;
            if !same_repo(&s) {
                return Err("No such Space.".into());
            }
            if full {
                Ok(service.diff_text(&s.id)?.into())
            } else {
                to_value(service.diff(&s.id)?)
            }
        }
        "space_send" => {
            let id = a.id()?;
            let message = a.need("message", 1, 20_000)?;
            let s = need(id)?;
            if !service.can_manage(&s, Some(caller)) {
                return Err("Only the agent that created a Space can send to it.".into());
            }
            Ok(json!({ "queued": service.send(&s.id, message)? }))
        }
        "space_merge" => {
            let s = match a.text("id", 1, 100)? {
                Some(id) => Some(need(id)?),
                None => own.clone(),
            };
            let s = s.filter(|s| s.kind == SpaceKind::Worktree).ok_or(
                "You are not working in a task Space. Pass the id of a Space you created.",
            )?;
            service.merge(&s.id, Some(caller)).map_err(|e| e.message)?;
            Ok(json!({ "merged": s.branch, "into": s.base_branch }))
        }
        "space_delete" => {
            let id = a.id()?;
            let force = a.flag("force")?;
            let s = need(id)?;
            service.remove(&s.id, force, Some(caller))?;
            Ok(json!({ "deleted": s.name }))
        }
        _ => Err(format!("Unknown tool {name}")),
    }
}

/// The text of a form field as what the tool wants: its input description says which are numbers and booleans.
pub fn coerce_cli_args(name: &str, params: &[(String, String)]) -> Value {
    let def = DEFS.iter().find(|d| d["name"] == name);
    let mut out = Map::new();
    for (k, v) in params {
        let kind = def.and_then(|d| d["input"][k].as_str()).unwrap_or("");
        let value = if kind.starts_with("number") {
            let n = if v.trim().is_empty() {
                Some(0.0)
            } else {
                v.trim().parse::<f64>().ok()
            };
            n.map_or_else(|| Value::String(v.clone()), |n| json!(n))
        } else if kind.starts_with("boolean") {
            (v == "true" || v == "1").into()
        } else {
            v.clone().into()
        };
        out.insert(k.clone(), value);
    }
    out.into()
}

/// Who is calling: the tab, its workspace and folder, and the state of its agent.
pub fn whoami(deps: &dyn ToolDeps, caller: &str) -> Value {
    let space = deps.service().space_of_session(caller);
    let mut out = json!({ "session": caller });
    if let Some(s) = &space {
        out["workspace"] = s.name.clone().into();
        if !s.branch.is_empty() {
            out["branch"] = s.branch.clone().into();
        }
    }
    // as the Electron app answers: a Space's folder with its environment, a tab's as its path
    let cwd = match &space {
        Some(s) => Some(json!(s.path)),
        None => deps.cwd_of(caller).map(|c| c.path().into()),
    };
    if let Some(cwd) = cwd {
        out["cwd"] = cwd;
    }
    out["state"] = deps
        .status_of(caller)
        .map_or_else(|| "unknown".into(), |s| json!(s));
    out
}

/// Runs a tool for the `arctri` command and answers in text: a string as it is, anything else as indented JSON.
pub fn call_tool_text(
    deps: &dyn ToolDeps,
    caller: &str,
    name: &str,
    params: &[(String, String)],
) -> Answer<String> {
    let out = if name == "whoami" {
        whoami(deps, caller)
    } else {
        call_tool(deps, caller, name, &coerce_cli_args(name, params))?
    };
    Ok(match out {
        Value::String(s) => s,
        other => serde_json::to_string_pretty(&other).map_err(|e| e.to_string())?,
    })
}
