//! The cases of `src/main/pty/session-manager.test.ts`, with a fake terminal.

use super::*;
use crate::util::b64_encode;

#[derive(Default)]
struct FakeState {
    events: Option<PtyEvents>,
    written: Vec<String>,
    acked: Vec<usize>,
    spawned: Option<SpawnOptions>,
    killed: bool,
}

#[derive(Default, Clone)]
struct Fake {
    state: Arc<Mutex<FakeState>>,
    fail: bool,
    stubborn: bool,
}

impl Fake {
    fn emit(&self, data: &str) {
        let mut on_data = {
            let mut s = self.state.lock().unwrap();
            let events = s.events.as_mut().unwrap();
            std::mem::replace(&mut events.on_data, Box::new(|_| {}))
        };
        on_data(data.to_string());
        self.state.lock().unwrap().events.as_mut().unwrap().on_data = on_data;
    }
    fn exit(&self, code: i64) {
        let events = self.state.lock().unwrap().events.take();
        if let Some(e) = events {
            (e.on_exit)(code);
        }
    }
}

struct FakeProcess(Fake);
impl PtyProcess for FakeProcess {
    fn pid(&self) -> u32 {
        4242
    }
    fn write(&self, data: &str) {
        self.0.state.lock().unwrap().written.push(data.into());
    }
    fn resize(&self, _: u16, _: u16) {}
    fn ack(&self, length: usize) {
        self.0.state.lock().unwrap().acked.push(length);
    }
    fn kill(&self) {
        self.0.state.lock().unwrap().killed = true;
        if !self.0.stubborn {
            self.0.exit(0);
        }
    }
}

impl PtyBackend for Fake {
    fn spawn(&self, o: SpawnOptions, events: PtyEvents) -> Result<Box<dyn PtyProcess>, String> {
        if self.fail {
            return Err("no pty".into());
        }
        let mut s = self.state.lock().unwrap();
        s.events = Some(events);
        s.spawned = Some(o);
        drop(s);
        Ok(Box::new(FakeProcess(self.clone())))
    }
}

#[derive(Default)]
struct Seen {
    data: Mutex<String>,
    infos: Mutex<Vec<SessionInfo>>,
    commands: Mutex<Vec<FinishedCommand>>,
    closed: Mutex<Vec<String>>,
    reports: Mutex<Vec<(AgentId, AgentReport)>>,
    logs: Mutex<Vec<(String, Value)>>,
}

impl SessionHooks for Seen {
    fn profile(&self, id: &str) -> Option<ShellProfile> {
        let (shell, env, integration) = match id {
            "bash" => (ShellKind::Bash, EnvRef::Local, Integration::Blocks),
            "cmd" => (ShellKind::Cmd, EnvRef::Windows, Integration::CwdOnly),
            _ => return None,
        };
        Some(ShellProfile {
            id: id.into(),
            label: "Bash".into(),
            env,
            shell,
            executable: "/bin/bash".into(),
            args: None,
            auto_shell: false,
            integration,
        })
    }
    fn agent_launch(&self, spec: &SessionSpec, _: &str, _: &str) -> Result<AgentLaunch, String> {
        let wsl = spec.profile_id == "wsl";
        Ok(AgentLaunch {
            plan: LaunchPlan {
                file: "claude".into(),
                args: vec![],
                cwd: "/home/x".into(),
                env: Env::new(),
                note: None,
            },
            agent_id: AgentId::ClaudeCode,
            title: "Claude Code".into(),
            env: if wsl {
                EnvRef::Wsl { distro: "U".into() }
            } else {
                EnvRef::Local
            },
            summary: None,
            unsafe_launch: false,
            capabilities: None,
        })
    }
    fn on_data(&self, _: &str, chunk: &str) {
        self.data.lock().unwrap().push_str(chunk);
    }
    fn on_info(&self, info: &SessionInfo) {
        self.infos.lock().unwrap().push(info.clone());
    }
    fn on_closed(&self, id: &str) {
        self.closed.lock().unwrap().push(id.into());
    }
    fn on_command(&self, c: &FinishedCommand) {
        self.commands.lock().unwrap().push(c.clone());
    }
    fn on_agent_report(&self, _: &str, a: AgentId, r: &AgentReport) {
        self.reports.lock().unwrap().push((a, r.clone()));
    }
    fn log(&self, _: &str, msg: &str, detail: Value) {
        self.logs.lock().unwrap().push((msg.into(), detail));
    }
}

