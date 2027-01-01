use super::*;
use std::path::Path;

#[derive(Clone, Default)]
struct Fake {
    cwd: Arc<Mutex<HashMap<String, String>>>,
    events: Arc<Mutex<Vec<(String, Value)>>>,
    active: Arc<AtomicBool>,
}

impl SyncDeps for Fake {
    fn session(&self, id: &str) -> Option<(EnvRef, String)> {
        Some((EnvRef::Local, self.cwd.lock().unwrap().get(id)?.clone()))
    }
    fn agent_activity(&self, _: &str) -> Activity {
        if self.active.load(Ordering::SeqCst) {
            Activity::Active
        } else {
            Activity::Idle
        }
    }
    fn emit(&self, channel: &str, payload: Value) {
        self.events.lock().unwrap().push((channel.into(), payload));
    }
    fn refresh_branch(&self, _: &str) {}
    fn auto_fetch(&self) -> bool {
        false
    }
}

fn sh(dir: &Path, args: &[&str]) {
    let r = super::super::run(
        &EnvRef::Local,
        dir.to_str().unwrap(),
        args,
        Options::default(),
    );
    assert_eq!(r.code, 0, "{args:?}: {}", r.stderr);
}

fn commit(dir: &Path, name: &str) {
    std::fs::write(dir.join(name), name).unwrap();
    sh(dir, &["add", "-A"]);
    sh(dir, &["commit", "-qm", name]);
}

fn repo(dir: &Path) {
    for args in [
        &["config", "user.email", "t@example.invalid"][..],
        &["config", "user.name", "t"],
        &["config", "commit.gpgsign", "false"],
    ] {
        sh(dir, args);
    }
}

#[test]
fn follows_a_branch_and_updates_it_only_when_nothing_is_in_the_way() {
    let dir = tempfile::tempdir().unwrap();
    let path = |n: &str| dir.path().join(n);
    sh(
        dir.path(),
        &["init", "-q", "--bare", "-b", "main", "server.git"],
    );
    sh(dir.path(), &["clone", "-q", "server.git", "other"]);
    repo(&path("other"));
    commit(&path("other"), "one");
    sh(&path("other"), &["push", "-q", "-u", "origin", "main"]);
    sh(dir.path(), &["clone", "-q", "server.git", "mine"]);
    repo(&path("mine"));
    commit(&path("other"), "two");
    sh(&path("other"), &["push", "-q"]);

    let fake = Fake::default();
    for id in ["a", "b"] {
        let cwd = path("mine").to_str().unwrap().to_string();
        fake.cwd.lock().unwrap().insert(id.into(), cwd);
    }
    let service = GitSyncService::new(Box::new(fake.clone()), false);
    let id = service.attach("a").unwrap();
    assert_eq!(service.attach("b"), Some(id.clone()));
    assert_eq!(service.sessions_of("a"), ["a", "b"]);
    assert_eq!(service.status("a").unwrap().status, "up-to-date");
    assert_eq!(service.fetch(&id), Ok(None));
    let s = service.status("a").unwrap();
    assert_eq!((s.status, s.behind), ("behind", Some(1)));

    fake.active.store(true, Ordering::SeqCst);
    assert_eq!(
        service.update_safe("a", None, None).unwrap_err().0,
        "AGENT_ACTIVE"
    );
    fake.active.store(false, Ordering::SeqCst);
    service.report_unsaved("b", vec!["x".into()]);
    assert_eq!(
        service.update_safe("a", None, None).unwrap_err().0,
        "UNSAVED_EDITOR"
    );
    service.report_unsaved("b", vec![]);
    let stale = service.update_safe("a", Some("0000"), None).unwrap_err().0;
    assert_eq!(stale, "BRANCH_CHANGED");
    assert_eq!(
        service.update_safe("a", None, None),
        Ok(Some("updated".into()))
    );
    assert!(path("mine").join("two").exists());
    let events = fake.events.lock().unwrap();
    assert!(events
        .iter()
        .any(|(c, p)| c == "git:repoChanged" && p["reason"] == "update"));
    drop(events);
    service.detach("a");
    service.detach("b");
    assert_eq!(service.repo_of("a"), None);
}

#[test]
fn notices_a_commit_made_outside() {
    let dir = tempfile::tempdir().unwrap();
    sh(dir.path(), &["init", "-q", "-b", "main"]);
    repo(dir.path());
    commit(dir.path(), "one");
    let fake = Fake::default();
    let cwd = dir.path().to_str().unwrap().to_string();
    fake.cwd.lock().unwrap().insert("a".into(), cwd);
    let service = GitSyncService::new(Box::new(fake.clone()), true);
    service.attach("a").unwrap();
    commit(dir.path(), "two");
    let seen = || {
        let events = fake.events.lock().unwrap();
        events
            .iter()
            .any(|(c, p)| c == "git:repoChanged" && p["reason"] == "head")
    };
    let start = std::time::Instant::now();
    while !seen() {
        assert!(start.elapsed() < Duration::from_secs(10), "no change seen");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn reads_standing_and_remote_errors() {
    assert_eq!(
        classify(false, false, false, true, false, Some(1), Some(1)),
        "diverged"
    );
    assert_eq!(
        classify(false, false, false, true, true, Some(0), Some(0)),
        "offline"
    );
    assert_eq!(
        classify_remote_error("fatal: Authentication failed for x"),
        "AUTH_REQUIRED"
    );
    assert_eq!(classify_remote_error("could not resolve host"), "OFFLINE");
    assert!(has_conflict("UU a.ts\n") && !has_conflict(" M a.ts\n"));
}
