//! `src/main/git/sync-service.ts`: what Arctri knows about each repository, once per worktree however many tabs work
//! in it, and the one queue every git action that writes goes through.

use super::watch::{self, RepoIdentity};
use super::{error_text, parse, Options, Raw};
use crate::timers::Timers;
use crate::types::EnvRef;
use crate::util::now_ms;
use regex::Regex;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex, Weak};
use std::time::Duration;

const FETCH_GAP_MS: i64 = 60_000;
const FETCH_EVERY: Duration = Duration::from_secs(5 * 60);
const FETCH_DELAY: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
    Active,
    Unknown,
    Idle,
}

pub trait SyncDeps: Send + Sync {
    /// The tab's environment and folder; `None` once the tab is gone.
    fn session(&self, id: &str) -> Option<(EnvRef, String)>;
    /// Whether an agent in that tab may be changing files right now.
    fn agent_activity(&self, id: &str) -> Activity;
    fn emit(&self, channel: &str, payload: Value);
    fn refresh_branch(&self, id: &str);
    fn auto_fetch(&self) -> bool;
    /// A reading of a repository inside a WSL distribution, without starting git through wsl.exe each time.
    fn signature(&self, _env: &EnvRef, _cwd: &str) -> Option<String> {
        None
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RemoteError {
    pub code: &'static str,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub repo_id: String,
    pub repo_root: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head_sha: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upstream: Option<String>,
    pub ahead: Option<u64>,
    pub behind: Option<u64>,
    pub status: &'static str,
    pub dirty_on_disk: bool,
    /// Paths with unsaved edits in Arctri's editor.
    pub unsaved_in_arctri: Vec<String>,
    pub active_agent: bool,
    /// An agent runs here but reports no status, so it may be editing files.
    pub agent_unknown: bool,
    pub busy: bool,
    pub conflicts: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fetched_at: Option<i64>,
    pub checked_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote_error: Option<RemoteError>,
}

/// `Ok` carries an optional message; `Err` a code and git's words.
pub type SyncResult = Result<Option<String>, (&'static str, String)>;

pub fn result_json(r: &SyncResult) -> Value {
    match r {
        Ok(None) => json!({ "ok": true }),
        Ok(Some(message)) => json!({ "ok": true, "message": message }),
        Err((code, error)) => json!({ "ok": false, "code": code, "error": error }),
    }
}

fn no_repository() -> SyncResult {
    Err(("FAILED", "no repository".into()))
}

/// The branch's standing against its upstream. A failed remote check never reads as "up to date".
pub fn classify(
    fetching: bool,
    unknown: bool,
    detached: bool,
    upstream: bool,
    remote_error: bool,
    ahead: Option<u64>,
    behind: Option<u64>,
) -> &'static str {
    match (ahead, behind) {
        _ if fetching => "fetching",
        _ if unknown => "unknown",
        _ if detached => "detached",
        _ if !upstream => "no-upstream",
        _ if remote_error => "offline",
        (None, _) | (_, None) => "unknown",
        (Some(a), Some(b)) if a > 0 && b > 0 => "diverged",
        (_, Some(b)) if b > 0 => "behind",
        (Some(a), _) if a > 0 => "ahead",
        _ => "up-to-date",
    }
}

/// Tells a refused login from a server that cannot be reached, from git's words.
pub fn classify_remote_error(text: &str) -> &'static str {
    static AUTH: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)authentication failed|could not read (username|password)|permission denied \(publickey|terminal prompts disabled|invalid credentials|requested url returned error: 40[13]|repository not found").unwrap()
    });
    if AUTH.is_match(text) {
        "AUTH_REQUIRED"
    } else {
        "OFFLINE"
    }
}

/// `git status --porcelain` entries that mean an unresolved merge.
pub fn has_conflict(porcelain: &str) -> bool {
    porcelain.lines().any(|l| {
        matches!(
            l.get(..3),
            Some("DD " | "AU " | "UD " | "UA " | "DU " | "AA " | "UU ")
        )
    })
}

pub fn porcelain_paths(porcelain: &str) -> Vec<String> {
    parse::parse_status(porcelain)
        .into_iter()
        .map(|f| f.path)
        .collect()
}

