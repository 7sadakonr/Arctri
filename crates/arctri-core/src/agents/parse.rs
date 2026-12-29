//! `status/parse.ts`: what the hook script writes, turned into status events. Only event names, tool names and ids
//! are read; anything not listed is not guessed at.

use super::team::{Phase, SubagentEvent, TaskEvent};
use crate::text::clean_agent_topic;
use crate::types::AgentId;
use regex::Regex;
use serde::Serialize;
use serde_json::Value;
use std::sync::LazyLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    Unknown,
    Starting,
    Ready,
    Working,
    Waiting,
    NeedsApproval,
    Finished,
    Exited,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Source {
    ClaudeHook,
    CodexNotify,
    AntigravityHook,
    AntigravityTitle,
    TerminalSignal,
    #[serde(rename = "osc-7501")]
    Osc7501,
    McpReport,
    Pty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Confidence {
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Detail {
    pub event: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notification_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    pub session_id: String,
    pub agent_id: AgentId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_session_id: Option<String>,
    pub state: State,
    pub timestamp: i64,
    pub source: Source,
    pub confidence: Confidence,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<Detail>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    // these go elsewhere, never into the status
    #[serde(skip)]
    pub activity: Option<String>,
    /// `Some(None)` clears the title.
    #[serde(skip)]
    pub topic: Option<Option<String>>,
    #[serde(skip)]
    pub transcript_path: Option<String>,
    /// Something that happened inside a subagent or teammate: it never changes the agent's own state.
    #[serde(skip)]
    pub subagent: Option<SubagentEvent>,
    /// A change to the task list of the agent's team.
    #[serde(skip)]
    pub task: Option<TaskEvent>,
    /// The subagents the agent said are still running (its Stop lists them).
    #[serde(skip)]
    pub running: Option<Vec<String>>,
}

impl Event {
    pub fn new(
        session: &str,
        agent: AgentId,
        state: State,
        source: Source,
        now: i64,
        event: &str,
    ) -> Self {
        Self {
            session_id: session.into(),
            agent_id: agent,
            agent_session_id: None,
            state,
            timestamp: now,
            source,
            confidence: Confidence::High,
            detail: Some(Detail {
                event: event.into(),
                ..Default::default()
            }),
            reason: None,
            model: None,
            message: None,
            activity: None,
            topic: None,
            transcript_path: None,
            subagent: None,
            task: None,
            running: None,
        }
    }

    pub fn event(&self) -> &str {
        self.detail.as_ref().map_or("", |d| &d.event)
    }
}

fn text<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

fn limited(v: &Value, key: &str, max: usize) -> Option<String> {
    text(v, key)
        .filter(|s| s.chars().count() <= max)
        .map(String::from)
}

/// A model name is shown as it is reported, so it must be plain.
pub fn clean_model(m: &str) -> Option<String> {
    static MODEL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[A-Za-z0-9._:/@+()-]+( [A-Za-z0-9._:/@+()-]+)*$").unwrap());
    (m.len() <= 80 && MODEL.is_match(m)).then(|| m.to_string())
}

fn payload_model(m: Option<&Value>) -> Option<String> {
    match m? {
        Value::String(s) => clean_model(s),
        v => ["display_name", "id"]
            .iter()
            .find_map(|k| clean_model(text(v, k)?)),
    }
}

/// A transcript is followed only when its path is plain and absolute.
pub fn clean_transcript_path(p: &str) -> Option<String> {
    static SAFE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^/[A-Za-z0-9._/@+ -]+\.jsonl$").unwrap());
    (!p.contains("..") && p.len() <= 1000 && SAFE.is_match(p)).then(|| p.to_string())
}

fn base_name(p: &str) -> &str {
    p.split(['/', '\\']).rfind(|s| !s.is_empty()).unwrap_or(p)
}

/// What an agent is doing with one tool call, as a short label: the description it wrote, or the file it works on.
/// Never a command, file content or output.
pub fn activity_of(tool: &str, input: Option<&Value>) -> Option<String> {
    let i = input.cloned().unwrap_or(Value::Null);
    let get = |k: &str| text(&i, k);
    let file = |verb: &str, keys: [&str; 2]| {
        keys.iter()
            .find_map(|k| get(k))
            .map(|f| format!("{verb} {}", base_name(f)))
    };
    let active = |list: &str, field: &str| {
        i.get(list)?
            .as_array()?
            .iter()
            .find(|t| text(t, "status") == Some("in_progress"))
            .and_then(|t| text(t, field))
            .map(String::from)
    };
    let label = match tool {
        "Bash" | "Agent" | "Task" => get("description").map(String::from),
        "Edit" | "Write" | "Read" | "NotebookEdit" => file(tool, ["file_path", "notebook_path"]),
        "TodoWrite" => active("todos", "activeForm"),
        "run_command" => get("toolSummary").map(String::from),
        "read_file" | "view_file" => file("Read", ["Path", "AbsolutePath"]),
        "edit_file" | "replace_file_content" | "multi_replace_file_content" => {
            file("Edit", ["Path", "TargetFile"])
        }
        "write_file" | "write_to_file" => file("Write", ["Path", "TargetFile"]),
        "invoke_subagent" => get("Role").map(String::from),
        "grep_search" => Some(get("Query").map_or("Search".into(), |q| format!("Search {q}"))),
        "find_by_name" => Some(get("Pattern").map_or("Find files".into(), |p| format!("Find {p}"))),
        "list_dir" => Some(get("DirectoryPath").map_or("List directory".into(), |d| {
            format!("List {}", base_name(d))
        })),
        "search_web" => Some(get("query").map_or("Web search".into(), |q| format!("Web {q}"))),
        "run_workflow" => get("Description").map(String::from),
        "ask_question" => Some("Asking question".into()),
        "update_steps" => active("steps", "title"),
        _ => None,
    };
    let label = label.unwrap_or_else(|| tool.to_string());
    clean_agent_topic(&label.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// What a Stop says still runs in the background; `None` for an unexpected shape, which is ignored rather than a reason
/// to drop the event.
fn background_tasks(p: &Value) -> Option<&Vec<Value>> {
    let all = p["background_tasks"]
        .as_array()
        .filter(|a| a.len() <= 200)?;
    let fields = [("id", 100), ("type", 40), ("status", 40)];
    let fits = |t: &Value| {
        t.is_object()
            && fields
                .iter()
                .all(|&(key, max)| t.get(key).is_none() || limited(t, key, max).is_some())
    };
    all.iter().all(fits).then_some(all)
}

fn runs_a_subagent(task: &Value) -> bool {
    task["type"] == "subagent" && task["status"] == "running"
}

fn claude(p: &Value, session: &str, now: i64) -> Option<Event> {
    let event = limited(p, "hook_event_name", 80)?;
    let tool = limited(p, "tool_name", 200);
    let notification = limited(p, "notification_type", 80);
    let mut ev = Event::new(
        session,
        AgentId::ClaudeCode,
        State::Working,
        Source::ClaudeHook,
        now,
        &event,
    );
    ev.agent_session_id = limited(p, "session_id", 200);
    ev.task = task_event(p, &event);
    // these, and whatever happens inside a member, concern the team only: the state is never reduced
    let in_member = text(p, "agent_id").is_some_and(|s| !s.is_empty())
        || matches!(
            event.as_str(),
            "SubagentStart" | "SubagentStop" | "TeammateIdle"
        );
    if in_member || event == "TaskCreated" {
        ev.subagent = in_member.then(|| member_event(p, &event)).flatten();
        return (ev.subagent.is_some() || ev.task.is_some()).then_some(ev);
    }
    let asks = tool.as_deref() == Some("AskUserQuestion");
    ev.state = match event.as_str() {
        "SessionStart" => State::Ready,
        "UserPromptSubmit" | "PostToolUse" | "PostToolUseFailure" | "ElicitationResult" => {
            State::Working
        }
        "PreToolUse" if asks => State::Waiting,
        "PreToolUse" => State::Working,
        "PermissionRequest" if asks => State::Waiting,
        "PermissionRequest" => State::NeedsApproval,
        "Elicitation" => State::Waiting,
        "Notification" => match notification.as_deref() {
            Some("permission_prompt") => State::NeedsApproval,
            Some("elicitation_dialog") => State::Waiting,
            Some("idle_prompt") => State::Ready,
            _ => return None,
        },
        // with a subagent still running Claude will answer again, and send another Stop when it is done
        "Stop" if background_tasks(p).is_some_and(|all| all.iter().any(runs_a_subagent)) => {
            State::Working
        }
        "Stop" => State::Finished,
        // SessionEnd also comes with /clear and resume: the process end is known from the PTY
        _ => return None,
    };
    let with_tool = event.starts_with("PreToolUse")
        || event.starts_with("PostToolUse")
        || event == "PermissionRequest";
    if let Some(d) = &mut ev.detail {
        d.notification_type = notification;
        d.tool = tool.clone().filter(|_| with_tool);
    }
    if event == "PreToolUse" {
        ev.activity = tool.and_then(|t| activity_of(&t, p.get("tool_input")));
    }
    ev.model = payload_model(p.get("model"));
    ev.transcript_path = text(p, "transcript_path").and_then(clean_transcript_path);
    if event == "Stop" {
        ev.running = background_tasks(p).map(|all| {
            all.iter()
                .filter(|t| runs_a_subagent(t))
                .filter_map(|t| limited(t, "id", 100))
                .collect()
        });
    }
    Some(ev)
}

fn safe_id(id: &str) -> bool {
    (1..=100).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// A name or subject shown as it is reported: one line, no control characters, cut short.
fn plain(s: &str, max: usize) -> String {
    let clean: String = s
        .split(char::is_control)
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    clean.trim().chars().take(max).collect()
}

/// The change a hook payload makes to the task list of a team, if it makes one.
fn task_event(p: &Value, event: &str) -> Option<TaskEvent> {
    let field = |v: &Value, key: &str, max: usize| {
        text(v, key)
            .filter(|s| !s.is_empty())
            .map(|s| plain(s, max))
    };
    if event == "TaskCreated" {
        return Some(TaskEvent {
            created: true,
            id: text(p, "task_id").filter(|i| safe_id(i))?.into(),
            subject: field(p, "task_subject", 120),
            owner: field(p, "teammate_name", 60),
            status: None,
        });
    }
    if event != "PostToolUse" || text(p, "tool_name") != Some("TaskUpdate") {
        return None;
    }
    if p["tool_response"]["success"] == false {
        return None; // refused, by a check for one
    }
    let input = &p["tool_input"];
    let status = text(input, "status").map(String::from);
    let known = ["pending", "in_progress", "completed", "deleted"];
    if status
        .as_ref()
        .is_some_and(|s| !known.contains(&s.as_str()))
    {
        return None;
    }
    Some(TaskEvent {
        created: false,
        id: text(input, "taskId").filter(|i| safe_id(i))?.into(),
        subject: field(input, "subject", 120),
        owner: field(input, "owner", 60),
        status,
    })
}

/// What an event inside a subagent or teammate says about that member.
fn member_event(p: &Value, event: &str) -> Option<SubagentEvent> {
    let id = text(p, "agent_id").filter(|i| safe_id(i))?;
    let kind: String = text(p, "agent_type")
        .unwrap_or("")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || " _:.-".contains(*c))
        .take(60)
        .collect();
    let raw = text(p, "tool_name").filter(|s| !s.is_empty());
    let tool = raw.map(|t| plain(t, 60));
    let question = tool.as_deref() == Some("AskUserQuestion");
    let (phase, tool, activity) = match event {
        "SubagentStart" => (Phase::Start, None, None),
        "SubagentStop" => (Phase::Stop, None, None),
        "TeammateIdle" => (Phase::Idle, None, None),
        "PermissionRequest" if question => (Phase::Waiting, tool, None),
        "PermissionRequest" => (Phase::NeedsApproval, tool, None),
        "Elicitation" => (Phase::Waiting, tool, None),
        "PreToolUse" if question => (Phase::Waiting, tool, None),
        "PreToolUse" => (
            Phase::Tool,
            None,
            raw.and_then(|t| activity_of(t, p.get("tool_input"))),
        ),
        "PostToolUse" | "PostToolUseFailure" | "ElicitationResult" => (Phase::Tool, None, None),
        _ => return None,
    };
    Some(SubagentEvent {
        phase,
        id: id.into(),
        kind,
        activity,
        tool,
    })
}

/// Codex's `notify` program is told about `agent-turn-complete` only.
fn codex(p: &Value, session: &str, now: i64) -> Option<Event> {
    let kind = text(p, "type").filter(|t| *t == "agent-turn-complete")?;
    let mut ev = Event::new(
        session,
        AgentId::Codex,
        State::Finished,
        Source::CodexNotify,
        now,
        kind,
    );
    ev.agent_session_id = limited(p, "thread-id", 200).or_else(|| limited(p, "thread_id", 200));
    Some(ev)
}

fn antigravity(p: &Value, session: &str, now: i64) -> Option<Event> {
    let event = limited(p, "hookEventName", 80)?;
    let call = p.get("toolCall");
    let tool = call.and_then(|c| limited(c, "name", 200));
    let state = match event.as_str() {
        "SessionStart" => State::Ready,
        "PreInvocation" | "PostToolUse" | "PostInvocation" => State::Working,
        "PreToolUse" if tool.as_deref() == Some("ask_question") => State::Waiting,
        "PreToolUse" => State::Working,
        "Stop" if text(p, "terminationReason") == Some("USER_CANCELED") => State::Ready,
        "Stop" => State::Finished,
        _ => return None,
    };
    let mut ev = Event::new(
        session,
        AgentId::Antigravity,
        state,
        Source::AntigravityHook,
        now,
        &event,
    );
    ev.agent_session_id = limited(p, "conversationId", 200);
    if matches!(event.as_str(), "PreToolUse" | "PostToolUse") {
        if let Some(d) = &mut ev.detail {
            d.tool = tool.clone();
        }
    }
    if event == "PreToolUse" {
        ev.activity = tool.and_then(|t| activity_of(&t, call.and_then(|c| c.get("args"))));
    }
    ev.model = text(p, "modelName")
        .filter(|m| *m != "auto")
        .and_then(clean_model);
    ev.transcript_path = text(p, "transcriptPath").and_then(clean_transcript_path);
    Some(ev)
}

/// Antigravity's per-session `title` callback, emitted on every change of `agent_state`.
fn antigravity_title(p: &Value, session: &str, now: i64) -> Option<Event> {
    let raw = limited(p, "agent_state", 80)?;
    let (state, event) = if p.get("tool_confirmation_pending") == Some(&Value::Bool(true)) {
        (State::NeedsApproval, "title:approval".to_string())
    } else {
        let state = match raw.as_str() {
            "initializing" | "authenticating" => State::Starting,
            "idle" => State::Ready,
            "working" | "tool_use" => State::Working,
            "reviewing" => State::Waiting,
            "error" => State::Finished,
            _ => return None,
        };
        (state, format!("title:{raw}"))
    };
    let mut ev = Event::new(
        session,
        AgentId::Antigravity,
        state,
        Source::AntigravityTitle,
        now,
        &event,
    );
    let conversation = limited(p, "conversation_id", 200)
        .filter(|s| !s.is_empty())
        .or_else(|| limited(p, "session_id", 200).filter(|s| !s.is_empty()));
    ev.topic = match text(p, "conversation_title") {
        Some(title) => Some(clean_agent_topic(title)),
        None => conversation.is_none().then_some(None),
    };
    ev.agent_session_id = conversation;
    ev.model = payload_model(p.get("model"));
    ev.transcript_path = text(p, "transcript_path").and_then(clean_transcript_path);
    Some(ev)
}

/// When the hook script wrote the event (nanoseconds, or seconds where `date` has no `%N`).
pub fn sent_at_ms(envelope: &str) -> Option<f64> {
    static TS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""ts":(\d{9,19})"#).unwrap());
    let head: String = envelope.chars().take(200).collect();
    let n: f64 = TS.captures(&head)?[1].parse().ok()?;
    Some(if n > 1e17 {
        n / 1e6
    } else if n > 1e11 {
        n
    } else {
        n * 1000.0
    })
}

/// The event in an envelope from this tab's own hook (right secret, right shape).
pub fn parse_envelope(envelope: &str, nonce: &str, session: &str, now: i64) -> Option<Event> {
    if envelope.len() > 64 * 1024 {
        return None;
    }
    let e: Value = serde_json::from_str(envelope).ok()?;
    if text(&e, "nonce") != Some(nonce) {
        return None;
    }
    let payload = e.get("payload").unwrap_or(&Value::Null);
    let parse = match text(&e, "agent")? {
        "claude" => claude,
        "codex" => codex,
        "antigravity" => antigravity,
        "antigravity-title" => antigravity_title,
        _ => return None,
    };
    let mut ev = parse(payload, session, now)?;
    if ev.subagent.is_none() {
        if let Some(model) = text(&e, "model").and_then(clean_model) {
            ev.model = Some(model);
        }
    }
    Some(ev)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parse(agent: &str, payload: Value) -> Option<Event> {
        let e = json!({ "nonce": "n", "agent": agent, "payload": payload }).to_string();
        parse_envelope(&e, "n", "s", 1)
    }

    #[test]
    fn reads_claude_hooks() {
        let claude = |p| parse("claude", p);
        let ev = claude(json!({ "hook_event_name": "PreToolUse", "tool_name": "Edit", "tool_input": { "file_path": "/a/b.ts" },
            "transcript_path": "/h/x.jsonl" }))
        .unwrap();
        assert_eq!(
            (ev.state, ev.activity.as_deref()),
            (State::Working, Some("Edit b.ts"))
        );
        assert_eq!(ev.transcript_path.as_deref(), Some("/h/x.jsonl"));
        let ev = claude(
            json!({ "hook_event_name": "PermissionRequest", "tool_name": "AskUserQuestion" }),
        )
        .unwrap();
        assert_eq!(ev.state, State::Waiting);
        assert!(claude(json!({ "hook_event_name": "SessionEnd" })).is_none());
        assert!(claude(json!({ "hook_event_name": "Stop", "agent_id": "a1" })).is_none());
        assert!(parse_envelope(
            r#"{"nonce":"other","agent":"claude","payload":{}}"#,
            "n",
            "s",
            1
        )
        .is_none());
    }

    #[test]
    fn reads_what_concerns_the_team_only() {
        let claude = |p| parse("claude", p);
        let start = claude(json!({ "hook_event_name": "SubagentStart", "session_id": "L1", "agent_id": "a768", "agent_type": "Explore" }))
            .unwrap()
            .subagent
            .unwrap();
        assert_eq!(
            (start.phase, start.id.as_str(), start.kind.as_str()),
            (Phase::Start, "a768", "Explore")
        );
        let ask = claude(json!({ "hook_event_name": "PermissionRequest", "agent_id": "agamma-96f9", "agent_type": "gamma", "tool_name": "Bash" }))
            .unwrap()
            .subagent
            .unwrap();
        assert_eq!(
            (ask.phase, ask.tool.as_deref()),
            (Phase::NeedsApproval, Some("Bash"))
        );
        let done = claude(
            json!({ "hook_event_name": "TaskCompleted", "agent_id": "aa-1", "task_id": "1" }),
        );
        assert!(done.is_none_or(|e| e.task.is_none()));
        let created = claude(json!({ "hook_event_name": "TaskCreated", "task_id": "3", "task_subject": "a\nb", "teammate_name": "alpha" }))
            .unwrap()
            .task
            .unwrap();
        assert_eq!(
            (
                created.created,
                created.subject.as_deref(),
                created.owner.as_deref()
            ),
            (true, Some("a b"), Some("alpha"))
        );
        let update = json!({ "hook_event_name": "PostToolUse", "tool_name": "TaskUpdate",
            "tool_input": { "taskId": "3", "status": "completed" } });
        assert_eq!(
            claude(update.clone())
                .unwrap()
                .task
                .unwrap()
                .status
                .as_deref(),
            Some("completed")
        );
        let mut refused = update;
        refused["tool_response"] = json!({ "success": false });
        assert!(claude(refused).unwrap().task.is_none());
        let stop = claude(json!({ "hook_event_name": "Stop", "background_tasks": [
            { "id": "a1", "type": "subagent", "status": "running" }, { "id": "t9", "type": "teammate", "status": "running" }] }))
        .unwrap();
        assert_eq!(stop.running, Some(vec!["a1".to_string()]));
    }

    #[test]
    fn a_stop_is_still_working_while_a_subagent_runs_in_the_background() {
        let stop = |tasks: Value| {
            parse(
                "claude",
                json!({ "hook_event_name": "Stop", "background_tasks": tasks }),
            )
            .unwrap()
            .state
        };
        assert_eq!(
            stop(
                json!([{ "type": "shell", "status": "running" }, { "type": "subagent", "status": "running", "id": "x" }])
            ),
            State::Working
        );
        for quiet in [
            Value::Null,
            json!([]),
            json!([{ "type": "shell", "status": "running" }]),
            json!([{ "type": "subagent", "status": "completed" }]),
            // an unexpected shape keeps the event
            json!("none"),
            json!([null]),
            json!([{ "type": 1 }]),
            json!([{ "type": "subagent", "status": "running" }, null]),
        ] {
            assert_eq!(stop(quiet.clone()), State::Finished, "{quiet}");
        }
    }

    #[test]
    fn reads_codex_and_antigravity() {
        assert_eq!(
            parse(
                "codex",
                json!({ "type": "agent-turn-complete", "thread-id": "t" })
            )
            .unwrap()
            .state,
            State::Finished
        );
        assert!(parse("codex", json!({ "type": "other" })).is_none());
        let ev = parse("antigravity-title", json!({ "agent_state": "idle", "conversation_id": "c", "conversation_title": "Fix it", "model": "Gemini 4" })).unwrap();
        assert_eq!(
            (ev.state, ev.model.as_deref()),
            (State::Ready, Some("Gemini 4"))
        );
        assert_eq!(ev.topic, Some(Some("Fix it".into())));
        let ev = parse(
            "antigravity",
            json!({ "hookEventName": "Stop", "terminationReason": "USER_CANCELED" }),
        )
        .unwrap();
        assert_eq!(ev.state, State::Ready);
        assert_eq!(sent_at_ms(r#"{"ts":1700000000}"#), Some(1.7e12));
    }
}