#[derive(Default)]
struct FakeProcesses {
    children: Mutex<usize>,
    killed: Mutex<Vec<u32>>,
}
impl Processes for FakeProcesses {
    fn snapshot_trees(&self, roots: &[u32]) -> HashMap<u32, Vec<cleanup::ProcRef>> {
        let n = *self.children.lock().unwrap();
        let tree = |r: u32| {
            (0..n)
                .map(|i| cleanup::ProcRef {
                    pid: r + i as u32,
                    started_at: "x".into(),
                })
                .collect()
        };
        roots.iter().map(|&r| (r, tree(r))).collect()
    }
    fn kill_recorded(&self, _: &[cleanup::ProcRef]) {}
    fn kill_tree(&self, pid: u32) {
        self.killed.lock().unwrap().push(pid);
    }
}

struct Rig {
    m: Arc<SessionManager>,
    pty: Fake,
    seen: Arc<Seen>,
    procs: Arc<FakeProcesses>,
}

fn rig_with(pty: Fake, tune: impl FnOnce(&mut Options)) -> Rig {
    let seen = Arc::new(Seen::default());
    let procs = Arc::new(FakeProcesses::default());
    let mut options = Options::new("/res".into());
    options.inherited = Env::new();
    options.busy_poll = Duration::ZERO;
    options.kill_wait = Duration::from_millis(50);
    options.processes = procs.clone();
    tune(&mut options);
    let m = SessionManager::new(seen.clone(), Arc::new(pty.clone()), options);
    Rig {
        m,
        pty,
        seen,
        procs,
    }
}

fn rig() -> Rig {
    rig_with(Fake::default(), |_| {})
}

fn spec(profile: &str, kind: SessionKind, cwd: Option<EnvPath>) -> SessionSpec {
    SessionSpec {
        profile_id: profile.into(),
        kind,
        cwd,
        agent: None,
        presentation: None,
        title: None,
        space_id: None,
        placement: None,
        cols: 80,
        rows: 24,
    }
}

fn osc(body: String) -> String {
    format!("\x1b]{body}\x07")
}
fn hello(n: &str) -> String {
    osc(format!("6973;{n};hello;bash;5;1"))
}
fn mark(n: &str, m: &str) -> String {
    osc(format!("133;{m};aid={n}"))
}
fn cmd(n: &str, id: u32, text: &str) -> String {
    osc(format!("6973;{n};cmd;{id};{}", b64_encode(text.as_bytes())))
}
fn cwd(n: &str, path: &str) -> String {
    osc(format!("6973;{n};cwd;{}", b64_encode(path.as_bytes())))
}
fn done(n: &str, code: i32) -> String {
    mark(n, &format!("D;{code}"))
}

impl Rig {
    fn shell(&self) -> (String, String) {
        let i = self
            .m
            .create(spec("bash", SessionKind::Shell, None))
            .unwrap();
        (i.id, i.nonce)
    }
    fn at_prompt(&self) -> (String, String) {
        let (id, n) = self.shell();
        self.pty
            .emit(&(hello(&n) + &mark(&n, "A") + &mark(&n, "B")));
        (id, n)
    }
    fn info(&self, id: &str) -> SessionInfo {
        self.m.get(id).unwrap()
    }
}

#[test]
fn spawns_with_the_launch_plan_and_a_nonce() {
    let r = rig();
    let (id, n) = r.shell();
    let o = r.pty.state.lock().unwrap().spawned.clone().unwrap();
    assert_eq!(o.env["ARCTRI_NONCE"], n);
    assert_eq!(o.env["ARCTRI_SESSION"], id);
    assert_eq!((o.cols, o.rows, n.len()), (80, 24, 24));
    let i = r.info(&id);
    assert_eq!((i.state, i.pid), (SessionState::Running, 4242));
    assert_eq!(i.integration, IntegrationStatus::Pending);
}

