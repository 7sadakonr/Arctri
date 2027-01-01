//! The cases of `daemon.test.ts` that hold for this daemon, against a real background process: the test binary
//! started again.

use super::*;
use crate::pty::{PtyBackend, PtyEvents, SpawnOptions};
use std::sync::mpsc::{channel, Receiver};

/// Not a test: this is what runs inside the background process.
#[test]
fn daemon_process() {
    if std::env::var_os("ARCTRI_DAEMON_TOKEN").is_some() {
        std::process::exit(run());
    }
}

pub(crate) fn daemon_command() -> Vec<String> {
    let exe = std::env::current_exe().unwrap();
    [
        exe.to_string_lossy().as_ref(),
        "daemon::tests::daemon_process",
        "--exact",
    ]
    .map(String::from)
    .into()
}

fn start(user_data: &Path, idle_ms: u64) -> Client {
    connect(&Connect {
        user_data,
        command: &daemon_command(),
        idle_ms: Some(idle_ms.to_string()),
    })
    .unwrap()
}

struct Seen {
    data: Receiver<String>,
    exit: Receiver<i64>,
    text: String,
}

impl Seen {
    fn until(&mut self, wanted: &str) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !self.text.contains(wanted) {
            let left = deadline.saturating_duration_since(Instant::now());
            let more = self.data.recv_timeout(left);
            self.text
                .push_str(&more.unwrap_or_else(|_| panic!("no {wanted:?} in {:?}", self.text)));
        }
    }
}

fn events() -> (PtyEvents, Seen) {
    let (data, seen_data) = channel();
    let (exit, seen_exit) = channel();
    let events = PtyEvents {
        on_data: Box::new(move |chunk| drop(data.send(chunk))),
        on_exit: Box::new(move |code| {
            let _ = exit.send(code);
        }),
    };
    let seen = Seen {
        data: seen_data,
        exit: seen_exit,
        text: String::new(),
    };
    (events, seen)
}

fn shell(tag: &str, home: &Path, script: &str) -> SpawnOptions {
    let home = home.to_string_lossy().into_owned();
    SpawnOptions {
        file: "/bin/sh".into(),
        args: vec!["-c".into(), script.into()],
        cwd: home.clone(),
        env: [
            ("HOME".to_string(), home),
            ("PATH".into(), "/usr/bin:/bin".into()),
        ]
        .into(),
        cols: 80,
        rows: 24,
        tag: tag.into(),
    }
}

fn gone(user_data: &Path) -> bool {
    let endpoint = protocol::endpoint(user_data).unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while endpoint.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    !endpoint.exists()
}

#[test]
fn keeps_a_terminal_running_while_the_app_is_away() {
    let dir = tempfile::tempdir().unwrap();
    let app = start(dir.path(), 60_000);
    let (ev, mut first) = events();
    let script = "echo ready; read a; echo got $a; read b; echo then $b; exit 3";
    let pty = app.spawn(shell("t1", dir.path(), script), ev).unwrap();
    assert_ne!(pty.pid(), 0);
    first.until("ready");
    app.set_meta("t1", serde_json::json!({ "id": "t1" }));
    let daemon = app.daemon_pid;
    app.detach();
    // letting go is not an exit
    assert!(first.exit.recv_timeout(Duration::from_millis(300)).is_err());

    let back = start(dir.path(), 60_000);
    assert_eq!(back.daemon_pid, daemon);
    let rows = back.list();
    assert_eq!((rows.len(), rows[0].sid.as_str()), (1, "t1"));
    assert_eq!(rows[0].meta["id"], "t1");
    let (ev, mut again) = events();
    let pty = back.adopt("t1", ev).unwrap();
    again.until("ready");
    pty.write("one\n");
    again.until("got one");
    pty.write("two\n");
    again.until("then two");
    assert_eq!(again.exit.recv_timeout(Duration::from_secs(20)).unwrap(), 3);
    let (ev, _) = events();
    assert!(back.adopt("nothing", ev).is_none());
    back.forget("t1");
    assert!(back.list().is_empty());
    back.shutdown();
    assert!(gone(dir.path()));
}

#[test]
fn refuses_a_wrong_token_and_reports_a_program_that_cannot_start() {
    let dir = tempfile::tempdir().unwrap();
    let app = start(dir.path(), 60_000);
    let endpoint = protocol::endpoint(dir.path()).unwrap();
    assert!(matches!(
        Client::connect(&endpoint, "wrong"),
        Err(Refusal::Refused(why)) if why == "token"
    ));
    let mut options = shell("t2", dir.path(), "true");
    options.file = "/no/such/program".into();
    let (ev, _) = events();
    assert!(app.spawn(options, ev).is_err());
    app.shutdown();
    assert!(gone(dir.path()));
}

#[test]
fn ends_by_itself_with_nothing_to_hold() {
    let dir = tempfile::tempdir().unwrap();
    let app = start(dir.path(), 400);
    app.detach();
    assert!(gone(dir.path()));
    let written = std::fs::read_to_string(dir.path().join("daemon.log")).unwrap();
    assert!(written.contains("nothing left to hold"));
}
