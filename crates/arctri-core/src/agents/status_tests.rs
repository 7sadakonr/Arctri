use super::*;

#[derive(Clone, Default)]
struct Fake {
    log: Arc<Mutex<Vec<String>>>,
}

impl StatusDeps for Fake {
    fn accepts_events(&self, id: &str) -> bool {
        id != "shell"
    }
    fn transcript_file(&self, _: &str, path: &str) -> Option<PathBuf> {
        Some(path.into())
    }
    fn activity(&self, _: &str, activity: Option<&str>) {
        if let Some(a) = activity {
            self.log.lock().unwrap().push(format!("activity:{a}"));
        }
    }
    fn topic(&self, _: &str, _: Option<&str>) {}
    fn changed(&self, _: &str, status: Option<&Status>) {
        let text = status.map_or("cleared".into(), |s| format!("{:?}", s.event.state));
        self.log.lock().unwrap().push(text);
    }
}

fn hook(dir: &std::path::Path, n: u64, nonce: &str, payload: &str) {
    let body = format!(
        r#"{{"nonce":"{nonce}","agent":"claude","ts":{},"payload":{payload}}}"#,
        1_700_000_000_000_u64 + n
    );
    std::fs::write(dir.join(format!("{n:05}.json")), body).unwrap();
}

#[test]
fn follows_an_agent_through_its_hook_files() {
    let root = tempfile::tempdir().unwrap();
    let fake = Fake::default();
    let service = StatusService::new(root.path().into(), Box::new(fake.clone()));
    let dir = service.watch("s", "secret");
    service.begin("s", AgentId::ClaudeCode, None);
    assert_eq!(service.state_of("s"), Some(State::Starting));

    hook(&dir, 1, "wrong", r#"{"hook_event_name":"Stop"}"#);
    hook(
        &dir,
        2,
        "secret",
        r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"description":"Run tests"}}"#,
    );
    service.drain("s", false);
    assert_eq!(service.state_of("s"), Some(State::Working));
    assert!(fake
        .log
        .lock()
        .unwrap()
        .contains(&"activity:Run tests".to_string()));
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);

    hook(
        &dir,
        3,
        "secret",
        r#"{"hook_event_name":"PermissionRequest","tool_name":"Bash"}"#,
    );
    service.drain("s", false);
    let status = &service.list()[0];
    assert!(status.unread && status.event.state == State::NeedsApproval);
    service.set_active(Some("s"));
    assert!(!service.list()[0].unread);
    service.user_input("s", true);
    assert_eq!(service.list()[0].event.reason, Some("interrupted"));

    service.report(
        "s",
        AgentId::ClaudeCode,
        &AgentReport {
            state: ReportedState::Done,
            message: Some("ok".into()),
        },
        Source::McpReport,
    );
    hook(
        &dir,
        9_000_000_000,
        "secret",
        r#"{"hook_event_name":"PostToolUse","tool_name":"x"}"#,
    );
    service.drain("s", false);
    assert_eq!(service.state_of("s"), Some(State::Finished));

    service.exited("s", AgentId::ClaudeCode, Some(1));
    service.apply(
        Event::new(
            "s",
            AgentId::ClaudeCode,
            State::Working,
            Source::ClaudeHook,
            now_ms(),
            "x",
        ),
        None,
    );
    assert_eq!(service.state_of("s"), Some(State::Exited));
    service.forget("s");
    assert!(!dir.exists() && service.list().is_empty());
}

#[test]
fn a_tab_without_hooks_or_agent_is_left_alone() {
    let root = tempfile::tempdir().unwrap();
    let service = StatusService::new(root.path().into(), Box::new(Fake::default()));
    service.begin("s", AgentId::Codex, Some("no-hooks-cli"));
    let status = serde_json::to_value(&service.list()[0]).unwrap();
    assert_eq!(status["state"], "unknown");
    assert_eq!(status["reason"], "no-hooks-cli");
    assert_eq!(status["agentId"], "codex");
    assert_eq!(service.no_hooks_reason("s"), Some("no-hooks-shell"));
    service.apply(
        Event::new(
            "shell",
            AgentId::Codex,
            State::Working,
            Source::ClaudeHook,
            now_ms(),
            "x",
        ),
        None,
    );
    assert!(!service.has("shell"));
    assert_eq!(
        last_set_model("a Set model to `x` b Set model to `Opus 5`"),
        Some("Opus 5")
    );
}