#[test]
fn follows_the_shell_through_a_command_and_reports_it() {
    let r = rig();
    let (id, n) = r.shell();
    r.pty
        .emit(&(hello(&n) + &cwd(&n, "/home/me/proj") + &mark(&n, "A") + &mark(&n, "B")));
    let i = r.info(&id);
    assert_eq!(i.integration, IntegrationStatus::Active);
    assert_eq!(i.phase, ShellPhase::Editing);
    assert_eq!(i.title, "Bash · proj");
    r.pty.emit(&(cmd(&n, 1, "ls ผู้ใช้") + &mark(&n, "C")));
    assert!(r.m.is_busy(&id));
    r.pty
        .emit(&("out\r\n".to_string() + &done(&n, 2) + &mark(&n, "A")));
    r.m.flush();
    let c = r.seen.commands.lock().unwrap()[0].clone();
    assert_eq!((c.command.as_str(), c.exit_code), ("ls ผู้ใช้", Some(2)));
    assert_eq!(c.cwd.unwrap().path(), "/home/me/proj");
    assert!(!r.m.is_busy(&id));
}

#[test]
fn forwards_bytes_unchanged_and_reads_sequences_split_across_chunks() {
    let r = rig();
    let (id, n) = r.shell();
    let stream = hello(&n) + "สวัสดี" + &mark(&n, "A") + &mark(&n, "B");
    let chars: Vec<char> = stream.chars().collect();
    for chunk in chars.chunks(5) {
        r.pty.emit(&chunk.iter().collect::<String>());
    }
    assert_eq!(*r.seen.data.lock().unwrap(), stream);
    assert_eq!(r.info(&id).phase, ShellPhase::Editing);
}

#[test]
fn a_reloaded_page_acknowledges_everything_at_once() {
    let r = rig();
    let (id, _) = r.shell();
    r.m.reset_flow(&id);
    r.m.reset_flow("nope");
    assert_eq!(r.pty.state.lock().unwrap().acked, [usize::MAX]);
}

#[test]
fn ignores_forged_sequences() {
    let r = rig();
    let (id, _) = r.shell();
    r.pty.emit(
        &(hello("evil") + &cmd("evil", 1, "rm -rf /") + &mark("evil", "C") + &done("evil", 0)),
    );
    r.m.flush();
    assert_eq!(r.info(&id).integration, IntegrationStatus::Pending);
    assert!(r.seen.commands.lock().unwrap().is_empty());
}

#[test]
fn submits_only_at_a_prompt_with_active_integration() {
    let r = rig();
    let (id, n) = r.shell();
    assert_eq!(
        r.m.submit_command(&id, "ls"),
        Err(SubmitError::NoIntegration)
    );
    r.pty.emit(&(hello(&n) + &mark(&n, "A") + &mark(&n, "B")));
    assert_eq!(r.m.submit_command(&id, "ls"), Ok(()));
    assert_eq!(r.pty.state.lock().unwrap().written, ["\x15ls\r"]);
    r.pty.emit(&(cmd(&n, 1, "ls") + &mark(&n, "C")));
    assert_eq!(r.m.submit_command(&id, "ls"), Err(SubmitError::NotAtPrompt));
}

#[test]
fn integration_times_out_recovers_and_degrades() {
    let r = rig_with(Fake::default(), |o| {
        o.hello_timeout = Duration::from_millis(20)
    });
    let (id, n) = r.shell();
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(r.info(&id).integration, IntegrationStatus::Unavailable);
    r.pty.emit(&(hello(&n) + &mark(&n, "A")));
    assert_eq!(r.info(&id).integration, IntegrationStatus::Active);
    r.pty.emit(&(done(&n, 0) + &done(&n, 0) + &done(&n, 0)));
    assert_eq!(r.info(&id).integration, IntegrationStatus::Degraded);
}

