//! A real terminal driven through `invoke`, as the window does it, in a temporary data folder.

use super::*;
use std::sync::Mutex;
use std::time::Instant;

#[derive(Default)]
pub struct Sink {
    pub events: Mutex<Vec<(String, Value)>>,
    pub data: Mutex<String>,
}

impl EventSink for Sink {
    fn emit(&self, channel: &str, payload: Value) {
        self.events.lock().unwrap().push((channel.into(), payload));
    }
    fn data(&self, _: &str, chunk: &str) {
        self.data.lock().unwrap().push_str(chunk);
    }
}

impl Sink {
    /// The payloads sent on a channel.
    pub fn named(&self, channel: &str) -> Vec<Value> {
        let events = self.events.lock().unwrap();
        events
            .iter()
            .filter(|e| e.0 == channel)
            .map(|e| e.1.clone())
            .collect()
    }
}

pub fn resources() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../resources")
        .canonicalize()
        .expect("the resources folder")
}

pub fn wait_until(what: &str, mut ok: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !ok() {
        assert!(Instant::now() < deadline, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A core whose shells see an empty home folder, so no history or settings of the person running the tests are
/// read or written.
pub fn test_core(dir: &std::path::Path, sink: Arc<Sink>) -> Arc<Core> {
    test_core_with(dir, sink, |_| {})
}

pub fn test_core_with(
    dir: &std::path::Path,
    sink: Arc<Sink>,
    change: impl FnOnce(&mut Machine),
) -> Arc<Core> {
    let home = dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let home = home.to_string_lossy().into_owned();
    let mut machine = Machine::default();
    for name in ["HOME", "ZDOTDIR"] {
        machine.env.insert(name.into(), home.clone());
    }
    machine.env.insert("HISTFILE".into(), "/dev/null".into());
    // settings files of agents are looked for under HOME, never where the person running the tests keeps theirs
    for name in ["CODEX_HOME", "CLAUDE_CONFIG_DIR", "XDG_CONFIG_HOME"] {
        machine.env.remove(name);
    }
    change(&mut machine);
    Core::start(
        Paths {
            user_data: dir.to_path_buf(),
            resources: resources(),
        },
        sink,
        machine,
    )
}

fn run(profile: &str) {
    let dir = tempfile::tempdir().unwrap();
    let sink = Arc::new(Sink::default());
    let core = test_core(dir.path(), sink.clone());
    let listed = core.invoke("profiles:list", json!({})).unwrap();
    let found = listed["profiles"].as_array().unwrap();
    if !found.iter().any(|p| p["id"] == profile) {
        return;
    }
    let cwd = dir.path().canonicalize().unwrap();
    let info = core
        .invoke(
            "session:create",
            json!({
                "profileId": profile, "kind": "shell", "cols": 100, "rows": 30,
                "cwd": { "env": "local", "path": cwd }
            }),
        )
        .unwrap();
    let id = info["id"].as_str().unwrap().to_string();
    let get = || core.sessions.get(&id).unwrap();
    wait_until("the prompt with integration", || {
        get().integration == IntegrationStatus::Active && get().phase == ShellPhase::Editing
    });
    let ok = core
        .invoke(
            "session:submit",
            json!({ "id": id, "command": "cd / && printf 'ส-%s\\n' done" }),
        )
        .unwrap();
    assert_eq!(ok, json!({ "ok": true }));
    wait_until("the output", || {
        sink.data.lock().unwrap().contains("ส-done")
    });
    wait_until("the new folder", || {
        get().cwd.is_some_and(|c| c.path() == "/")
    });
    core.invoke(
        "session:resize",
        json!({ "id": id, "cols": 80, "rows": 20 }),
    )
    .unwrap();
    core.invoke("session:ack", json!({ "id": id, "length": 10 }))
        .unwrap();
    core.invoke("session:close", json!({ "id": id })).unwrap();
    wait_until("the closed event", || {
        sink.events
            .lock()
            .unwrap()
            .iter()
            .any(|(c, v)| c == "session:closed" && v == &json!(id))
    });
    assert_eq!(core.invoke("session:list", Value::Null).unwrap(), json!([]));
}

#[test]
fn zsh_runs_commands_with_integration() {
    run("local:zsh");
}

#[test]
fn bash_runs_commands_with_integration() {
    run("local:bash-homebrew");
}

#[test]
fn unknown_channels_are_left_to_the_shell() {
    let dir = tempfile::tempdir().unwrap();
    let core = test_core(dir.path(), Arc::default());
    let unknown = core.invoke("window:minimize", Value::Null);
    assert_eq!(unknown, Err(CoreError::Unknown));
    assert!(matches!(
        core.invoke("session:close", json!({})),
        Err(CoreError::Failed(_))
    ));
}

#[test]
fn preferences_history_tabs_and_layouts_survive_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("preferences.json"),
        r#"{"prefs":{"theme":"light"},"wslZsh":{}}"#,
    )
    .unwrap();
    let sink = Arc::new(Sink::default());
    let core = test_core(dir.path(), sink.clone());
    assert_eq!(
        core.invoke("prefs:get", Value::Null).unwrap()["theme"],
        "light"
    );
    assert!(dir
        .path()
        .join("backup-before-1.0/preferences.json")
        .exists());
    let next = core.invoke("prefs:set", json!({ "fontSize": 18 })).unwrap();
    assert_eq!(
        (next["fontSize"].clone(), next["theme"].clone()),
        (json!(18), json!("light"))
    );
    // a layout is kept for a Space that exists
    let project = json!({ "cwd": { "env": "local", "path": dir.path() } });
    let made = core.invoke("spaces:ensureProject", project).unwrap();
    let space = made["value"]["id"].as_str().unwrap().to_string();
    core.invoke(
        "workspace:save",
        json!({ "snapshots": { space.as_str(): "{}" } }),
    )
    .unwrap();
    core.invoke(
        "workspace:saveBlocks",
        json!({ "blocks": { "gone": "[]" } }),
    )
    .unwrap();
    let info = core
        .invoke(
            "session:create",
            json!({ "profileId": "local:zsh", "kind": "shell", "cols": 80, "rows": 24 }),
        )
        .unwrap();
    let id = info["id"].as_str().unwrap().to_string();
    wait_until("the prompt", || {
        core.sessions.get(&id).unwrap().phase == ShellPhase::Editing
    });
    core.invoke("session:submit", json!({ "id": id, "command": "true" }))
        .unwrap();
    let search = || {
        core.invoke(
            "history:search",
            json!({ "sessionId": id, "prefix": "tr", "limit": 5 }),
        )
        .unwrap()
    };
    wait_until("the history entry", || search()[0]["command"] == "true");
    core.invoke("shell:shutdown", Value::Null).unwrap();
    drop(core);

    let core = test_core(dir.path(), Arc::default());
    let saved = core.invoke("session:saved", Value::Null).unwrap();
    assert_eq!(saved[0]["id"], id.as_str());
    let layouts = core.invoke("workspace:load", Value::Null).unwrap();
    assert_eq!(layouts, json!({ space.as_str(): "{}" }));
    assert_eq!(
        core.invoke("prefs:get", Value::Null).unwrap()["fontSize"],
        18
    );
}

#[test]
fn the_file_and_git_channels_answer_for_a_tab() {
    let dir = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    std::fs::write(work.path().join("b.txt"), "hi\n").unwrap();
    std::fs::create_dir(work.path().join("z")).unwrap();
    let sink = Arc::new(Sink::default());
    let core = test_core(dir.path(), sink);
    let info = core
        .invoke(
            "session:create",
            json!({ "profileId": "local:zsh", "kind": "shell", "cols": 80, "rows": 24,
                    "cwd": { "env": "local", "path": work.path() } }),
        )
        .unwrap();
    let id = info["id"].as_str().unwrap();
    wait_until("the folder", || {
        core.sessions.get(id).unwrap().cwd.is_some()
    });
    let ask = |channel: &str, mut payload: Value| {
        payload["sessionId"] = id.into();
        core.invoke(channel, payload).unwrap()
    };
    let list = ask("fs:list", json!({ "rel": "." }));
    assert_eq!(list["entries"][0], json!({ "name": "z", "isDir": true }));
    assert_eq!(ask("fs:read", json!({ "rel": "b.txt" }))["text"], "hi\n");
    assert_eq!(ask("fs:read", json!({ "rel": "../x" }))["error"], "denied");
    let copied = ask("fs:copy", json!({ "from": ["b.txt"], "toDir": "" }));
    assert_eq!(copied["results"][0]["to"], "b copy.txt");
    let moved = ask("fs:move", json!({ "from": ["b.txt"], "toDir": "z" }));
    assert_eq!(
        moved,
        json!({ "ok": true, "results": [{ "from": "b.txt", "to": "z/b.txt" }] })
    );
    assert_eq!(ask("git:changes", json!({})), Value::Null);
    assert_eq!(ask("git:branchPreflight", json!({}))["ok"], false);
    let refs = ask(
        "app:attachPaths",
        json!({ "paths": [work.path().join("z/b.txt")] }),
    );
    assert!(
        refs[0]["ref"].as_str().unwrap().ends_with("z/b.txt"),
        "{refs}"
    );
    core.invoke("shell:shutdown", Value::Null).unwrap();
}

#[test]
fn an_agent_tab_reports_its_status_through_the_hook_script() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let fake = dir.path().join("claude");
    let hook = resources().join("agent-hooks/arctri-hook.sh");
    let script = format!(
        "#!/bin/sh\ncase \"$1\" in --version) echo 9.9.9; exit;; --help) echo '  --settings <f>  --model <m>'; exit;; esac\n\
         echo '{{\"hook_event_name\":\"Stop\"}}' | sh '{}' claude\nsleep 30\n",
        hook.display()
    );
    std::fs::write(&fake, script).unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let sink = Arc::new(Sink::default());
    let core = test_core(dir.path(), sink);
    core.invoke(
        "prefs:set",
        json!({ "agentPaths": { "claude-code:local": fake } }),
    )
    .unwrap();
    let info = core
        .invoke(
            "session:create",
            json!({ "profileId": "local:zsh", "kind": "agent", "cols": 80, "rows": 24,
                    "cwd": { "env": "local", "path": dir.path() },
                    "agent": { "adapterId": "claude-code", "options": {} } }),
        )
        .unwrap();
    let id = info["id"].as_str().unwrap();
    wait_until("the finished status", || {
        core.invoke("agentStatus:list", Value::Null).unwrap()[0]["state"] == "finished"
    });
    core.invoke("session:close", json!({ "id": id })).unwrap();
    wait_until("the status to go", || {
        core.invoke("agentStatus:list", Value::Null).unwrap() == json!([])
    });
    core.invoke("shell:shutdown", Value::Null).unwrap();
}

