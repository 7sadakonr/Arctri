//! The cases of `engine.test.ts`.

use super::*;
use crate::persistence::{db, history};
use serde_json::json;

struct Fake {
    db: Mutex<rusqlite::Connection>,
    files: Mutex<HashMap<String, Vec<DirEntry>>>,
    texts: Mutex<HashMap<String, String>>,
    slow_executables: bool,
    calls: Mutex<Vec<String>>,
}

impl CompletionDeps for Fake {
    fn history(&self, key: &str, prefix: &str, limit: u32, cwd: &str) -> Vec<HistoryEntry> {
        history::search(&self.db.lock().unwrap(), key, prefix, limit, Some(cwd)).unwrap()
    }
    fn list_dir(&self, _: &EnvRef, dir: &str) -> Vec<DirEntry> {
        self.calls.lock().unwrap().push(format!("ls {dir}"));
        let files = self.files.lock().unwrap();
        files.get(dir).map_or_else(Vec::new, |list| {
            list.iter()
                .map(|e| DirEntry {
                    name: e.name.clone(),
                    is_dir: e.is_dir,
                })
                .collect()
        })
    }
    fn read_small_text(&self, _: &EnvRef, file: &str, _: u64) -> Option<String> {
        self.texts.lock().unwrap().get(file).cloned()
    }
    fn git_branches(&self, _: &EnvRef, _: &str) -> Vec<String> {
        ["main", "feature/แก้บั๊ก", "origin/main"]
            .map(String::from)
            .into()
    }
    fn list_executables(&self, _: &EnvRef) -> Vec<String> {
        if self.slow_executables {
            std::thread::sleep(Duration::from_secs(3));
        }
        ["git", "node", "npm", "pnpm", "python"]
            .map(String::from)
            .into()
    }
    fn home_dir(&self, _: &EnvRef) -> String {
        "/home/me".into()
    }
}

fn fake_with(slow_executables: bool) -> Arc<Fake> {
    let file = std::path::Path::new(":memory:");
    let (memory, _) = db::open(file, &db::APP_MIGRATIONS).unwrap();
    Arc::new(Fake {
        db: Mutex::new(memory),
        files: Mutex::default(),
        texts: Mutex::default(),
        slow_executables,
        calls: Mutex::default(),
    })
}

fn fake() -> Arc<Fake> {
    fake_with(false)
}

impl Fake {
    fn dir(&self, dir: &str, entries: &[(&str, bool)]) {
        let list = entries
            .iter()
            .map(|(name, is_dir)| DirEntry {
                name: (*name).into(),
                is_dir: *is_dir,
            })
            .collect();
        self.files.lock().unwrap().insert(dir.into(), list);
    }
    fn record(&self, key: &str, command: &str, ago: i64, cwd: Option<&str>) {
        let at = now_ms() - ago;
        history::record(&self.db.lock().unwrap(), 100, key, command, cwd, None, at).unwrap();
    }
}

fn session(env: serde_json::Value, shell: &str, cwd: &str) -> SessionInfo {
    let mut at = env.clone();
    at["env"] = at["kind"].take();
    at.as_object_mut().unwrap().remove("kind");
    at["path"] = cwd.into();
    serde_json::from_value(json!({
        "id": "s", "title": "t", "titleSource": "auto", "profileId": "x", "env": env, "shell": shell,
        "kind": "shell", "presentation": "blocks", "integration": "active", "phase": "editing",
        "cwd": at, "pid": 1, "state": "running", "nonce": "n", "createdAt": 0
    }))
    .unwrap()
}

fn wsl(cwd: &str) -> SessionInfo {
    session(json!({ "kind": "wsl", "distro": "Ubuntu" }), "bash", cwd)
}

fn win() -> SessionInfo {
    session(json!({ "kind": "windows" }), "pwsh", "C:\\proj")
}

struct Ask(CompletionEngine, SessionInfo);

impl Ask {
    fn ask(&self, line: &str) -> Response {
        let req = Request {
            request_id: 1,
            session_id: "s".into(),
            line: line.into(),
            cursor: line.encode_utf16().count(),
        };
        self.0.query(&req, Some(self.1.clone()))
    }
    fn labels(&self, line: &str) -> Vec<String> {
        self.ask(line).items.into_iter().map(|i| i.label).collect()
    }
}

fn setup(info: SessionInfo, deps: &Arc<Fake>) -> Ask {
    Ask(
        CompletionEngine::new(deps.clone(), Duration::from_millis(1500)),
        info,
    )
}

#[test]
fn suggests_git_subcommands_and_branches() {
    let e = setup(wsl("/home/me/proj"), &fake());
    let sub = e.ask("git ch");
    let checkout = sub.items.iter().find(|i| i.label == "checkout").unwrap();
    assert_eq!(
        (checkout.insert_text.as_str(), checkout.replace),
        ("checkout ", [4, 6])
    );
    let br = e.ask("git checkout fe");
    assert_eq!(br.items.len(), 1);
    assert_eq!(br.items[0].insert_text, "feature/แก้บั๊ก ");
    assert!(e.labels("git checkout -b ne").is_empty());
}

#[test]
fn completes_commands_from_path_and_builtins_per_environment() {
    let deps = fake();
    let w = setup(win(), &deps);
    assert!(w.labels("Get-Ch").contains(&"Get-ChildItem".to_string()));
    assert!(w.labels("nod").contains(&"node".to_string()));
    let l = setup(wsl("/home/me/proj"), &deps);
    assert!(!l.labels("Get-Ch").contains(&"Get-ChildItem".to_string()));
    assert!(l.labels("ech").contains(&"echo".to_string()));
}