#[test]
fn cmd_keeps_the_folder_and_never_claims_blocks() {
    let r = rig();
    let i = r.m.create(spec("cmd", SessionKind::Shell, None)).unwrap();
    r.pty
        .emit(&osc(format!("6973;{};cwdp;C:\\Users\\ผู้ใช้\\proj", i.nonce)));
    let i = r.info(&i.id);
    assert_eq!(i.integration, IntegrationStatus::Unavailable);
    assert_eq!(i.presentation, Presentation::Classic);
    assert_eq!(i.cwd.unwrap().path(), "C:\\Users\\ผู้ใช้\\proj");
}

#[test]
fn finishes_a_running_command_on_exit_and_removes_on_close() {
    let r = rig();
    let (id, n) = r.at_prompt();
    r.pty.emit(&(cmd(&n, 1, "sleep 100") + &mark(&n, "C")));
    r.pty.exit(137);
    r.m.flush();
    let i = r.info(&id);
    assert_eq!(i.state, SessionState::Exited);
    assert_eq!(i.exit.unwrap().code, Some(137));
    assert_eq!(r.seen.commands.lock().unwrap()[0].exit_code, None);
    let logs = r.seen.logs.lock().unwrap().clone();
    assert!(logs
        .iter()
        .any(|(m, d)| m == "pty exited" && d["code"] == 137));
    r.m.close(&id);
    r.m.flush();
    assert!(r.m.get(&id).is_none());
    assert_eq!(*r.seen.closed.lock().unwrap(), [id]);
}

#[test]
fn closing_a_live_tab_does_not_report_its_exit() {
    let r = rig();
    let (id, _) = r.shell();
    r.m.close(&id);
    r.m.flush();
    assert!(r.pty.state.lock().unwrap().killed);
    let infos = r.seen.infos.lock().unwrap();
    assert!(infos.iter().all(|i| i.state != SessionState::Exited));
}

#[test]
fn a_terminal_that_will_not_end_has_its_tree_ended() {
    let r = rig_with(
        Fake {
            stubborn: true,
            ..Fake::default()
        },
        |_| {},
    );
    let (id, _) = r.shell();
    r.m.close(&id);
    assert_eq!(*r.procs.killed.lock().unwrap(), [4242]);
    assert!(r.m.get(&id).is_none());
}

#[test]
fn close_all_ends_every_session() {
    let r = rig();
    r.shell();
    r.m.close_all(Duration::from_secs(5));
    assert!(r.m.list().is_empty());
    assert_eq!(r.seen.closed.lock().unwrap().len(), 1);
}

#[test]
fn activity_names_the_tab_and_is_held_between_tool_calls() {
    let r = rig_with(Fake::default(), |o| {
        o.activity_hold = Duration::from_millis(150)
    });
    let (id, n) = r.at_prompt();
    r.m.set_activity(&id, Some("Reading"));
    assert_eq!(r.info(&id).agent_activity, None); // a plain shell
    r.pty.emit(&(cmd(&n, 1, "claude") + &mark(&n, "C")));
    r.m.set_activity(&id, Some("Reading"));
    r.m.set_activity(&id, None);
    r.m.set_activity(&id, Some("Writing"));
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(r.info(&id).agent_activity.as_deref(), Some("Writing"));
    r.m.set_activity(&id, None);
    assert!(r.info(&id).agent_activity.is_some());
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(r.info(&id).agent_activity, None);
}

#[test]
fn reports_and_titles_count_only_from_a_tab_running_an_agent() {
    let r = rig();
    let (id, n) = r.at_prompt();
    let report = |nonce: &str, state: &str| osc(format!("7501;nonce={nonce};state={state}"));
    let title = |t: &str| osc(format!("0;{t}"));
    r.pty.emit(&(report(&n, "working") + &title("shell title")));
    assert_eq!(r.info(&id).agent_topic, None);
    r.pty.emit(&(cmd(&n, 1, "claude") + &mark(&n, "C")));
    r.pty
        .emit(&(report("forged", "blocked") + &report(&n, "blocked")));
    r.pty.emit(&title("✳ Fix tab status"));
    assert_eq!(r.info(&id).agent_topic.as_deref(), Some("Fix tab status"));
    r.pty.emit(&title("✳ Claude Code"));
    assert_eq!(r.info(&id).agent_topic, None);
    r.m.flush();
    let reports = r.seen.reports.lock().unwrap();
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].0, AgentId::ClaudeCode);
    assert_eq!(r.m.recent_text(&id, 5).as_deref(), Some(""));
}