/// Why now is not the time to change the files under the user, in the order they should hear it.
pub fn blockers(s: &Snapshot) -> Vec<(&'static str, &'static str)> {
    let mut out = Vec::new();
    if s.status == "detached" {
        out.push(("DETACHED", "HEAD is not on a branch"));
    } else if s.upstream.is_none() {
        out.push(("NO_UPSTREAM", "this branch does not track a remote branch"));
    }
    for (yes, code, text) in [
        (
            s.busy,
            "GIT_BUSY",
            "git is in the middle of an operation or locked by another process",
        ),
        (s.conflicts, "CONFLICTS", "there are unresolved conflicts"),
        (
            s.dirty_on_disk,
            "DIRTY_WORKTREE",
            "there are uncommitted changes",
        ),
        (
            !s.unsaved_in_arctri.is_empty(),
            "UNSAVED_EDITOR",
            "there are unsaved edits in the editor",
        ),
        (
            s.active_agent,
            "AGENT_ACTIVE",
            "an agent is working in this folder",
        ),
    ] {
        if yes {
            out.push((code, text));
        }
    }
    out
}

#[derive(Default)]
struct Flight {
    done: Mutex<Option<SyncResult>>,
    cv: Condvar,
}

#[derive(Default)]
struct Data {
    sessions: BTreeSet<String>,
    unsaved: BTreeMap<String, Vec<String>>,
    snapshot: Option<Snapshot>,
    fetching: Option<Arc<Flight>>,
    fetched_at: Option<i64>,
    remote_error: Option<RemoteError>,
}

impl Data {
    fn unsaved(&self) -> Vec<String> {
        let all: BTreeSet<&String> = self.unsaved.values().flatten().collect();
        all.into_iter().cloned().collect()
    }
}

struct Repo {
    id: RepoIdentity,
    env: EnvRef,
    /// A folder git can run in (the first tab's).
    cwd: String,
    data: Mutex<Data>,
    queue: Mutex<()>,
    /// The last reading the watcher compared with.
    last: Mutex<Option<String>>,
    watcher: Mutex<Option<notify::RecommendedWatcher>>,
}

impl Repo {
    fn new(id: RepoIdentity, env: EnvRef, cwd: String) -> Self {
        Self {
            id,
            env,
            cwd,
            data: Mutex::default(),
            queue: Mutex::new(()),
            last: Mutex::new(None),
            watcher: Mutex::new(None),
        }
    }

    fn git(&self, args: &[&str], seconds: u64) -> Raw {
        let options = Options {
            timeout: Some(Duration::from_secs(seconds)),
            ..Default::default()
        };
        super::run(&self.env, &self.cwd, args, options)
    }

    /// A folder inside a distribution is only reachable through the share, which reports no changes.
    fn reachable(&self) -> bool {
        !matches!(self.env, EnvRef::Wsl { .. }) || self.id.root.as_bytes().get(1) == Some(&b':')
    }
}

#[derive(Default)]
struct Maps {
    repos: HashMap<String, Arc<Repo>>,
    by_session: HashMap<String, String>,
}

pub struct GitSyncService {
    deps: Box<dyn SyncDeps>,
    me: Weak<GitSyncService>,
    maps: Mutex<Maps>,
    timers: Timers,
    focused: AtomicBool,
    blurred_at: AtomicI64,
    watching: bool,
}

