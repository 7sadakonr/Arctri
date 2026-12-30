//! What the window needs from around it: the agents on this computer, the state of each agent tab, the menu bar,
//! the commands and the alert sounds.
pub mod commands;
pub mod dock;
pub mod folder;
pub mod fuzzy;
pub mod menu;
pub mod quit;
pub mod recent;
pub mod single;
pub mod sound;
pub mod update;

use crate::store::{CoreEvent, Store};
use arctri_core::types::EnvRef;
use gpui::{App, BorrowAppContext, Entity, Global, Window};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;

pub const REPO: &str = "https://github.com/7sadakonr/Arctri";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Agent {
    pub adapter_id: String,
    pub display_name: String,
    pub environments: Vec<AgentEnv>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct AgentEnv {
    pub env: EnvRef,
    pub installation: Option<Installation>,
    #[serde(default)]
    pub stopped: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Installation {
    pub resolved_path: String,
    pub version: Option<String>,
}

pub fn install_guide(adapter_id: &str) -> &'static str {
    match adapter_id {
        "claude-code" => "https://docs.claude.com/en/docs/claude-code/setup",
        "codex" => "https://github.com/openai/codex#installing-and-running-codex-cli",
        _ => "https://antigravity.google/docs/getting-started",
    }
}

/// What the status of an agent tab says (`agentStatus:changed`).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct AgentState {
    pub state: String,
    pub unread: bool,
    pub model: Option<String>,
    pub reason: Option<String>,
    /// Where the state was read from, and how sure that is.
    pub source: String,
    pub confidence: String,
    /// When the state last changed (ms).
    pub since: i64,
    #[serde(rename = "agentSessionId")]
    pub agent_session: Option<String>,
}

/// What a command asked a view to show when it opens.
#[derive(Clone, PartialEq, Debug)]
pub enum Request {
    /// The palette, listing only sessions.
    Sessions,
    /// The palette, asking for the address of a repository to clone.
    Clone,
    /// Settings, at this category.
    Settings(&'static str),
}

#[derive(Default)]
pub struct System {
    pub agents: Vec<Agent>,
    pub detecting: bool,
    pub statuses: HashMap<String, AgentState>,
    pub request: Option<Request>,
}

impl Global for System {}

pub fn system(cx: &App) -> &System {
    cx.global::<System>()
}

pub fn request(request: Request, cx: &mut App) {
    cx.update_global::<System, _>(|s, _| s.request = Some(request));
}

pub fn take_request(cx: &mut App) -> Option<Request> {
    cx.update_global::<System, _>(|s, _| s.request.take())
}

/// Looks for the agent programs again. `fresh` ignores what was found a moment ago.
pub fn detect_agents(store: &Entity<Store>, fresh: bool, cx: &mut App) {
    cx.update_global::<System, _>(|s, _| s.detecting = true);
    let found = store
        .read(cx)
        .backend
        .call("agents:detect", json!({ "refresh": fresh }));
    cx.spawn(async move |cx| {
        let answer = found.await;
        cx.update(|cx| {
            cx.update_global::<System, _>(|s, _| {
                s.detecting = false;
                if let Ok(Ok(value)) = answer {
                    s.agents = serde_json::from_value(value).unwrap_or_default();
                }
            });
        });
    })
    .detach();
}

fn set_status(id: &str, status: &Value, cx: &mut App) {
    cx.update_global::<System, _>(|s, _| match AgentState::deserialize(status) {
        Ok(state) => {
            s.statuses.insert(id.to_string(), state);
        }
        Err(_) => {
            s.statuses.remove(id);
        }
    });
}

/// Called once, before the views of the window are made.
pub fn init(store: &Entity<Store>, window: &mut Window, cx: &mut App) {
    // a second window keeps what the first one has learned
    if !cx.has_global::<System>() {
        cx.set_global(System::default());
    }
    cx.subscribe(store, |_, event: &CoreEvent, cx| {
        if event.channel == "agentStatus:changed" {
            if let Some(id) = event.payload["id"].as_str() {
                set_status(id, &event.payload["status"], cx);
            }
        }
    })
    .detach();
    let listed = store.read(cx).backend.call("agentStatus:list", Value::Null);
    cx.spawn(async move |cx| {
        let Ok(Ok(Value::Array(all))) = listed.await else {
            return;
        };
        cx.update(|cx| {
            for status in all {
                if let Some(id) = status["sessionId"].as_str() {
                    set_status(id, &status, cx);
                }
            }
        });
    })
    .detach();
    detect_agents(store, false, cx);
    menu::follow(store, window, cx);
}

/// Whether Ctrl is down right now. On a Mac GPUI turns Ctrl+click into a right click and drops the modifier.
pub fn control_held() -> bool {
    #[cfg(test)]
    let forced = CONTROL.with(|c| c.get());
    #[cfg(not(test))]
    let forced = false;
    #[cfg(target_os = "macos")]
    let down = objc2_app_kit::NSEvent::modifierFlags_class()
        .contains(objc2_app_kit::NSEventModifierFlags::Control);
    #[cfg(not(target_os = "macos"))]
    let down = false;
    forced || down
}

#[cfg(test)]
thread_local!(static CONTROL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

#[cfg(test)]
pub fn hold_control_for_test(held: bool) {
    CONTROL.with(|c| c.set(held));
}
