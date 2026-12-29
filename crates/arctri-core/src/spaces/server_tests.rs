//! `mcp.test.ts` and `cli.test.ts`: the real server, and the real `resources/bin/arctri` script.

use super::*;
use crate::agents::parse::State as AgentState;
use crate::osc::AgentReport;
use crate::spaces::service::tests::{git, info, setup_with, T};
use crate::spaces::service::SpaceService;
use crate::types::{EnvPath, SessionKind};
use std::path::{Path, PathBuf};
use std::process::Command;

struct Tools {
    t: T,
    seen: Mutex<Vec<String>>,
}

impl ToolDeps for Tools {
    fn service(&self) -> &SpaceService {
        &self.t.svc
    }
    fn cwd_of(&self, _: &str) -> Option<EnvPath> {
        Some(self.t.cwd.clone())
    }
    fn status_of(&self, _: &str) -> Option<AgentState> {
        Some(AgentState::Working)
    }
    fn report(&self, session: &str, r: AgentReport) -> bool {
        let line = format!(
            "report {session} {} {}",
            r.state.as_str(),
            r.message.unwrap_or_default()
        );
        self.seen.lock().unwrap().push(line);
        session == "s1"
    }
    fn notify(&self, session: &str, title: &str, body: &str) -> bool {
        let line = format!("notify {session} {title} {body}");
        self.seen.lock().unwrap().push(line);
        true
    }
    fn task_gate(&self, _: &str, dir: &str) -> String {
        format!("check {dir}")
    }
}

fn tools() -> Arc<Tools> {
    Arc::new(Tools {
        t: setup_with(8, false),
        seen: Mutex::default(),
    })
}

fn call(deps: &Tools, caller: &str, name: &str, args: Value) -> Value {
    let msg = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": name, "arguments": args } });
    handle_rpc(deps, caller, &msg).unwrap()["result"].clone()
}

#[test]
fn answers_initialize_and_lists_the_tools() {
    let d = tools();
    let ask = |method: &str| {
        let msg = json!({ "jsonrpc": "2.0", "id": 1, "method": method });
        handle_rpc(d.as_ref(), "s", &msg).unwrap()
    };
    let init = ask("initialize")["result"].clone();
    assert_eq!(init["serverInfo"]["name"], "arctri");
    let text = init["instructions"].as_str().unwrap();
    assert!(text.starts_with("Arctri can run other agents for you, each in its own pane. "));
    assert!(text.contains("space_create"));
    let tools = ask("tools/list")["result"]["tools"].clone();
    let names: Vec<&str> = tools
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "space_create",
            "space_list",
            "space_status",
            "space_diff",
            "space_send",
            "space_merge",
            "space_delete",
            "agent_spawn",
            "agent_list",
            "agent_read",
            "agent_wait",
            "agent_send",
            "agent_close",
            "agent_report_status",
            "notify"
        ]
    );
    let schema =
        |n: &str| tools[names.iter().position(|x| *x == n).unwrap()]["inputSchema"].clone();
    let spawn = schema("agent_spawn");
    assert_eq!(
        spawn["properties"]["direction"]["enum"],
        json!(["right", "down"])
    );
    assert_eq!(
        spawn["properties"]["agent"]["enum"],
        json!(["claude-code", "codex", "antigravity"])
    );
    let wait = schema("agent_wait");
    assert_eq!(
        wait["properties"]["until"]["enum"],
        json!(["stopped", "blocked", "done"])
    );
    assert_eq!(wait["properties"]["timeoutMs"]["type"], "number");
    assert_eq!(wait["required"], json!(["id"]));
    assert_eq!(
        schema("space_diff")["properties"]["full"],
        json!({ "type": "boolean" })
    );
}

#[test]
fn reports_tool_errors_as_results_and_protocol_errors_as_errors() {
    let d = tools();
    for (name, args) in [
        ("agent_read", json!({ "id": "x", "lines": 0 })),
        ("agent_wait", json!({ "id": "x", "timeoutMs": 5 })),
        ("agent_spawn", json!({ "prompt": "p", "direction": "up" })),
        ("space_send", json!({ "id": "x", "message": "hi" })),
        ("space_merge", json!({})),
        ("agent_report_status", json!({ "state": "thinking" })),
    ] {
        assert_eq!(call(&d, "s1", name, args)["isError"], true, "{name}");
    }
    let note = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    assert!(handle_rpc(d.as_ref(), "s", &note).is_none());
    let nope = json!({ "jsonrpc": "2.0", "id": 3, "method": "nope" });
    assert_eq!(
        handle_rpc(d.as_ref(), "s", &nope).unwrap()["error"]["code"],
        -32601
    );
}

