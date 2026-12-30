//! The cases of `space-service.test.ts`, on real git repositories with stand-in sessions.

use super::*;
use crate::agents::parse::State as S;
use std::process::Command;
use std::time::Instant;

pub fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

pub fn commit_file(dir: &Path, name: &str, text: &str) {
    std::fs::write(dir.join(name), text).unwrap();
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-qm", name]);
}

#[derive(Default)]
pub struct World {
    pub saved: Vec<Space>,
    pub sessions: IndexMap<String, SessionInfo>,
    pub created: Vec<SessionSpec>,
    pub written: Vec<(String, String)>,
    pub status: HashMap<String, S>,
    pub alerts: Vec<String>,
    pub max: u32,
    pub auto: bool,
    next: u32,
}

pub fn info(id: &str, kind: SessionKind) -> SessionInfo {
    serde_json::from_value(json!({
        "id": id, "title": id, "titleSource": "auto", "profileId": "p", "env": { "kind": "local" },
        "shell": "other", "kind": kind, "presentation": "classic", "integration": "unavailable",
        "phase": "unknown", "pid": 0, "state": "running", "nonce": "", "createdAt": 0
    }))
    .unwrap()
}

#[derive(Clone, Default)]
pub struct Fake(pub Arc<Mutex<World>>);

impl Fake {
    pub fn w(&self) -> MutexGuard<'_, World> {
        self.0.lock().unwrap()
    }
}

impl SpaceDeps for Fake {
    fn save(&self, space: &Space) {
        let mut w = self.w();
        w.saved.retain(|s| s.id != space.id);
        w.saved.push(space.clone());
    }
    fn delete(&self, id: &str) {
        self.w().saved.retain(|s| s.id != id);
    }
    fn load(&self) -> Vec<Space> {
        self.w().saved.clone()
    }
    fn settings(&self, _: &EnvPath) -> RepoSettings {
        RepoSettings {
            max_agent_spaces: Some(self.w().max),
            ..Default::default()
        }
    }
    fn create(&self, spec: SessionSpec) -> Result<SessionInfo, String> {
        let mut w = self.w();
        w.next += 1;
        let id = format!("s{}", w.next);
        let made = info(&id, spec.kind);
        w.created.push(spec);
        w.sessions.insert(id, made.clone());
        Ok(made)
    }
    fn session(&self, id: &str) -> Option<SessionInfo> {
        self.w().sessions.get(id).cloned()
    }
    fn sessions(&self) -> Vec<SessionInfo> {
        self.w().sessions.values().cloned().collect()
    }
    fn write(&self, id: &str, data: &str) {
        self.w().written.push((id.into(), data.into()));
    }
    fn close(&self, id: &str) {
        self.w().sessions.shift_remove(id);
    }
    fn status_of(&self, id: &str) -> Option<S> {
        self.w().status.get(id).copied()
    }
    fn profile_for(&self, _: &EnvRef, _: bool) -> Option<String> {
        Some("p".into())
    }
    fn emit(&self, _: &[Space]) {}
    fn notify(&self, _: &str) {}
    fn alert(&self, _: &str, title: &str, body: &str) {
        self.w().alerts.push(format!("{title}: {body}"));
    }
    fn auto_merge(&self) -> bool {
        self.w().auto
    }
    fn screen_of(&self, id: &str, lines: u32) -> Option<String> {
        Some(format!("screen:{id}:{lines}"))
    }
    fn run_gh(&self, _: &EnvRef, _: &str, _: &[&str]) -> Result<String, String> {
        Err("no gh".into())
    }
}

pub struct T {
    pub svc: Arc<SpaceService>,
    pub fake: Fake,
    pub dir: PathBuf,
    pub cwd: EnvPath,
    _root: tempfile::TempDir,
}