#[cfg(unix)]
#[test]
fn spaces_channels_and_the_tool_server_work_through_the_core() {
    use crate::spaces::service::tests::repo;
    let dir = tempfile::tempdir().unwrap();
    let sink = Arc::new(Sink::default());
    let core = test_core(dir.path(), sink.clone());
    let (_root, project) = repo();
    let cwd = json!({ "env": "local", "path": project });
    let ask = |channel: &str, payload| core.invoke(channel, payload).unwrap();

    let made = ask("spaces:ensureProject", json!({ "cwd": cwd }));
    assert_eq!(made["ok"], true);
    let id = made["value"]["id"].clone();
    assert_eq!(ask("spaces:list", json!({}))[0]["name"], "proj");
    let set = json!({ "spaceId": id, "settings": { "setupCommand": "true", "maxAgentSpaces": 3 } });
    assert_eq!(ask("spaces:settingsSet", set), json!({ "ok": true }));
    let got = ask("spaces:settingsGet", json!({ "spaceId": id }));
    assert_eq!(got["settings"]["maxAgentSpaces"], 3);
    assert_eq!(
        ask("spaces:risk", json!({ "id": id })),
        json!({ "ok": false, "error": "No such Space." })
    );
    assert_eq!(ask("spaces:merge", json!({ "id": id }))["reason"], "git");
    assert_eq!(
        ask("spaces:rename", json!({ "id": id, "name": "Mine" }))["ok"],
        true
    );
    assert!(!sink.named("spaces:changed").is_empty());

    // a layout stays only while its Space exists
    let key = id.as_str().unwrap();
    let snapshots = json!({ "snapshots": { key: "{}", "gone": "{}" } });
    ask("workspace:save", snapshots);
    assert_eq!(ask("workspace:load", json!({})), json!({ key: "{}" }));

    assert_ne!(core.mcp.port, 0);
    let token = core.mcp.issue("tab");
    let out = std::process::Command::new("sh")
        .arg(resources().join("bin/arctri"))
        .args(["notify", "Hello"])
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", dir.path())
        .env("ARCTRI_MCP_URL", core.mcp.url())
        .env("ARCTRI_MCP_TOKEN", token)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(sink.named("agent:notify")[0]["title"], "Hello");
    core.invoke("shell:shutdown", json!({})).unwrap();
}

