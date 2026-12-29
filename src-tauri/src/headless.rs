//! What the installer and the release scripts ask of the app.

use crate::state::App;
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

/// `--install-agent-skills`, run by the installer right after it copies the app: puts Arctri's commands in the agents
/// found on this computer, prints how each ended as JSON and leaves, without a window.
pub const INSTALL_SKILLS_FLAG: &str = "--install-agent-skills";

pub fn install_skills(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let core = app.state::<App>().core.clone();
        let skills = |action: &str| core.invoke("agents:agentSkills", json!({ "action": action }));
        let answer = skills("status").and_then(|before| {
            let found = before
                .as_object()
                .is_some_and(|m| m.values().any(|v| v != "not-found"));
            if found {
                skills("enable")
            } else {
                Ok(before)
            }
        });
        match answer {
            Ok(Value::Object(mut states)) => {
                states.remove("changed");
                println!("{}", Value::Object(states));
                app.exit(0);
            }
            other => {
                eprintln!("installing agent skills failed: {other:?}");
                app.exit(1);
            }
        }
    });
}

/// `ARCTRI_SMOKE_OUT`, used by `scripts/smoke-installed.mjs`: waits until a shell reaches its prompt with shell
/// integration active, writes what it saw there and quits.
pub fn smoke(app: &AppHandle) {
    let Some(out) = std::env::var_os("ARCTRI_SMOKE_OUT") else {
        return;
    };
    let app = app.clone();
    std::thread::spawn(move || {
        let result = run_smoke(&app);
        let ok = result["ok"] == json!(true);
        if let Err(e) = std::fs::write(out, result.to_string()) {
            eprintln!("could not write the smoke result: {e}");
        }
        app.state::<App>().shutdown_core();
        app.exit(if ok { 0 } else { 1 });
    });
}

fn run_smoke(app: &AppHandle) -> Value {
    let state = app.state::<App>();
    let started = Instant::now();
    let profiles = state.ask("profiles:list", json!({}))["profiles"].clone();
    let ids: Vec<&str> = profiles
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p["id"].as_str())
        .collect();
    let profile = ["pwsh", "local:zsh"]
        .into_iter()
        .find(|want| ids.contains(want))
        .or_else(|| ids.iter().copied().find(|id| !id.starts_with("wsl:")));
    let created = profile.map(|profile| {
        state.ask(
            "session:create",
            json!({ "profileId": profile, "kind": "shell", "cols": 100, "rows": 30, "presentation": "blocks" }),
        )
    });
    let id = created.as_ref().and_then(|s| s["id"].as_str());
    while started.elapsed() < Duration::from_secs(90) && id.is_some() {
        let sessions = state.ask("session:list", Value::Null);
        let ready = sessions.as_array().and_then(|all| {
            all.iter().find(|s| {
                s["id"].as_str() == id && s["integration"] == "active" && s["phase"] == "editing"
            })
        });
        if let Some(session) = ready {
            return json!({
                "ok": true,
                "version": app.package_info().version.to_string(),
                "promptMs": started.elapsed().as_millis() as u64,
                "profiles": ids,
                "session": {
                    "shell": session["shell"], "integration": session["integration"],
                    "phase": session["phase"], "cwd": session["cwd"]["path"],
                },
            });
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    json!({ "ok": false, "profiles": ids, "sessions": state.ask("session:list", Value::Null) })
}