pub fn repo() -> (tempfile::TempDir, PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().canonicalize().unwrap().join("proj");
    std::fs::create_dir(&dir).unwrap();
    git(&dir, &["init", "-q", "-b", "main"]);
    // the identity is the repository's own: the person's git settings are not relied on
    git(&dir, &["config", "user.name", "t"]);
    git(&dir, &["config", "user.email", "t@t"]);
    git(&dir, &["config", "commit.gpgsign", "false"]);
    git(&dir, &["config", "core.hooksPath", "/dev/null"]);
    commit_file(&dir, "a.txt", "1\n");
    (root, dir)
}

pub fn local(path: &Path) -> EnvPath {
    env_path_of(&EnvRef::Local, path.to_str().unwrap())
}

pub fn setup_with(max: u32, auto: bool) -> T {
    let (root, dir) = repo();
    let fake = Fake::default();
    fake.w().max = max;
    fake.w().auto = auto;
    let waits = Waits {
        auto_merge: Duration::from_millis(30),
        enter: Duration::from_millis(5),
        ..Default::default()
    };
    T {
        svc: SpaceService::new(Box::new(fake.clone()), waits),
        cwd: local(&dir),
        fake,
        dir,
        _root: root,
    }
}

fn setup() -> T {
    setup_with(8, false)
}

impl T {
    fn project(&self) -> Space {
        self.svc.ensure_project(&self.cwd).unwrap()
    }
    fn from(&self, space: &Space) -> Space {
        self.svc
            .create(CreateArgs {
                from_space_id: Some(space.id.clone()),
                shell: true,
                ..Default::default()
            })
            .unwrap()
    }
    fn named(&self, name: &str, caller: Option<&str>) -> Result<Space, String> {
        self.svc.create(CreateArgs {
            cwd: Some(self.cwd.clone()),
            name: Some(name.into()),
            caller: caller.map(String::from),
            ..Default::default()
        })
    }
    fn status(&self, id: &str, state: S) {
        self.fake.w().status.insert(id.into(), state);
        self.svc.on_status(id);
    }
    fn agent_tab(&self, id: &str, space: Option<&Space>) {
        self.fake
            .w()
            .sessions
            .insert(id.into(), info(id, SessionKind::Agent));
        if let Some(s) = space {
            self.svc.assign_session(id, &s.id);
        }
    }
    fn spawn(&self, down: bool) -> Result<String, String> {
        self.svc
            .open_agent_here("me", Some(&self.cwd), "review it", None, down)
            .map(|r| r.1)
    }
}

fn path(s: &Space) -> PathBuf {
    s.path.path().into()
}