#[cfg(unix)]
#[test]
fn agent_settings_files_are_edited_under_the_given_home() {
    let dir = tempfile::tempdir().unwrap();
    let core = test_core(dir.path(), Arc::new(Sink::default()));
    let ask = |channel: &str, payload| core.invoke(channel, payload).unwrap();
    let env = json!({ "kind": "local" });
    let off = json!({ "enabled": false, "outdated": false, "available": true });
    let status = |action: &str| json!({ "env": env, "action": action });
    assert_eq!(ask("agents:antigravityHooks", status("status")), off);
    let on = ask("agents:antigravityHooks", status("enable"));
    assert_eq!(on["enabled"], true);
    assert_eq!(on["changed"], true);
    let file = dir.path().join("home/.gemini/config/hooks.json");
    assert!(std::fs::read_to_string(&file)
        .unwrap()
        .contains("arctri-hook.sh"));
    assert_eq!(
        ask("agents:antigravityHooks", status("disable"))["enabled"],
        false
    );

    let none = json!({ "enabled": false, "available": false });
    let codex = json!({ "sessionId": "gone", "action": "status" });
    assert_eq!(ask("agents:codexNotifications", codex), none);
    let got = ask("app:diagnostics", json!({}));
    assert_eq!(got["agentStatus"]["droppedEvents"], 0);
    core.invoke("shell:shutdown", json!({})).unwrap();
}