#[test]
fn completes_paths_with_spaces_and_quotes_them() {
    let deps = fake();
    deps.dir(
        "C:\\proj",
        &[
            ("My Documents", true),
            ("main.ts", false),
            (".hidden", true),
            ("งานใหม่", true),
        ],
    );
    let w = setup(win(), &deps);
    let r = w.ask("cd M");
    let my = r
        .items
        .iter()
        .find(|i| i.label.starts_with("My Documents"))
        .unwrap();
    assert_eq!(
        (my.insert_text.as_str(), my.kind),
        ("'My Documents\\'", "dir")
    );
    assert!(!r.items.iter().any(|i| i.label == ".hidden\\"));
    assert_eq!(w.labels("cd ง")[0], "งานใหม่\\");
    assert!(w.labels("cd .").contains(&".hidden\\".to_string()));

    let bash = setup(wsl("/home/me/p"), &deps);
    deps.dir("/home/me/p", &[("my docs", true)]);
    assert_eq!(bash.ask("cd my").items[0].insert_text, "my\\ docs/");
    deps.dir("/home/me/p/my docs", &[("a b.txt", false)]);
    assert_eq!(
        bash.ask("cat \"my docs/a").items[0].insert_text,
        "\"my docs/a b.txt\""
    );
}

#[test]
fn suggests_package_scripts() {
    let deps = fake();
    let text = r#"{"scripts":{"build":"vite build","test":"vitest","test:e2e":"playwright test"}}"#;
    deps.texts
        .lock()
        .unwrap()
        .insert("C:\\proj\\package.json".into(), text.into());
    let w = setup(win(), &deps);
    let r = w.ask("npm run te");
    assert_eq!(w.labels("npm run te"), ["test", "test:e2e"]);
    assert_eq!(r.items[0].detail.as_deref(), Some("vitest"));
    assert!(w.labels("pnpm bu").contains(&"build".to_string()));
    assert!(w.labels("npm ru").contains(&"run".to_string()));
}

#[test]
fn ranks_history_and_offers_grey_text() {
    let deps = fake();
    let key = "wsl:Ubuntu:bash";
    deps.record(key, "git status", 1000, Some("/home/me/proj"));
    deps.record(key, "git status", 0, None);
    deps.record(key, "git stash list", 5000, None);
    deps.record("windows:pwsh", "git stash windows-only", 0, None);
    let e = setup(wsl("/home/me/proj"), &deps);
    let r = e.ask("git sta");
    let past: Vec<&str> = r
        .items
        .iter()
        .filter(|i| i.kind == "history")
        .map(|i| i.insert_text.as_str())
        .collect();
    assert_eq!(past, ["git status", "git stash list"]);
    assert_eq!(r.ghost.as_deref(), Some("git status"));
    assert!(!r
        .items
        .iter()
        .any(|i| i.insert_text.contains("windows-only")));
}

#[test]
fn grey_text_prefers_a_frequent_command_from_this_folder() {
    let deps = fake();
    let key = "wsl:Ubuntu:bash";
    for i in 0..4 {
        let ago = 60_000 * (i + 10);
        deps.record(key, "cd /home/me/proj/api", ago, Some("/home/me/proj"));
    }
    deps.record(key, "cd /tmp/other", 1000, Some("/elsewhere"));
    let e = setup(wsl("/home/me/proj"), &deps);
    assert_eq!(e.ask("cd ").ghost.as_deref(), Some("cd /home/me/proj/api"));
}

#[test]
fn grey_text_completes_a_typed_folder_name_but_never_a_fuzzy_match() {
    let deps = fake();
    deps.dir("/home/me/proj", &[("Desktop", true), ("Design.md", false)]);
    let e = setup(wsl("/home/me/proj"), &deps);
    let r = e.ask("cd Des");
    assert_eq!(r.ghost.as_deref(), Some("cd Desktop/"));
    assert_eq!(e.labels("cd Des"), ["Desktop/"]);
    assert_eq!(e.ask("cd esk").ghost, None);
    assert_eq!(e.ask("git ch").ghost.as_deref(), Some("git checkout "));
}

#[test]
fn stays_silent_when_busy_for_agents_and_for_blank_input() {
    let deps = fake();
    let mut busy = wsl("/home/me/proj");
    busy.phase = ShellPhase::Executing;
    assert!(setup(busy, &deps).labels("git ch").is_empty());
    let mut agent = wsl("/home/me/proj");
    agent.kind = SessionKind::Agent;
    assert!(setup(agent, &deps).labels("git ch").is_empty());
    assert!(setup(wsl("/home/me/proj"), &deps).labels("   ").is_empty());
}

#[test]
fn a_slow_provider_does_not_hold_the_others_back() {
    let deps = fake_with(true);
    deps.record("windows:pwsh", "git status", 0, None);
    let e = Ask(
        CompletionEngine::new(deps.clone(), Duration::from_millis(300)),
        win(),
    );
    let started = Instant::now();
    assert!(e.labels("git s").contains(&"status".to_string()));
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[test]
fn only_looks_things_up() {
    let deps = fake();
    let w = setup(win(), &deps);
    w.ask("rm -rf \"; calc.exe\" ");
    w.ask("cd $(evil)");
    assert!(deps
        .calls
        .lock()
        .unwrap()
        .iter()
        .all(|c| c.starts_with("ls ")));
}