#[test]
fn creates_a_space_and_holds_the_first_prompt_until_the_agent_is_idle() {
    let t = setup();
    let s = t
        .svc
        .create(CreateArgs {
            cwd: Some(t.cwd.clone()),
            name: Some("Fix login".into()),
            prompt: Some("do it".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(
        (s.name.as_str(), s.branch.as_str(), s.base_branch.as_str()),
        ("fix-login", "arctri/fix-login", "main")
    );
    assert_eq!(
        (s.created_by, s.state),
        (CreatedBy::User, SpaceState::Ready)
    );
    assert!(t.fake.w().written.is_empty());
    t.status("s1", S::Ready);
    assert!(t.fake.w().written[0].1.contains("do it"));
    crate::core::tests::wait_until("the Enter", || {
        t.fake.w().written.iter().any(|w| w.1 == "\r")
    });
}

#[test]
fn only_the_creating_agent_manages_a_space() {
    let t = setup();
    let a = t.named("a", Some("main-agent")).unwrap();
    let b = t.named("b", Some("other-agent")).unwrap();
    assert!(t.svc.can_manage(&a, Some("main-agent")));
    assert!(!t.svc.can_manage(&a, Some("other-agent")));
    assert!(t.svc.remove(&b.id, true, Some("main-agent")).is_err());
    t.svc.remove(&a.id, true, Some("main-agent")).unwrap();
}

#[test]
fn refuses_nesting_and_enforces_the_ceiling() {
    let t = setup_with(1, false);
    let a = t.named("a", Some("x")).unwrap();
    let nested = t.svc.create(CreateArgs {
        cwd: Some(a.path.clone()),
        caller: Some(a.session_ids[0].clone()),
        ..Default::default()
    });
    assert!(nested.is_err());
    assert!(t
        .named("b", Some("x"))
        .unwrap_err()
        .contains("Limit reached"));
    t.named("u", None).unwrap(); // the person is not limited
}

#[test]
fn refuses_to_delete_unmerged_work_and_merges_a_clean_space() {
    let t = setup();
    let s = t.named("work", None).unwrap();
    commit_file(&path(&s), "new.txt", "n\n");
    let refused = t.svc.remove(&s.id, false, None).unwrap_err();
    assert_eq!(
        refused,
        "It has 1 unmerged commit(s). Pass force to discard them."
    );
    t.svc.merge(&s.id, None).unwrap();
    assert!(t.svc.get(&s.id).is_none());
    assert!(git(&t.dir, &["log", "--oneline"]).contains("Merge arctri/work"));
}

#[test]
fn adds_a_project_once_and_puts_a_worktree_under_it() {
    let t = setup();
    let p = t.project();
    assert_eq!(
        (p.kind, p.name.as_str(), p.branch.as_str()),
        (SpaceKind::Project, "proj", "main")
    );
    let again = t.svc.ensure_project(&local(&t.dir.join("sub"))).unwrap();
    assert_eq!(again.id, p.id);
    let w = t.from(&p);
    assert_eq!(w.parent_id.as_ref(), Some(&p.id));
    assert_eq!(w.base_branch, "main");
    assert_eq!(t.svc.space_for_cwd(&w.path).unwrap().id, w.id);
    assert_eq!(t.svc.space_for_cwd(&t.cwd).unwrap().id, p.id);
    assert_eq!(
        t.fake.w().sessions[&w.session_ids[0]].kind,
        SessionKind::Shell
    );
    let agent = t
        .svc
        .create(CreateArgs {
            from_space_id: Some(p.id.clone()),
            name: Some("ag".into()),
            caller: Some("x".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(
        t.fake.w().sessions[&agent.session_ids[0]].kind,
        SessionKind::Agent
    );
}

#[test]
fn renames_assigns_tabs_and_keeps_a_project_that_has_spaces() {
    let t = setup();
    let p = t.project();
    let w = t.from(&p);
    let r = t.svc.rename(&w.id, "  my task ").unwrap();
    assert_eq!(
        (r.name.as_str(), r.branch.clone(), r.custom_name),
        ("my task", w.branch.clone(), true)
    );
    t.svc.assign_session("tab-9", &w.id);
    assert_eq!(t.svc.space_of_session("tab-9").unwrap().id, w.id);
    assert!(t.svc.close_space(&p.id).is_err());
    t.svc.remove(&w.id, true, None).unwrap();
    t.svc.close_space(&p.id).unwrap();
    assert!(t.svc.list().is_empty());
}

#[test]
fn gives_each_worktree_the_smallest_free_slot_and_a_port() {
    let t = setup();
    let p = t.project();
    let a = t.from(&p);
    let b = t.from(&p);
    assert_eq!((a.slot, b.slot), (Some(1), Some(2)));
    let env: Vec<(String, String)> = [
        ("ARCTRI_SPACE", b.name.as_str()),
        ("ARCTRI_SPACE_SLOT", "2"),
        ("PORT", "3020"),
    ]
    .map(|(k, v)| (k.into(), v.into()))
    .into();
    assert_eq!(t.svc.env_for(&b.id), env);
    assert_eq!(
        t.svc.env_for(&p.id),
        [("ARCTRI_SPACE".to_string(), "proj".to_string())]
    );
    t.svc.remove(&a.id, true, None).unwrap();
    assert_eq!(t.from(&p).slot, Some(1));
}

#[test]
fn opens_an_agent_beside_the_caller_and_counts_it() {
    let t = setup_with(1, false);
    let p = t.project();
    t.agent_tab("me", Some(&p));
    let id = t.spawn(false).unwrap();
    assert_eq!(t.svc.space_of_session(&id).unwrap().id, p.id);
    assert!(t.spawn(false).unwrap_err().contains("Limit reached"));
}

#[test]
fn asks_the_spaces_agent_to_merge_on_a_conflict_or_starts_one() {
    let t = setup();
    let p = t.project();
    let w = t.from(&p);
    commit_file(&path(&w), "a.txt", "from the worktree\n");
    commit_file(&t.dir, "a.txt", "from main\n");
    assert_eq!(t.svc.request_merge(&w.id).unwrap(), (true, true, false));
    let tab = t.svc.agent_session(&w.id).unwrap();
    t.status(&tab, S::Ready);
    assert!(t
        .fake
        .w()
        .written
        .iter()
        .any(|(id, data)| id == &tab && data.contains("space_merge")));
    let before = t.svc.get(&w.id).unwrap().session_ids.len();
    assert!(!t.svc.request_merge(&w.id).unwrap().0);
    assert_eq!(t.svc.get(&w.id).unwrap().session_ids.len(), before);
}

#[test]
fn the_merge_button_saves_uncommitted_work_merges_and_removes() {
    let t = setup();
    let p = t.project();
    let w = t.from(&p);
    std::fs::write(path(&w).join("new.txt"), "hello\n").unwrap();
    commit_file(&t.dir, "b.txt", "main moved\n");
    assert_eq!(t.svc.request_merge(&w.id).unwrap(), (false, false, true));
    assert!(t.svc.get(&w.id).is_none());
    assert_eq!(
        std::fs::read_to_string(t.dir.join("new.txt")).unwrap(),
        "hello\n"
    );
    assert!(!path(&w).exists());
    assert_eq!(git(&t.dir, &["branch", "--list", &w.branch]).trim(), "");
}

#[test]
fn touches_nothing_when_the_base_has_uncommitted_work() {
    let t = setup();
    let p = t.project();
    let w = t.from(&p);
    std::fs::write(path(&w).join("new.txt"), "hello\n").unwrap();
    std::fs::write(t.dir.join("a.txt"), "edited, not committed\n").unwrap();
    assert!(t.svc.request_merge(&w.id).is_err());
    assert!(t.svc.get(&w.id).is_some());
    assert!(git(&path(&w), &["status", "--porcelain"]).contains("new.txt"));
}

fn agent_space(auto: bool) -> (T, Space, String) {
    let t = setup_with(8, auto);
    let a = t
        .svc
        .create(CreateArgs {
            cwd: Some(t.cwd.clone()),
            name: Some("task".into()),
            prompt: Some("go".into()),
            caller: Some("boss".into()),
            ..Default::default()
        })
        .unwrap();
    let tab = a.session_ids[0].clone();
    std::fs::write(path(&a).join("done.txt"), "x\n").unwrap();
    (t, a, tab)
}

fn pause() {
    std::thread::sleep(Duration::from_millis(900));
}

#[test]
fn merges_the_worktree_an_agent_opened_when_it_finishes() {
    let (t, a, tab) = agent_space(true);
    t.status(&tab, S::Working);
    t.status(&tab, S::Finished);
    crate::core::tests::wait_until("the merge", || t.svc.get(&a.id).is_none());
    assert_eq!(
        std::fs::read_to_string(t.dir.join("done.txt")).unwrap(),
        "x\n"
    );
}

#[test]
fn does_not_merge_when_it_starts_again_is_off_or_has_nothing() {
    let (again, a, tab) = agent_space(true);
    again.status(&tab, S::Working);
    again.status(&tab, S::Finished);
    again.status(&tab, S::Working);

    let (off, b, other) = agent_space(false);
    off.status(&other, S::Working);
    off.status(&other, S::Finished);

    let empty = setup_with(8, true);
    let e = empty.named("empty", Some("boss")).unwrap();
    empty.status(&e.session_ids[0], S::Working);
    empty.status(&e.session_ids[0], S::Finished);
    pause();
    assert!(again.svc.get(&a.id).is_some());
    assert!(off.svc.get(&b.id).is_some());
    assert!(empty.svc.get(&e.id).is_some());
}

#[test]
fn says_once_when_it_cannot_merge_by_itself() {
    let (t, a, tab) = agent_space(true);
    std::fs::write(t.dir.join("a.txt"), "uncommitted on main\n").unwrap();
    t.status(&tab, S::Working);
    t.status(&tab, S::Finished);
    crate::core::tests::wait_until("the alert", || !t.fake.w().alerts.is_empty());
    assert!(t.svc.get(&a.id).is_some());
    t.status(&tab, S::Finished);
    pause();
    assert_eq!(t.fake.w().alerts.len(), 1);
}

#[test]
fn an_agent_may_merge_its_own_space_but_not_a_siblings() {
    let t = setup();
    let p = t.project();
    let a = t.from(&p);
    let b = t.from(&p);
    commit_file(&path(&a), "a.txt", "from a\n");
    let tab = a.session_ids[0].clone();
    t.agent_tab(&tab, None);
    assert!(t.svc.merge(&b.id, Some(&tab)).is_err());
    t.svc.merge(&a.id, Some(&tab)).unwrap();
    assert_eq!(t.svc.get(&a.id).unwrap().state, SpaceState::Merged);
}

#[test]
fn places_started_agents_beside_the_caller_and_bounds_them() {
    let t = setup();
    let p = t.project();
    t.agent_tab("me", Some(&p));
    let child = t.spawn(false).unwrap();
    t.spawn(true).unwrap();
    let edges: Vec<Edge> = t
        .fake
        .w()
        .created
        .iter()
        .filter_map(|c| c.placement.as_ref().map(|p| p.edge))
        .collect();
    assert_eq!(edges, [Edge::Right, Edge::Bottom]);
    let nested = t
        .svc
        .open_agent_here(&child, Some(&t.cwd), "x", None, false);
    assert!(nested.is_err());

    t.fake.w().status.insert(child.clone(), S::Working);
    let list = t.svc.list_agents("me");
    let row = |id: &str| list.iter().find(|x| x["id"] == id).unwrap().clone();
    assert_eq!(row(&child)["mine"], true);
    assert_eq!(row(&child)["state"], "working");
    assert_eq!(row("me")["you"], true);
    assert_eq!(row("me")["mine"], false);

    t.agent_tab("other", Some(&p));
    assert!(t.svc.send_to_agent("other", &child, "hi").is_err());
    assert!(t.svc.close_agent("other", &child).is_err());
    t.svc.send_to_agent("me", &child, "more").unwrap();
    assert_eq!(
        t.svc.read_agent("other", &child, 40).unwrap(),
        format!("screen:{child}:40")
    );
    assert!(t.svc.read_agent("stranger", &child, 40).is_err());
    t.svc.close_agent("me", &child).unwrap();
    assert!(!t.fake.w().sessions.contains_key(&child));
}

#[test]
fn a_wait_does_not_end_before_the_task_has_started() {
    let t = setup();
    let p = t.project();
    t.agent_tab("me", Some(&p));
    let child = t.spawn(false).unwrap();
    let (svc, id) = (t.svc.clone(), child.clone());
    let waiting = std::thread::spawn(move || {
        svc.wait_agent("me", &id, WaitUntil::Stopped, Duration::from_secs(20))
    });
    crate::core::tests::wait_until("the waiter", || !t.svc.lock().waiters.is_empty());
    t.status(&child, S::Ready); // the task is typed in, the agent has not begun
    assert_eq!(t.svc.lock().waiters.len(), 1);
    t.status(&child, S::Working);
    assert_eq!(t.svc.lock().waiters.len(), 1);
    t.status(&child, S::Finished);
    let done = waiting.join().unwrap().unwrap();
    assert_eq!((done.state.as_str(), done.timed_out), ("finished", false));
}

#[test]
fn a_wait_ends_at_once_when_the_agent_ends_or_after_the_time() {
    let t = setup();
    let p = t.project();
    t.agent_tab("me", Some(&p));
    t.agent_tab("peer", Some(&p));
    t.fake.w().status.insert("peer".into(), S::Waiting);
    let now = t
        .svc
        .wait_agent("me", "peer", WaitUntil::Stopped, Duration::from_secs(5))
        .unwrap();
    assert_eq!((now.state.as_str(), now.timed_out), ("waiting", false));

    t.fake.w().status.insert("peer".into(), S::Working);
    let svc = t.svc.clone();
    let gone = std::thread::spawn(move || {
        svc.wait_agent("me", "peer", WaitUntil::Done, Duration::from_secs(20))
    });
    crate::core::tests::wait_until("the waiter", || !t.svc.lock().waiters.is_empty());
    t.fake.close("peer");
    t.svc.session_closed("peer");
    assert_eq!(gone.join().unwrap().unwrap().state, "exited");

    t.agent_tab("slow", Some(&p));
    t.fake.w().status.insert("slow".into(), S::Working);
    let started = Instant::now();
    let slow = t
        .svc
        .wait_agent("me", "slow", WaitUntil::Done, Duration::from_millis(10))
        .unwrap();
    assert_eq!((slow.state.as_str(), slow.timed_out), ("working", true));
    assert!(started.elapsed() >= Duration::from_secs(1));
}

fn on_branch(t: &T, p: &Space, branch: &str) -> Result<Space, String> {
    t.svc.create(CreateArgs {
        from_space_id: Some(p.id.clone()),
        shell: true,
        branch: Some(branch.into()),
        ..Default::default()
    })
}

#[test]
fn uses_a_branch_that_exists_or_makes_the_one_named() {
    let t = setup();
    let p = t.project();
    let fresh = on_branch(&t, &p, "feature/login").unwrap();
    assert_eq!(
        (fresh.name.as_str(), fresh.base_branch.as_str()),
        ("feature-login", "main")
    );
    git(&t.dir, &["branch", "old-work"]);
    assert_eq!(on_branch(&t, &p, "old-work").unwrap().branch, "old-work");
    assert!(on_branch(&t, &p, "bad name").is_err());
    assert!(on_branch(&t, &p, "feature/login").is_err()); // already checked out
}

#[test]
fn closing_keeps_the_checkout_and_it_opens_again() {
    let t = setup();
    let p = t.project();
    let w = on_branch(&t, &p, "keep-me").unwrap();
    commit_file(&path(&w), "k.txt", "k\n");
    t.svc.close_space(&w.id).unwrap();
    assert!(t.svc.get(&w.id).is_none());
    let list = t.svc.list_checkouts(&p.id).unwrap();
    let rows: Vec<_> = list
        .iter()
        .map(|c| (c["branch"].clone(), c["isMain"].clone(), c["open"].clone()))
        .collect();
    assert_eq!(
        rows,
        [
            (json!("main"), json!(true), json!(true)),
            (json!("keep-me"), json!(false), json!(false))
        ]
    );
    let there = list[1]["path"].as_str().unwrap();
    let back = t.svc.open_checkout(&p.id, there).unwrap();
    assert_eq!(
        (back.kind, back.branch.as_str(), back.parent_id.clone()),
        (SpaceKind::Worktree, "keep-me", Some(p.id.clone()))
    );
    assert_eq!(t.svc.open_checkout(&p.id, there).unwrap().id, back.id);
    assert!(t.svc.open_checkout(&p.id, "/not/a/checkout").is_err());
}

#[test]
fn opening_a_folder_again_shows_its_workspace() {
    let t = setup();
    let a = t.project();
    std::fs::create_dir(t.dir.join("sub")).unwrap();
    assert_eq!(t.svc.open_workspace(&t.cwd).unwrap().id, a.id);
    // a folder inside the repository belongs to the repository's workspace
    let below = local(&t.dir.join("sub"));
    assert_eq!(t.svc.open_workspace(&below).unwrap().id, a.id);
    // Duplicate still makes a second one, and opening then shows the first
    let b = t.svc.duplicate(&a.id).unwrap();
    assert_eq!(t.svc.open_workspace(&t.cwd).unwrap().id, a.id);
    assert_eq!(t.svc.list().len(), 2);
    t.svc.close_space(&a.id).unwrap();
    assert_eq!(t.svc.open_workspace(&t.cwd).unwrap().id, b.id);
    // a workspace around the folder is not the folder's: one for a home folder must not take every project
    let outside = tempfile::tempdir().unwrap();
    let around = local(&outside.path().canonicalize().unwrap());
    std::fs::create_dir(outside.path().join("inner")).unwrap();
    let parent = t.svc.open_workspace(&around).unwrap();
    let inner = local(&outside.path().canonicalize().unwrap().join("inner"));
    let child = t.svc.open_workspace(&inner).unwrap();
    assert_ne!(child.id, parent.id);
}

#[test]
fn the_same_folder_can_be_several_workspaces() {
    let t = setup();
    let a = t.project();
    let b = t.svc.add_workspace(&t.cwd).unwrap();
    let c = t.svc.duplicate(&a.id).unwrap();
    assert_eq!([&a.name, &b.name, &c.name], ["proj", "proj 2", "proj 3"]);
    assert_eq!(a.path, b.path);
    let w1 = on_branch(&t, &a, "one").unwrap();
    let w2 = on_branch(&t, &b, "two").unwrap();
    assert_eq!(
        (w1.parent_id.as_ref(), w2.parent_id.as_ref()),
        (Some(&a.id), Some(&b.id))
    );
    assert_eq!((w1.slot, w2.slot), (Some(1), Some(2)));
    assert!(t.svc.duplicate(&w1.id).is_err());
    t.svc.close_space(&c.id).unwrap();
    assert!(t.svc.list().iter().all(|s| s.id != c.id));
}

#[test]
fn restore_brings_back_an_agents_worktree_and_forgets_missing_folders() {
    let t = setup();
    let a = t.named("kept", Some("boss")).unwrap();
    let b = t.named("gone", Some("boss")).unwrap();
    std::fs::remove_dir_all(path(&b)).unwrap();
    let again = SpaceService::new(Box::new(t.fake.clone()), Waits::default());
    assert!(again.get(&a.id).unwrap().session_ids.is_empty());
    let before = t.fake.w().created.len();
    again.restore(&HashSet::new(), &HashSet::new());
    assert!(again.get(&b.id).is_none());
    assert_eq!(again.get(&a.id).unwrap().session_ids.len(), 1);
    let w = t.fake.w();
    assert_eq!(w.created.len(), before + 1);
    let options = &w.created[before].agent.as_ref().unwrap().options;
    assert_eq!(options.resume.as_deref(), Some("last"));
}

/// The window reopens the tabs it saved; an agent started here as well would be a second one in the same folder.
#[test]
fn restore_starts_no_agent_where_the_window_has_saved_tabs() {
    let t = setup();
    let a = t.named("kept", Some("boss")).unwrap();
    let again = SpaceService::new(Box::new(t.fake.clone()), Waits::default());
    let before = t.fake.w().created.len();
    again.restore(&HashSet::new(), &HashSet::from([a.id.clone()]));
    assert_eq!(t.fake.w().created.len(), before);
    assert!(again.get(&a.id).unwrap().session_ids.is_empty());
}

#[test]
fn a_deleted_folder_gets_no_workspace() {
    let t = setup();
    let a = t.named("merged", Some("boss")).unwrap();
    let gone = a.path.clone();
    t.svc.remove(&a.id, true, None).unwrap();
    assert!(t.svc.ensure_project(&gone).is_err());
    assert!(t.svc.list().iter().all(|s| s.path.path() != gone.path()));
}

// --- worktree.test.ts

#[test]
fn creates_merges_and_removes_a_worktree() {
    let (_root, dir) = repo();
    let env = EnvRef::Local;
    let main = dir.to_str().unwrap();
    let w = wt::worktree_path_for(main, "s1");
    wt::add_worktree(&env, main, &w, "arctri/s1", "main", false).unwrap();
    assert_eq!(wt::current_branch(&env, &w).unwrap(), "arctri/s1");
    std::fs::write(Path::new(&w).join("b.txt"), "x\n").unwrap();
    assert!(wt::is_dirty(&env, &w));
    let early = wt::merge_into(&env, &w, main, "arctri/s1", "m").unwrap_err();
    assert_eq!(early.reason, "dirty-space");
    git(Path::new(&w), &["add", "-A"]);
    git(Path::new(&w), &["commit", "-qm", "work"]);
    assert_eq!(wt::ahead_count(&env, main, "main", "arctri/s1"), 1);
    let summary = wt::diff_summary(&env, &w, "main", "arctri/s1");
    assert_eq!(
        (
            summary.files[0].status.as_str(),
            summary.files[0].path.as_str()
        ),
        ("A", "b.txt")
    );
    let base = wt::worktree_of_branch(&env, main, "main").unwrap();
    wt::merge_into(&env, &w, &base, "arctri/s1", "merge s1").unwrap();
    assert!(dir.join("b.txt").exists());
    wt::remove_worktree(&env, main, &w, "arctri/s1", false).unwrap();
    assert!(!Path::new(&w).exists());
}

#[test]
fn aborts_a_conflicting_merge_and_keeps_unmerged_work() {
    let (_root, dir) = repo();
    let env = EnvRef::Local;
    let main = dir.to_str().unwrap();
    let w = wt::worktree_path_for(main, "s2");
    wt::add_worktree(&env, main, &w, "arctri/s2", "main", false).unwrap();
    commit_file(Path::new(&w), "a.txt", "space\n");
    commit_file(&dir, "a.txt", "base\n");
    let r = wt::merge_into(&env, &w, main, "arctri/s2", "m").unwrap_err();
    assert_eq!(r.reason, "conflict");
    assert!(!wt::is_dirty(&env, main));
    assert!(wt::remove_worktree(&env, main, &w, "arctri/s2", false).is_err());
    wt::remove_worktree(&env, main, &w, "arctri/s2", true).unwrap();
}

#[test]
fn lists_every_checkout_and_checks_out_an_existing_branch() {
    let (_root, dir) = repo();
    let env = EnvRef::Local;
    let main = dir.to_str().unwrap();
    git(&dir, &["branch", "feature/x"]);
    assert!(wt::branch_exists(&env, main, "feature/x"));
    assert!(!wt::branch_exists(&env, main, "nope"));
    let w = wt::worktree_path_for(main, "feature-x");
    wt::add_worktree(&env, main, &w, "feature/x", "main", true).unwrap();
    let list = wt::list_worktrees(&env, main);
    let rows: Vec<_> = list
        .iter()
        .map(|c| (c.is_main, c.branch.as_deref()))
        .collect();
    assert_eq!(rows, [(true, Some("main")), (false, Some("feature/x"))]);
    let again = wt::worktree_path_for(main, "again");
    assert!(wt::add_worktree(&env, main, &again, "feature/x", "main", true).is_err());
}