#[cfg(unix)]
#[test]
fn a_tab_held_by_the_background_process_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let held = || {
        let sink = Arc::new(Sink::default());
        let core = test_core_with(dir.path(), sink.clone(), |machine| {
            machine.daemon = Some(crate::daemon::tests::daemon_command());
            machine.env.insert("ARCTRI_E2E_DAEMON".into(), "1".into());
        });
        (core, sink)
    };
    let (core, first) = held();
    let info = core
        .invoke(
            "session:create",
            json!({ "profileId": "local:zsh", "kind": "shell", "cols": 80, "rows": 24 }),
        )
        .unwrap();
    let id = info["id"].as_str().unwrap().to_string();
    let prompt = |core: &Arc<Core>| {
        core.sessions
            .get(&id)
            .is_some_and(|i| i.phase == ShellPhase::Editing)
    };
    wait_until("the prompt", || prompt(&core));
    let submit = |core: &Arc<Core>, command: &str| {
        core.invoke("session:submit", json!({ "id": id, "command": command }))
            .unwrap();
    };
    submit(&core, "export KEPT=still-here; echo before-$((1+1))");
    // Enter is sent a moment after the text, so the phase alone would let the app quit before the command ran
    wait_until("the answer", || {
        first.data.lock().unwrap().contains("before-2") && prompt(&core)
    });
    let pid = core.sessions.get(&id).unwrap().pid;
    assert_eq!(
        core.invoke("shell:busyIds", json!(null)).unwrap(),
        json!([])
    );
    core.invoke("shell:shutdown", json!(null)).unwrap();
    drop(core);

    let (core, sink) = held();
    let back = core.sessions.get(&id).expect("the tab is back");
    assert_eq!((back.pid, back.state), (pid, SessionState::Running));
    // With blocks on, the shell integration clears the screen around every command (the window keeps the output as
    // blocks), so what comes back is the prompt and its input modes. History is covered by daemon/screen.rs.
    wait_until("its screen", || {
        sink.data.lock().unwrap().contains("\u{1b}[?2004h")
    });
    submit(&core, "echo $KEPT");
    wait_until("the same shell", || {
        sink.data.lock().unwrap().contains("still-here")
    });
    core.invoke("shell:shutdown", json!({ "endTerminals": true }))
        .unwrap();
}

#[test]
fn layouts_are_not_forgotten_when_the_workspaces_cannot_be_read() {
    let dir = tempfile::tempdir().unwrap();
    let kept = || {
        let db = rusqlite::Connection::open(dir.path().join("ui.db")).unwrap();
        crate::persistence::workspaces::load_all(&db).unwrap()
    };
    let core = test_core(dir.path(), Arc::default());
    let project = json!({ "cwd": { "env": "local", "path": dir.path() } });
    let made = core.invoke("spaces:ensureProject", project).unwrap();
    let space = made["value"]["id"].as_str().unwrap().to_string();
    let snapshot = json!({ "snapshots": { space.as_str(): "{}" } });
    core.invoke("workspace:save", snapshot).unwrap();
    core.invoke("shell:shutdown", Value::Null).unwrap();
    drop(core);

    // the list of workspaces is in the other file, and that one is broken
    for name in ["arctri.db-wal", "arctri.db-shm"] {
        let _ = std::fs::remove_file(dir.path().join(name));
    }
    std::fs::write(dir.path().join("arctri.db"), "not a database ".repeat(400)).unwrap();
    let core = test_core(dir.path(), Arc::default());
    core.invoke("workspace:load", Value::Null).unwrap();
    assert!(kept().contains_key(&space), "forgotten: {:?}", kept());
}