#[test]
fn marks_the_tab_while_an_agent_runs_and_through_an_alias() {
    let r = rig();
    let (id, n) = r.at_prompt();
    r.pty
        .emit(&(cmd(&n, 1, "cd proj && claude --resume") + &mark(&n, "C")));
    let run = r.info(&id).running_agent.unwrap();
    assert_eq!(run.agent_id, AgentId::ClaudeCode);
    r.pty.emit(&(done(&n, 0) + &mark(&n, "A") + &mark(&n, "B")));
    assert_eq!(r.info(&id).running_agent, None);
    let aliased = osc(format!(
        "6973;{n};cmd;2;{};{}",
        b64_encode(b"cw"),
        b64_encode(b"KEY=secret claude")
    ));
    r.pty.emit(&(aliased + &mark(&n, "C")));
    let run = r.info(&id).running_agent.unwrap();
    assert_eq!(run.via_alias.unwrap().name.as_deref(), Some("cw"));
    assert!(!serde_json::to_string(&r.info(&id))
        .unwrap()
        .contains("secret"));
}

#[test]
fn a_tab_without_integration_is_busy_while_a_program_runs_below_it() {
    let r = rig_with(Fake::default(), |o| o.busy_poll = Duration::from_millis(20));
    let i = r.m.create(spec("cmd", SessionKind::Shell, None)).unwrap();
    assert!(!r.m.is_busy(&i.id));
    *r.procs.children.lock().unwrap() = 2;
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(r.m.busy_ids(), [i.id]);
}

#[test]
fn spawn_failures_unknown_profiles_and_missing_folders() {
    let r = rig_with(
        Fake {
            fail: true,
            ..Fake::default()
        },
        |_| {},
    );
    let i = r.m.create(spec("bash", SessionKind::Shell, None)).unwrap();
    assert_eq!(i.state, SessionState::Failed);
    assert_eq!(i.exit.unwrap().reason.as_deref(), Some("no pty"));
    assert!(r
        .m
        .create(spec("nope", SessionKind::Shell, None))
        .unwrap_err()
        .contains("Unknown profile"));
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("f");
    std::fs::write(&file, "").unwrap();
    for path in [dir.path().join("gone"), file] {
        let at = EnvPath::Local {
            path: path.to_string_lossy().into_owned(),
        };
        let err =
            r.m.create(spec("bash", SessionKind::Shell, Some(at)))
                .unwrap_err();
        assert!(err.starts_with(FOLDER_MISSING), "{err}");
    }
}

#[test]
fn renames_stick_until_emptied() {
    let r = rig();
    let (id, n) = r.shell();
    r.m.rename(&id, "  mine  ");
    r.pty.emit(&(hello(&n) + &cwd(&n, "/a/b")));
    assert_eq!(r.info(&id).title, "mine");
    r.m.rename(&id, "");
    r.pty.emit(&cwd(&n, "/a/c"));
    assert_eq!(r.info(&id).title, "Bash · c");
}

#[test]
fn an_agent_tab_has_the_folder_it_was_started_in() {
    let r = rig();
    let local = r.m.create(spec("x", SessionKind::Agent, None)).unwrap();
    assert_eq!(local.cwd.unwrap().path(), "/home/x");
    let asked = EnvPath::Wsl {
        distro: "U".into(),
        path: "/srv".into(),
    };
    let wsl =
        r.m.create(spec("wsl", SessionKind::Agent, Some(asked.clone())))
            .unwrap();
    assert_eq!(wsl.cwd, Some(asked));
    let none = r.m.create(spec("wsl", SessionKind::Agent, None)).unwrap();
    assert_eq!(none.cwd, None);
}
