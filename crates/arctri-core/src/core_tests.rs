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

pub fn resources() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../resources")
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
    let home = dir.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let home = home.to_string_lossy().into_owned();
    let mut machine = Machine::default();
    for name in ["HOME", "ZDOTDIR"] {
        machine.env.insert(name.into(), home.clone());
    }
    machine.env.insert("HISTFILE".into(), "/dev/null".into());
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