#[test]
fn cleans_the_text_of_a_status_and_a_notification() {
    let d = tools();
    let args = json!({ "state": "blocked", "message": "need\nyour  OK" });
    assert!(call(&d, "s1", "agent_report_status", args)
        .get("isError")
        .is_none());
    call(
        &d,
        "s1",
        "notify",
        json!({ "title": "Build done", "body": "42 tests" }),
    );
    assert_eq!(
        *d.seen.lock().unwrap(),
        [
            "report s1 blocked need your OK",
            "notify s1 Build done 42 tests"
        ]
    );
    let other = call(&d, "x", "agent_report_status", json!({ "state": "done" }));
    assert_eq!(other["isError"], true);
}

fn started(deps: Arc<Tools>) -> McpServer {
    let (server, error) = McpServer::start(deps);
    assert!(error.is_none());
    server
}

fn curl(url: &str, extra: &[&str]) -> (String, String) {
    let out = Command::new("curl")
        .args(["-sS", "--noproxy", "*", "-w", "\n%{http_code}"])
        .args(extra)
        .arg(url)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let (body, code) = text.rsplit_once('\n').unwrap();
    (code.into(), body.into())
}

#[test]
fn serves_only_a_valid_token_over_http() {
    let srv = started(tools());
    let body = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
    let post = |auth: &str| curl(&srv.url(), &["-H", auth, "--data", body]);
    assert_eq!(post("X: y").0, "401");
    let zeros = format!("Authorization: Bearer {}", "0".repeat(48));
    assert_eq!(post(&zeros).0, "401");
    let auth = format!("Authorization: Bearer {}", srv.issue("session-1"));
    let (code, out) = post(&auth);
    assert_eq!(code, "200");
    let out: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(out["result"]["tools"].as_array().unwrap().len(), 15);
    assert_eq!(curl(&srv.url(), &["-H", &auth]).0, "405");
    assert_eq!(curl(&srv.url(), &["-H", &auth, "--data", "{"]).0, "400");
    let note = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
    assert_eq!(curl(&srv.url(), &["-H", &auth, "--data", note]).0, "202");
    let gate = srv.url().replace("/mcp", "/cli/task_gate");
    let asked = curl(&gate, &["-H", &auth, "--data-urlencode", "dir=/a b"]);
    assert_eq!(asked, ("200".into(), "check /a b".into()));
    srv.revoke("session-1");
    assert_eq!(post(&auth).0, "401");
}

fn script() -> PathBuf {
    crate::core::tests::resources().join("bin/arctri")
}

struct Run {
    code: i32,
    out: String,
    err: String,
}

struct Cli {
    srv: McpServer,
    token: String,
    home: tempfile::TempDir,
}

impl Cli {
    /// The script in an environment of its own: nothing of the person running the tests is in it.
    fn run(&self, args: &[&str], over: &[(&str, &str)], cwd: Option<&Path>) -> Run {
        let mut cmd = Command::new("sh");
        cmd.arg(script())
            .args(args)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", self.home.path())
            .env("ARCTRI_MCP_URL", self.srv.url())
            .env("ARCTRI_MCP_TOKEN", &self.token)
            .envs(over.iter().copied())
            .current_dir(cwd.unwrap_or(self.home.path()));
        let o = cmd.output().unwrap();
        Run {
            code: o.status.code().unwrap_or(-1),
            out: String::from_utf8_lossy(&o.stdout).into_owned(),
            err: String::from_utf8_lossy(&o.stderr).into_owned(),
        }
    }
    fn ok(&self, args: &[&str]) -> String {
        let r = self.run(args, &[], None);
        assert_eq!(r.code, 0, "{args:?}: {}", r.err);
        r.out
    }
}

fn cli(deps: Arc<Tools>) -> Cli {
    let srv = started(deps);
    let token = srv.issue("s1");
    Cli {
        srv,
        token,
        home: tempfile::tempdir().unwrap(),
    }
}

/// A project Space with the caller's tab in it.
fn with_caller() -> Arc<Tools> {
    let d = tools();
    let project = d.t.svc.ensure_project(&d.t.cwd).unwrap();
    let me = info("s1", SessionKind::Agent);
    d.t.fake.w().sessions.insert("s1".into(), me);
    d.t.svc.assign_session("s1", &project.id);
    d
}

#[test]
fn the_command_reports_notifies_lists_and_says_who_it_is() {
    let d = with_caller();
    let c = cli(d.clone());
    c.ok(&["status", "blocked", "need", "your \"OK\" now"]);
    c.ok(&["notify", "Build done", "42 tests & 100%"]);
    assert_eq!(
        *d.seen.lock().unwrap(),
        [
            "report s1 blocked need your \"OK\" now",
            "notify s1 Build done 42 tests & 100%"
        ]
    );
    let agents: Value = serde_json::from_str(&c.ok(&["agents"])).unwrap();
    assert_eq!(
        (agents[0]["id"].clone(), agents[0]["you"].clone()),
        (json!("s1"), json!(true))
    );
    let me: Value = serde_json::from_str(&c.ok(&["whoami"])).unwrap();
    assert_eq!(
        me,
        json!({ "session": "s1", "workspace": "proj", "branch": "main",
            "cwd": { "env": "local", "path": d.t.dir }, "state": "working" })
    );
}

