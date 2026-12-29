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

mod team {
    use super::*;
    use crate::agents::team::{MemberState, TeamMember};

    #[derive(Default, Clone)]
    struct Seen(Arc<Mutex<Vec<String>>>);

    impl StatusDeps for Seen {
        fn accepts_events(&self, _: &str) -> bool {
            true
        }
        fn transcript_file(&self, _: &str, path: &str) -> Option<PathBuf> {
            Some(path.into())
        }
        fn activity(&self, _: &str, _: Option<&str>) {}
        fn topic(&self, _: &str, _: Option<&str>) {}
        fn changed(&self, _: &str, status: Option<&Status>) {
            if let Some(s) = status {
                let state = serde_json::to_value(s.event.state).unwrap();
                let member = s
                    .member
                    .as_ref()
                    .map_or(String::new(), |m| format!(":{}", m.name));
                self.0
                    .lock()
                    .unwrap()
                    .push(format!("{}{member}", state.as_str().unwrap()));
            }
        }
    }

    fn member(state: MemberState) -> Vec<TeamMember> {
        vec![TeamMember {
            id: Some("g".into()),
            name: "gamma".into(),
            state: Some(state),
            asked_at: (state == MemberState::NeedsApproval).then_some(1),
            ..Default::default()
        }]
    }

    fn hook(svc: &StatusService, event: &str, extra: serde_json::Value) {
        let mut payload = serde_json::json!({ "hook_event_name": event, "session_id": "L1" });
        payload
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let envelope =
            serde_json::json!({ "nonce": "n", "agent": "claude", "payload": payload }).to_string();
        svc.apply(
            crate::agents::parse::parse_envelope(&envelope, "n", "a", crate::util::now_ms())
                .unwrap(),
            None,
        );
    }

    fn service() -> (Arc<StatusService>, Seen, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let seen = Seen::default();
        let svc = StatusService::new(dir.path().into(), Box::new(seen.clone()));
        (svc, seen, dir)
    }

    #[test]
    fn the_notification_after_a_members_request_is_not_the_agents_own() {
        let (svc, seen, _dir) = service();
        hook(&svc, "UserPromptSubmit", serde_json::json!({}));
        svc.set_team("a", &member(MemberState::NeedsApproval));
        hook(
            &svc,
            "Notification",
            serde_json::json!({ "notification_type": "permission_prompt" }),
        );
        svc.set_team("a", &member(MemberState::Working));
        assert_eq!(
            *seen.0.lock().unwrap(),
            ["working", "needs-approval:gamma", "working"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn is_finished_once_when_the_whole_team_is() {
        let (svc, seen, _dir) = service();
        hook(&svc, "UserPromptSubmit", serde_json::json!({}));
        svc.set_team("a", &member(MemberState::Working));
        hook(&svc, "Stop", serde_json::json!({}));
        svc.set_team("a", &member(MemberState::Idle));
        assert_eq!(svc.state_of("a"), Some(State::Working));
        crate::core::tests::wait_until("the team to settle", || {
            svc.state_of("a") == Some(State::Finished)
        });
        let finished = seen
            .0
            .lock()
            .unwrap()
            .iter()
            .filter(|s| *s == "finished")
            .count();
        assert_eq!(finished, 1);
    }

    #[test]
    fn finds_the_transcript_of_a_member_next_to_the_sessions() {
        let (svc, _, _dir) = service();
        assert!(svc.subagent_transcript_file("a", "a1").is_none());
        hook(
            &svc,
            "UserPromptSubmit",
            serde_json::json!({ "transcript_path": "/h/.claude/projects/p/S1.jsonl" }),
        );
        assert_eq!(
            svc.subagent_transcript_file("a", "a1"),
            Some("/h/.claude/projects/p/S1/subagents/agent-a1.jsonl".into())
        );
        assert!(svc
            .subagent_transcript_file("a", "../../etc/passwd")
            .is_none());
        assert!(svc.subagent_transcript_file("a", "").is_none());
    }
}