impl GitSyncService {
    pub fn new(deps: Box<dyn SyncDeps>, watching: bool) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            deps,
            me: me.clone(),
            maps: Mutex::default(),
            timers: Timers::new(),
            focused: AtomicBool::new(true),
            blurred_at: AtomicI64::new(0),
            watching,
        })
    }

    fn later(
        &self,
        key: String,
        delay: Duration,
        job: impl FnOnce(&GitSyncService) + Send + 'static,
    ) {
        let me = self.me.clone();
        self.timers.set(key, delay, move || {
            if let Some(me) = me.upgrade() {
                job(&me);
            }
        });
    }

    fn repo(&self, repo_id: &str) -> Option<Arc<Repo>> {
        self.maps.lock().unwrap().repos.get(repo_id).cloned()
    }

    fn repo_for(&self, session: &str) -> Option<Arc<Repo>> {
        let maps = self.maps.lock().unwrap();
        maps.repos.get(maps.by_session.get(session)?).cloned()
    }

    fn current(&self, repo: &Arc<Repo>) -> bool {
        self.repo(&repo.id.repo_id)
            .is_some_and(|r| Arc::ptr_eq(&r, repo))
    }

    /// Connects a tab to its repository (call again when the tab's folder changes).
    pub fn attach(&self, session: &str) -> Option<String> {
        let (env, cwd) = self.deps.session(session)?;
        let identity = watch::resolve_repo(&env, &cwd);
        let previous = self.repo_of(session);
        let Some(identity) = identity else {
            self.detach(session);
            return None;
        };
        if previous.is_some_and(|p| p != identity.repo_id) {
            self.detach(session);
        }
        let id = identity.repo_id.clone();
        let (repo, new) = {
            let mut maps = self.maps.lock().unwrap();
            // the tab may have closed while git was asked
            self.deps.session(session)?;
            maps.by_session.insert(session.into(), id.clone());
            let new = !maps.repos.contains_key(&id);
            let repo = maps
                .repos
                .entry(id.clone())
                .or_insert_with(|| Arc::new(Repo::new(identity, env, cwd)));
            (repo.clone(), new)
        };
        repo.data.lock().unwrap().sessions.insert(session.into());
        if new {
            self.start(&repo);
        }
        if self.deps.auto_fetch() {
            self.schedule_fetch(&id, false, Duration::from_millis(1500));
        }
        Some(id)
    }

    pub fn detach(&self, session: &str) {
        let mut maps = self.maps.lock().unwrap();
        let Some(id) = maps.by_session.remove(session) else {
            return;
        };
        let Some(repo) = maps.repos.get(&id).cloned() else {
            return;
        };
        let empty = {
            let mut data = repo.data.lock().unwrap();
            data.sessions.remove(session);
            data.unsaved.remove(session);
            data.sessions.is_empty()
        };
        if empty {
            maps.repos.remove(&id);
            drop(maps);
            for kind in ["poll", "debounce", "interval", "fetch", "activity"] {
                self.timers.cancel(&format!("{kind}:{id}"));
            }
            repo.watcher.lock().unwrap().take();
        }
    }

    pub fn repo_of(&self, session: &str) -> Option<String> {
        self.maps.lock().unwrap().by_session.get(session).cloned()
    }

    /// Every tab working in the repository `session` is in (itself included).
    pub fn sessions_of(&self, session: &str) -> Vec<String> {
        match self.repo_for(session) {
            Some(r) => r.data.lock().unwrap().sessions.iter().cloned().collect(),
            None => vec![session.to_string()],
        }
    }

    fn start(&self, repo: &Arc<Repo>) {
        let id = repo.id.repo_id.clone();
        if self.watching {
            self.resync(repo);
            if repo.reachable() {
                let (me, event_id) = (self.me.clone(), id.clone());
                let watcher = watch::watch(
                    &watch::fs_path_of(&repo.env, &repo.id.git_dir),
                    &watch::fs_path_of(&repo.env, &repo.id.common_dir),
                    move || {
                        let Some(me) = me.upgrade() else { return };
                        let id = event_id.clone();
                        me.later(
                            format!("debounce:{event_id}"),
                            Duration::from_millis(300),
                            move |s| s.check(&id),
                        );
                    },
                );
                *repo.watcher.lock().unwrap() = watcher;
            }
            self.poll(&id);
        }
        self.every_so_often(&id);
    }

    fn poll(&self, id: &str) {
        let Some(repo) = self.repo(id) else { return };
        let millis = if repo.watcher.lock().unwrap().is_some() {
            30_000
        } else if self.focused.load(Ordering::SeqCst) {
            4_000
        } else {
            20_000
        };
        let id = id.to_string();
        self.later(
            format!("poll:{id}"),
            Duration::from_millis(millis),
            move |s| {
                s.check(&id);
                s.poll(&id);
            },
        );
    }

    fn every_so_often(&self, id: &str) {
        let id = id.to_string();
        self.later(format!("interval:{id}"), FETCH_EVERY, move |s| {
            let away = !s.focused.load(Ordering::SeqCst)
                && now_ms() - s.blurred_at.load(Ordering::SeqCst) > FETCH_EVERY.as_millis() as i64;
            if !away && s.deps.auto_fetch() {
                s.schedule_fetch(&id, false, FETCH_DELAY);
            }
            if s.repo(&id).is_some() {
                s.every_so_often(&id);
            }
        });
    }

    fn read_fingerprint(&self, repo: &Repo) -> Option<String> {
        if !repo.reachable() {
            if let Some(signature) = self.deps.signature(&repo.env, &repo.cwd) {
                return Some(signature);
            }
        }
        let git_dir = watch::fs_path_of(&repo.env, &repo.id.git_dir);
        watch::fingerprint(&repo.env, &repo.cwd, &git_dir)
    }

    /// Arctri changed the repository itself and told everyone: take the new state as the baseline.
    fn resync(&self, repo: &Repo) {
        let mut last = repo.last.lock().unwrap();
        if let Some(now) = self.read_fingerprint(repo) {
            *last = Some(now);
        }
    }

    /// Something was heard, or it is time to look: did HEAD or a ref move outside Arctri?
    fn check(&self, id: &str) {
        let Some(repo) = self.repo(id) else { return };
        let reason = {
            let mut last = repo.last.lock().unwrap();
            let Some(now) = self.read_fingerprint(&repo) else {
                return;
            };
            let reason = last
                .as_ref()
                .filter(|l| **l != now)
                .map(|l| watch::change_reason(l, &now));
            *last = Some(now);
            reason
        };
        let Some(reason) = reason else { return };
        let (first, before) = {
            let data = repo.data.lock().unwrap();
            let branch = data.snapshot.as_ref().map(|s| s.branch.clone());
            (data.sessions.first().cloned(), branch)
        };
        let Some(first) = first else { return };
        self.invalidate(&first, reason);
        let after = repo
            .data
            .lock()
            .unwrap()
            .snapshot
            .as_ref()
            .map(|s| s.branch.clone());
        if before != after && self.deps.auto_fetch() {
            self.schedule_fetch(id, false, FETCH_DELAY);
        }
    }

    /// An agent in this tab started or stopped working.
    pub fn agent_changed(&self, session: &str) {
        let Some(id) = self.repo_of(session) else {
            return;
        };
        let key = format!("activity:{id}");
        if self.timers.is_set(&key) {
            return;
        }
        self.later(key, Duration::from_millis(300), move |s| {
            s.compute(&id);
        });
    }

    /// Unsaved editor buffers.
    pub fn report_unsaved(&self, session: &str, rels: Vec<String>) {
        let Some(repo) = self.repo_for(session) else {
            return;
        };
        let snapshot = {
            let mut data = repo.data.lock().unwrap();
            let before = data.unsaved.get(session).cloned().unwrap_or_default();
            let changed = before != rels;
            if rels.is_empty() {
                data.unsaved.remove(session);
            } else {
                data.unsaved.insert(session.into(), rels);
            }
            let unsaved = data.unsaved();
            data.snapshot.clone().filter(|_| changed).map(|mut s| {
                s.unsaved_in_arctri = unsaved;
                s
            })
        };
        if let Some(snapshot) = snapshot {
            self.publish(&repo, snapshot);
        }
    }

    /// Reads the repository now (git is asked; nothing cached is trusted).
    pub fn compute(&self, repo_id: &str) -> Option<Snapshot> {
        let repo = self.repo(repo_id)?;
        let snapshot = self.read(&repo);
        self.publish(&repo, snapshot.clone());
        Some(snapshot)
    }

    fn read(&self, repo: &Repo) -> Snapshot {
        let [branch, sha, up, status] = std::thread::scope(|scope| {
            [
                &["symbolic-ref", "-q", "--short", "HEAD"][..],
                &["rev-parse", "--verify", "-q", "HEAD"],
                &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"],
                &["status", "--porcelain", "--untracked-files=normal"],
            ]
            .map(|args| scope.spawn(move || repo.git(args, 20)))
            .map(|t| t.join().unwrap_or_default())
        });
        let detached = branch.code != 0;
        let branch = (!detached).then(|| branch.stdout.trim().to_string());
        let upstream = (!detached && up.code == 0).then(|| up.stdout.trim().to_string());
        let (mut ahead, mut behind) = (None, None);
        if upstream.is_some() {
            let c = repo.git(&["rev-list", "--left-right", "--count", "HEAD...@{u}"], 20);
            if c.code == 0 {
                let mut n = c.stdout.split_whitespace().map(|n| n.parse().ok());
                (ahead, behind) = (n.next().flatten(), n.next().flatten());
            }
        }
        let unknown = status.code != 0 && sha.code != 0;
        let text = if status.code == 0 { &status.stdout } else { "" };
        let git_dir = watch::fs_path_of(&repo.env, &repo.id.git_dir);
        let busy = [
            "MERGE_HEAD",
            "CHERRY_PICK_HEAD",
            "REVERT_HEAD",
            "rebase-merge",
            "rebase-apply",
            "index.lock",
            "HEAD.lock",
        ]
        .iter()
        .any(|n| git_dir.join(n).exists());
        let sessions: Vec<String> = repo.data.lock().unwrap().sessions.iter().cloned().collect();
        let agents: Vec<Activity> = sessions
            .iter()
            .map(|s| self.deps.agent_activity(s))
            .collect();
        let data = repo.data.lock().unwrap();
        Snapshot {
            repo_id: repo.id.repo_id.clone(),
            repo_root: repo.id.root.clone(),
            status: classify(
                data.fetching.is_some(),
                unknown,
                detached,
                upstream.is_some(),
                data.remote_error.is_some(),
                ahead,
                behind,
            ),
            branch,
            head_sha: (sha.code == 0).then(|| sha.stdout.trim().to_string()),
            upstream,
            ahead,
            behind,
            dirty_on_disk: !text.trim().is_empty(),
            unsaved_in_arctri: data.unsaved(),
            active_agent: agents.contains(&Activity::Active),
            agent_unknown: agents.contains(&Activity::Unknown),
            busy,
            conflicts: has_conflict(text),
            fetched_at: data.fetched_at,
            checked_at: now_ms(),
            remote_error: data.remote_error.clone(),
        }
    }

    /// The last reading, or a fresh one when there is none yet.
    pub fn status(&self, session: &str) -> Option<Snapshot> {
        let id = self.repo_of(session).or_else(|| self.attach(session))?;
        let cached = self.repo(&id)?.data.lock().unwrap().snapshot.clone();
        cached.or_else(|| self.compute(&id))
    }

    fn publish(&self, repo: &Repo, snapshot: Snapshot) {
        let payload = {
            let mut data = repo.data.lock().unwrap();
            let same = data.snapshot.as_ref().is_some_and(|old| {
                Snapshot {
                    checked_at: snapshot.checked_at,
                    ..old.clone()
                } == snapshot
            });
            let payload = (!same).then(|| {
                json!({ "repoId": repo.id.repo_id, "sessionIds": data.sessions, "snapshot": snapshot })
            });
            data.snapshot = Some(snapshot);
            payload
        };
        if let Some(payload) = payload {
            self.deps.emit("git:syncChanged", payload);
        }
    }

    /// Asks the server what is new. Whoever asks while one is running shares it.
    pub fn fetch(&self, repo_id: &str) -> SyncResult {
        let Some(repo) = self.repo(repo_id) else {
            return no_repository();
        };
        let (flight, mine) = {
            let mut data = repo.data.lock().unwrap();
            match &data.fetching {
                Some(f) => (f.clone(), false),
                None => {
                    let f = Arc::new(Flight::default());
                    data.fetching = Some(f.clone());
                    (f, true)
                }
            }
        };
        if !mine {
            let done = flight
                .cv
                .wait_while(flight.done.lock().unwrap(), |d| d.is_none())
                .unwrap();
            return done.clone().unwrap_or_else(no_repository);
        }
        self.compute(repo_id); // shows "fetching"
        let result = if repo.git(&["remote"], 30).stdout.trim().is_empty() {
            Ok(Some("no remote".to_string()))
        } else {
            match super::fetch(&repo.env, &repo.cwd) {
                Ok(_) => {
                    let mut data = repo.data.lock().unwrap();
                    data.fetched_at = Some(now_ms());
                    data.remote_error = None;
                    Ok(None)
                }
                Err(message) => {
                    let code = classify_remote_error(&message);
                    repo.data.lock().unwrap().remote_error = Some(RemoteError {
                        code,
                        message: message.clone(),
                    });
                    Err((code, message))
                }
            }
        };
        repo.data.lock().unwrap().fetching = None;
        self.compute(repo_id);
        if self.watching {
            self.resync(&repo);
        }
        *flight.done.lock().unwrap() = Some(result.clone());
        flight.cv.notify_all();
        result
    }

    /// A fetch soon: bursts of reasons become one, and a recent one is not repeated unless asked by hand.
    pub fn schedule_fetch(&self, repo_id: &str, manual: bool, delay: Duration) {
        let Some(repo) = self.repo(repo_id) else {
            return;
        };
        {
            let data = repo.data.lock().unwrap();
            if data.fetching.is_some()
                || (!manual
                    && data
                        .fetched_at
                        .is_some_and(|at| now_ms() - at < FETCH_GAP_MS))
            {
                return;
            }
        }
        let key = format!("fetch:{repo_id}");
        if self.timers.is_set(&key) {
            return;
        }
        let id = repo_id.to_string();
        self.later(key, delay, move |s| {
            let _ = s.fetch(&id);
        });
    }

    pub fn set_focused(&self, focused: bool) {
        self.focused.store(focused, Ordering::SeqCst);
        if !focused {
            self.blurred_at.store(now_ms(), Ordering::SeqCst);
        } else if self.deps.auto_fetch() {
            let ids: Vec<String> = self.maps.lock().unwrap().repos.keys().cloned().collect();
            for id in ids {
                self.schedule_fetch(&id, false, FETCH_DELAY);
            }
        }
    }

    /// Runs a git action that writes after the ones before it in the same worktree.
    pub fn queue<T>(&self, repo_id: Option<&str>, job: impl FnOnce() -> T) -> T {
        let repo = repo_id.and_then(|id| self.repo(id));
        let _turn = repo
            .as_ref()
            .map(|r| r.queue.lock().unwrap_or_else(|e| e.into_inner()));
        job()
    }

    /// After something changed the repository: every tab reads its branch, the standing is read again, views reload.
    pub fn invalidate(&self, session: &str, reason: &str) {
        let repo = self.repo_for(session);
        let ids = self.sessions_of(session);
        for id in &ids {
            self.deps.refresh_branch(id);
        }
        if let Some(repo) = repo.filter(|r| self.current(r)) {
            self.compute(&repo.id.repo_id);
            if self.watching {
                self.resync(&repo);
            }
        }
        self.deps.emit(
            "git:repoChanged",
            json!({ "sessionIds": ids, "reason": reason }),
        );
    }

    /// The reading and the changed paths for the dialog shown before an agent starts.
    pub fn pre_work(&self, env: &EnvRef, cwd: &str) -> Value {
        let Some(identity) = watch::resolve_repo(env, cwd) else {
            return json!({ "snapshot": null, "dirtyFiles": [] });
        };
        // a folder no tab works in yet is read without being registered
        let snapshot = match self.repo(&identity.repo_id) {
            Some(_) => self.compute(&identity.repo_id),
            None => Some(self.read(&Repo::new(identity, env.clone(), cwd.into()))),
        };
        let options = Options::default();
        let status = super::run(
            env,
            cwd,
            &["status", "--porcelain", "--untracked-files=normal"],
            options,
        );
        let mut dirty = if status.code == 0 {
            porcelain_paths(&status.stdout)
        } else {
            vec![]
        };
        dirty.truncate(10);
        json!({ "snapshot": snapshot, "dirtyFiles": dirty })
    }

    /// Brings the current branch up to its upstream by fast-forward, or explains why not. The branch the user saw is
    /// checked again after the fetch.
    pub fn update_safe(
        &self,
        session: &str,
        head: Option<&str>,
        upstream: Option<&str>,
    ) -> SyncResult {
        let Some(repo) = self.repo_for(session) else {
            return no_repository();
        };
        let id = repo.id.repo_id.clone();
        self.queue(Some(&id), || {
            let check = || -> Result<Snapshot, (&'static str, String)> {
                let s = self
                    .compute(&id)
                    .ok_or(("FAILED", "could not read the repository".to_string()))?;
                if head.is_some_and(|h| s.head_sha.as_deref() != Some(h))
                    || upstream.is_some_and(|u| s.upstream.as_deref() != Some(u))
                {
                    let text = "the branch changed since you looked: check it again";
                    return Err(("BRANCH_CHANGED", text.into()));
                }
                match blockers(&s).first() {
                    Some(&(code, text)) => Err((code, text.into())),
                    None => Ok(s),
                }
            };
            check()?;
            self.fetch(&id)?;
            let second = check()?;
            let (ahead, behind) = (second.ahead.unwrap_or(0), second.behind.unwrap_or(0));
            if ahead > 0 && behind > 0 {
                let text = "manual resolution required: local and remote both have new commits";
                return Err(("DIVERGED", text.into()));
            }
            if behind == 0 {
                let state = if ahead > 0 { "ahead" } else { "up-to-date" };
                return Ok(Some(state.into()));
            }
            let r = repo.git(&["merge", "--ff-only", "@{upstream}"], 120);
            self.invalidate(session, "update");
            if r.code == 0 {
                Ok(Some("updated".into()))
            } else {
                Err(("FAILED", error_text(&r)))
            }
        })
    }
}

#[cfg(test)]
#[path = "sync_tests.rs"]
mod tests;