#[test]
fn the_command_says_why_it_failed() {
    let d = with_caller();
    let c = cli(d);
    let run = |args: &[&str]| c.run(args, &[], None);
    let missing = run(&["spawn", "do it", "--agent"]);
    assert_eq!(missing.code, 1);
    assert!(missing.err.contains("--agent needs a value"));
    assert!(run(&["spawn", "--bogus"]).err.contains("unknown option"));
    assert!(run(&["spawn", "x", "--name", "n"])
        .err
        .contains("for --worktree"));
    assert!(run(&["discard"]).err.contains("usage"));
    let bad = run(&["status", "thinking"]);
    assert_eq!(bad.code, 1);
    assert!(bad.err.contains("Invalid arguments"), "{}", bad.err);
    assert_eq!(run(&["status"]).code, 1);
    assert_eq!(run(&["nope"]).code, 2);
    // what the plugin's task hook asks
    assert_eq!(c.ok(&["__internal", "task-gate", "/p/app"]), "check /p/app");
    let outside = c.run(&["whoami"], &[("ARCTRI_MCP_URL", "")], None);
    assert!(outside.err.contains("not an Arctri tab"));
    let token = "a".repeat(48);
    assert_eq!(
        c.run(&["whoami"], &[("ARCTRI_MCP_TOKEN", &token)], None)
            .code,
        1
    );
}

#[test]
fn the_command_prints_the_guides_and_only_removes_its_own_old_stubs() {
    let c = cli(tools());
    assert!(c.ok(&["__internal", "skill"]).contains("arctri status"));
    for n in ["spawn", "worktree", "merge", "help"] {
        assert!(c
            .ok(&["__internal", "skill", n])
            .contains(&format!("/arctri:{n}")));
    }
    let proj = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| c.run(args, &[], Some(proj.path()));
    assert!(run(&["skill", "setup"]).out.contains("Nothing to install"));
    assert!(!c.home.path().join(".claude/skills").exists());
    let stub =
        "<!-- Installed by \"arctri skill setup\". Remove it with \"arctri skill remove\". -->";
    let dirs = [
        c.home.path().join(".claude/skills/arctri-spawn"),
        proj.path().join(".claude/skills/arctri"),
    ];
    for d in &dirs {
        std::fs::create_dir_all(d).unwrap();
        std::fs::write(d.join("SKILL.md"), stub).unwrap();
    }
    let status = run(&["skill", "status"]).out;
    assert_eq!(
        status
            .lines()
            .filter(|l| l.starts_with("older copy"))
            .count(),
        2
    );
    let own = proj.path().join(".claude/skills/arctri-merge");
    std::fs::create_dir_all(&own).unwrap();
    std::fs::write(own.join("SKILL.md"), "my own skill").unwrap();
    assert_eq!(run(&["skill", "remove"]).code, 0);
    assert!(dirs.iter().all(|d| !d.exists()));
    assert_eq!(
        std::fs::read_to_string(own.join("SKILL.md")).unwrap(),
        "my own skill"
    );
}

#[test]
fn the_command_hands_work_to_a_worktree_and_brings_it_back() {
    let d = with_caller();
    let c = cli(d.clone());
    let made: Value = serde_json::from_str(&c.ok(&[
        "spawn",
        "fix the tab title",
        "--worktree",
        "--name",
        "fix",
        "--base",
        "main",
        "--agent",
        "codex",
    ]))
    .unwrap();
    let id = made["id"].as_str().unwrap().to_string();
    assert_eq!(made["branch"], "arctri/fix");
    let space = d.t.svc.get(&id).unwrap();
    assert!(c.ok(&["worktrees"]).contains("arctri/fix"));
    let folder = PathBuf::from(space.path.path());
    std::fs::write(folder.join("a.ts"), "x\n").unwrap();
    git(&folder, &["add", "-A"]);
    git(&folder, &["commit", "-qm", "work"]);
    assert!(c.ok(&["worktree", &id]).contains("a.ts"));
    assert!(c.ok(&["diff", &id, "--full"]).contains("diff --git"));
    assert!(c.ok(&["diff", &id]).contains("\"files\""));
    assert!(c.ok(&["merge", &id]).contains("arctri/fix"));
    assert!(d.t.dir.join("a.ts").exists());
    assert!(d.t.svc.get(&id).is_none());
    let again: Value =
        serde_json::from_str(&c.ok(&["spawn", "more", "--worktree", "--name", "two"])).unwrap();
    let id = again["id"].as_str().unwrap();
    c.ok(&["discard", id, "--force"]);
    assert!(d.t.svc.get(id).is_none());
}
