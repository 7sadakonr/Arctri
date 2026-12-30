//! `space-service.ts`: the Spaces, the agent tabs started by agents, the messages waiting for an agent to stop,
//! and the merges.

use super::naming::{branch_for, dup_name, unique_name};
use super::worktree::{self as wt, refused, MergeError};
use crate::agents::parse::State as AgentState;
use crate::git::watch::resolve_repo;
use crate::git::{self, valid_branch_name, Options};
use crate::persistence::sessions::env_path;
use crate::timers::Timers;
use crate::types::*;
use crate::util::{now_ms, uuid};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

const DEFAULT_MAX_AGENT_SPACES: u32 = 8;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoSettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub setup_command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copy_globs: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_agent_spaces: Option<u32>,
}

pub fn env_ref_of(p: &EnvPath) -> EnvRef {
    match p {
        EnvPath::Wsl { distro, .. } => EnvRef::Wsl {
            distro: distro.clone(),
        },
        EnvPath::Windows { .. } => EnvRef::Windows,
        EnvPath::Local { .. } => EnvRef::Local,
    }
}

pub fn env_path_of(env: &EnvRef, path: &str) -> EnvPath {
    let distro = match env {
        EnvRef::Wsl { distro } => Some(distro.clone()),
        _ => None,
    };
    env_path(Some(env.kind_name()), distro, Some(path.into())).expect("a known environment")
}

fn distro_of(p: &EnvPath) -> Option<&str> {
    match p {
        EnvPath::Wsl { distro, .. } => Some(distro),
        _ => None,
    }
}

/// The folder as the disk names it (a symlinked /var and /private/var are one place); WSL paths are left alone.
fn real(p: &EnvPath) -> String {
    if matches!(p, EnvPath::Wsl { .. }) {
        return p.path().into();
    }
    // the nearest folder that exists is resolved; what is below it (a path not made yet) is kept as written
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    let mut cur = PathBuf::from(p.path());
    for _ in 0..64 {
        if let Ok(found) = std::fs::canonicalize(&cur) {
            let mut out = found;
            out.extend(rest.iter().rev());
            let out = out.to_string_lossy().into_owned();
            return out.strip_prefix(r"\\?\").map_or(out.clone(), String::from);
        }
        match (cur.parent(), cur.file_name()) {
            (Some(up), Some(name)) => {
                rest.push(name.to_owned());
                cur = up.to_path_buf();
            }
            _ => break,
        }
    }
    p.path().into()
}

pub fn repo_key(p: &EnvPath) -> String {
    format!(
        "{}:{}:{}",
        p.kind_name(),
        distro_of(p).unwrap_or(""),
        p.path()
    )
}

fn folder_name(path: &str) -> &str {
    path.trim_end_matches(['\\', '/'])
        .rsplit(['\\', '/'])
        .next()
        .filter(|n| !n.is_empty())
        .unwrap_or(path)
}

/// States in which the agent has stopped and can take a message.
fn idle(s: AgentState) -> bool {
    matches!(
        s,
        AgentState::Ready | AgentState::Waiting | AgentState::Finished
    )
}

fn ended(i: &SessionInfo) -> bool {
    matches!(i.state, SessionState::Exited | SessionState::Failed)
}

fn runs_agent(i: &SessionInfo) -> bool {
    i.kind == SessionKind::Agent || i.running_agent.is_some()
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum WaitUntil {
    #[default]
    Stopped,
    Blocked,
    Done,
}

impl WaitUntil {
    fn matches(self, s: AgentState) -> bool {
        use AgentState::*;
        match self {
            WaitUntil::Stopped => matches!(s, Ready | Waiting | NeedsApproval | Finished),
            WaitUntil::Blocked => matches!(s, Waiting | NeedsApproval),
            WaitUntil::Done => s == Finished,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WaitResult {
    pub state: String,
    pub timed_out: bool,
}

fn state_word(s: AgentState) -> String {
    serde_json::to_value(s)
        .ok()
        .and_then(|v| v.as_str().map(String::from))
        .unwrap_or_default()
}

/// What the service needs from the rest of the app.
pub trait SpaceDeps: Send + Sync {
    fn save(&self, space: &Space);
    fn delete(&self, id: &str);
    fn load(&self) -> Vec<Space>;
    fn settings(&self, repo: &EnvPath) -> RepoSettings;
    fn create(&self, spec: SessionSpec) -> Result<SessionInfo, String>;
    fn session(&self, id: &str) -> Option<SessionInfo>;
    /// Every session, oldest first.
    fn sessions(&self) -> Vec<SessionInfo>;
    fn write(&self, id: &str, data: &str);
    fn close(&self, id: &str);
    fn status_of(&self, id: &str) -> Option<AgentState>;
    fn profile_for(&self, env: &EnvRef, agent: bool) -> Option<String>;
    fn emit(&self, spaces: &[Space]);
    fn notify(&self, message: &str);
    /// Tells the person something about a session's Space (a notification on its tab).
    fn alert(&self, session: &str, title: &str, body: &str);
    /// Whether a worktree an agent opened is merged and removed by itself when that agent finishes.
    fn auto_merge(&self) -> bool;
    /// What an agent's tab shows: the last `lines` lines.
    fn screen_of(&self, session: &str, lines: u32) -> Option<String>;
    fn run_gh(&self, env: &EnvRef, cwd: &str, args: &[&str]) -> Result<String, String>;
}

#[derive(Debug, Clone, Copy)]
pub struct Waits {
    pub auto_merge: Duration,
    /// Before the Enter that sends a pasted message.
    pub enter: Duration,
    /// Before a message goes to an agent that reports no state.
    pub fallback: Duration,
    /// Before the setup command is typed into a new shell.
    pub setup: Duration,
    /// Before a Space its own agent merged is removed, so the agent has its answer.
    pub remove_own: Duration,
    pub start: Duration,
}

impl Default for Waits {
    fn default() -> Self {
        Self {
            auto_merge: Duration::from_secs(8),
            enter: Duration::from_millis(150),
            fallback: Duration::from_secs(6),
            setup: Duration::from_millis(1500),
            remove_own: Duration::from_secs(5),
            start: Duration::from_secs(30),
        }
    }
}

#[derive(Default)]
pub struct CreateArgs {
    /// A folder inside the repository. Ignored when `from_space_id` is given.
    pub cwd: Option<EnvPath>,
    /// The Space the new one branches from.
    pub from_space_id: Option<String>,
    /// A plain shell instead of an agent.
    pub shell: bool,
    pub name: Option<String>,
    pub prompt: Option<String>,
    pub agent_id: Option<AgentId>,
    pub base_branch: Option<String>,
    /// An existing branch is checked out as it is, a new one is made from the base.
    pub branch: Option<String>,
    /// Set when an agent asks: the session that is calling.
    pub caller: Option<String>,
}

struct Waiter {
    key: u64,
    session: String,
    until: WaitUntil,
    answer: Sender<WaitResult>,
}

#[derive(Default)]
struct State {
    spaces: IndexMap<String, Space>,
    /// Messages waiting for an agent to stop.
    queue: HashMap<String, VecDeque<String>>,
    /// Agent tabs an agent opened; they count towards the same ceiling as agent-made Spaces.
    agent_tabs: HashSet<String>,
    /// Agent tab → the session that spawned it.
    spawned_by: HashMap<String, String>,
    /// Agent tabs whose task has not started yet: they must not look finished.
    awaiting_start: HashSet<String>,
    waiters: Vec<Waiter>,
    /// Spaces whose automatic merge failed: not tried again until the agent works again.
    auto_merge_tried: HashSet<String>,
    /// Spaces waiting out the pause before an automatic merge.
    auto_merging: HashSet<String>,
    sequence: u64,
}

impl State {
    fn of_session(&self, id: &str) -> Option<&Space> {
        self.spaces
            .values()
            .find(|s| s.session_ids.iter().any(|x| x == id))
    }

    fn in_repo(&self, repo: &EnvPath) -> Vec<&Space> {
        let key = repo_key(repo);
        self.spaces
            .values()
            .filter(|s| repo_key(&s.repo_root) == key)
            .collect()
    }
}

pub struct SpaceService {
    deps: Box<dyn SpaceDeps>,
    state: Mutex<State>,
    /// Held while git and the list of Spaces are changed together, one change at a time.
    changes: Mutex<()>,
    timers: Timers,
    waits: Waits,
    me: Weak<SpaceService>,
}

type Outcome<T> = Result<T, String>;

impl SpaceService {
    pub fn new(deps: Box<dyn SpaceDeps>, waits: Waits) -> Arc<Self> {
        let mut state = State::default();
        for mut s in deps.load() {
            if !matches!(s.state, SpaceState::Discarded | SpaceState::Merged) {
                s.session_ids.clear();
                state.spaces.insert(s.id.clone(), s);
            }
        }
        Arc::new_cyclic(|me| Self {
            deps,
            state: Mutex::new(state),
            changes: Mutex::new(()),
            timers: Timers::new(),
            waits,
            me: me.clone(),
        })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn changing(&self) -> MutexGuard<'_, ()> {
        self.changes.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn later(
        &self,
        key: String,
        delay: Duration,
        job: impl FnOnce(&SpaceService) + Send + 'static,
    ) {
        let me = self.me.clone();
        self.timers.set(key, delay, move || {
            if let Some(me) = me.upgrade() {
                job(&me);
            }
        });
    }

    fn next(&self) -> u64 {
        let mut s = self.lock();
        s.sequence += 1;
        s.sequence
    }

    pub fn list(&self) -> Vec<Space> {
        self.lock().spaces.values().cloned().collect()
    }

    pub fn get(&self, id: &str) -> Option<Space> {
        self.lock().spaces.get(id).cloned()
    }

    pub fn space_of_session(&self, id: &str) -> Option<Space> {
        self.lock().of_session(id).cloned()
    }

    fn put(&self, s: Space) {
        self.lock().spaces.insert(s.id.clone(), s.clone());
        self.deps.save(&s);
        self.deps.emit(&self.list());
    }

    /// Changes a Space that is still there.
    fn update(&self, id: &str, change: impl FnOnce(&mut Space)) -> Option<Space> {
        let s = {
            let mut state = self.lock();
            let s = state.spaces.get_mut(id)?;
            change(s);
            s.clone()
        };
        self.deps.save(&s);
        self.deps.emit(&self.list());
        Some(s)
    }

    fn drop_space(&self, id: &str) {
        self.lock().spaces.shift_remove(id);
        self.deps.delete(id);
    }

    fn can_manage_in(state: &State, target: &Space, caller: Option<&str>) -> bool {
        let Some(caller) = caller else { return true };
        if target.created_by != CreatedBy::Agent {
            return false;
        }
        match state.of_session(caller) {
            Some(own) => target.parent_id.as_ref() == Some(&own.id),
            None => target.creator_session_id.as_deref() == Some(caller),
        }
    }

    /// Who may send to, merge and delete a Space: the agent that made it. The person always may.
    pub fn can_manage(&self, target: &Space, caller: Option<&str>) -> bool {
        Self::can_manage_in(&self.lock(), target, caller)
    }

    /// The smallest free number (from 1) among the Spaces of a repository.
    fn free_slot(&self, repo: &EnvPath) -> u32 {
        let state = self.lock();
        let used: HashSet<u32> = state.in_repo(repo).iter().filter_map(|s| s.slot).collect();
        (1..).find(|n| !used.contains(n)).unwrap_or(1)
    }

    /// What an agent has open in a repository: Spaces it made and tabs it started. They share one ceiling.
    fn agent_load(&self, repo: &EnvPath) -> u32 {
        let (spaces, tabs): (usize, Vec<String>) = {
            let state = self.lock();
            let spaces = state
                .in_repo(repo)
                .iter()
                .filter(|s| s.created_by == CreatedBy::Agent)
                .count();
            let key = repo_key(repo);
            let tabs = state
                .agent_tabs
                .iter()
                .filter(|sid| {
                    state
                        .of_session(sid)
                        .is_some_and(|o| repo_key(&o.repo_root) == key)
                })
                .cloned()
                .collect();
            (spaces, tabs)
        };
        let live = tabs
            .iter()
            .filter(|sid| self.deps.session(sid).is_some())
            .count();
        (spaces + live) as u32
    }

    fn ceiling(&self, repo: &EnvPath) -> u32 {
        self.deps
            .settings(repo)
            .max_agent_spaces
            .unwrap_or(DEFAULT_MAX_AGENT_SPACES)
    }

    /// The variables every tab of a Space gets: its name, and for a worktree a port of its own.
    pub fn env_for(&self, id: &str) -> Vec<(String, String)> {
        let Some(s) = self.get(id) else {
            return Vec::new();
        };
        let mut env = vec![("ARCTRI_SPACE".to_string(), s.name.clone())];
        if let (SpaceKind::Worktree, Some(slot)) = (s.kind, s.slot) {
            env.push(("ARCTRI_SPACE_SLOT".into(), slot.to_string()));
            env.push(("PORT".into(), (3000 + slot * 10).to_string()));
        }
        env
    }

    /// The Space a folder belongs to: the deepest one whose folder contains it.
    pub fn space_for_cwd(&self, cwd: &EnvPath) -> Option<Space> {
        let at = real(cwd);
        let mut best: Option<(usize, Space)> = None;
        for s in self.list() {
            if s.path.kind_name() != cwd.kind_name() || distro_of(&s.path) != distro_of(cwd) {
                continue;
            }
            let root = real(&s.path);
            let root = root.trim_end_matches(['\\', '/']);
            let sep = if root.contains('\\') && !root.contains('/') {
                '\\'
            } else {
                '/'
            };
            let inside = at == root || at.starts_with(&format!("{root}{sep}"));
            if inside && best.as_ref().is_none_or(|b| root.len() > b.0) {
                best = Some((root.len(), s));
            }
        }
        best.map(|b| b.1)
    }

    fn new_project(
        &self,
        repo_root: EnvPath,
        path: EnvPath,
        name: String,
        branch: String,
    ) -> Space {
        let project = Space {
            id: uuid(),
            kind: SpaceKind::Project,
            repo_root,
            name,
            branch,
            base_branch: String::new(),
            path,
            parent_id: None,
            created_by: CreatedBy::User,
            creator_session_id: None,
            agent_id: None,
            session_ids: Vec::new(),
            state: SpaceState::Ready,
            error: None,
            slot: None,
            custom_name: false,
            created_at: now_ms(),
        };
        self.put(project.clone());
        project
    }

    /// The project for a folder: it is added the first time a tab shows up in it.
    pub fn ensure_project(&self, cwd: &EnvPath) -> Outcome<Space> {
        let _changing = self.changing();
        self.ensure_project_locked(cwd)
    }

    fn ensure_project_locked(&self, cwd: &EnvPath) -> Outcome<Space> {
        if let Some(known) = self.space_for_cwd(cwd) {
            return Ok(known);
        }
        // a tab can outlive its folder (a deleted worktree): that must not leave a workspace behind
        if matches!(cwd, EnvPath::Local { .. }) && !Path::new(cwd.path()).is_dir() {
            return Err("That folder no longer exists.".into());
        }
        let env = env_ref_of(cwd);
        let here = resolve_repo(&env, cwd.path());
        let root = here.as_ref().map_or(cwd.path(), |h| h.root.as_str());
        let root_path = env_path_of(&env, root);
        if let Some(again) = self.space_for_cwd(&root_path) {
            return Ok(again);
        }
        let branch = here
            .as_ref()
            .and_then(|_| wt::current_branch(&env, root))
            .unwrap_or_default();
        let name = folder_name(root).to_string();
        Ok(self.new_project(root_path.clone(), root_path, name, branch))
    }

    /// Always a new workspace at this folder, even when one is there already.
    pub fn add_workspace(&self, cwd: &EnvPath) -> Outcome<Space> {
        let _changing = self.changing();
        let env = env_ref_of(cwd);
        let here = resolve_repo(&env, cwd.path());
        let root = here.as_ref().map_or(cwd.path(), |h| h.root.as_str());
        let root_path = env_path_of(&env, root);
        let at = real(&root_path);
        let same: Vec<Space> = self
            .list()
            .into_iter()
            .filter(|s| s.kind == SpaceKind::Project && real(&s.path) == at)
            .collect();
        let base = same
            .first()
            .map_or_else(|| folder_name(root).to_string(), |s| s.name.clone());
        let name = dup_name(&base, &same.iter().map(|s| s.name.clone()).collect());
        let branch = here
            .as_ref()
            .and_then(|_| wt::current_branch(&env, root))
            .unwrap_or_default();
        let repo_root = same
            .first()
            .map_or_else(|| root_path.clone(), |s| s.repo_root.clone());
        Ok(self.new_project(repo_root, root_path, name, branch))
    }

    /// The workspace of this folder (of its repository), the oldest when there are several; else a new one. A
    /// workspace of a folder further out does not count.
    pub fn open_workspace(&self, cwd: &EnvPath) -> Outcome<Space> {
        let found = {
            let env = env_ref_of(cwd);
            let here = resolve_repo(&env, cwd.path());
            let root = here.as_ref().map_or(cwd.path(), |h| h.root.as_str());
            let at = env_path_of(&env, root);
            let place = real(&at);
            self.list()
                .into_iter()
                .filter(|s| {
                    s.path.kind_name() == at.kind_name()
                        && distro_of(&s.path) == distro_of(&at)
                        && real(&s.path) == place
                })
                .min_by_key(|s| (s.kind != SpaceKind::Project, s.created_at))
        };
        match found {
            Some(space) => Ok(space),
            None => self.add_workspace(cwd),
        }
    }

    /// The same folder again, as another workspace.
    pub fn duplicate(&self, id: &str) -> Outcome<Space> {
        match self.get(id) {
            Some(s) if s.kind == SpaceKind::Project => self.add_workspace(&s.path),
            _ => Err("Only a project can be duplicated.".into()),
        }
    }

    pub fn create(&self, a: CreateArgs) -> Outcome<Space> {
        let _changing = self.changing();
        let from = a.from_space_id.as_deref().and_then(|id| self.get(id));
        if a.from_space_id.is_some() && from.is_none() {
            return Err("No such Space.".into());
        }
        let cwd = from
            .as_ref()
            .map(|f| f.path.clone())
            .or_else(|| a.cwd.clone())
            .ok_or("Missing folder.")?;
        let env = env_ref_of(&cwd);
        let caller_space = a.caller.as_deref().and_then(|c| self.space_of_session(c));
        let from_agent = a.caller.is_some();
        if caller_space
            .as_ref()
            .is_some_and(|s| s.created_by == CreatedBy::Agent)
        {
            return Err("A Space made by an agent cannot create Spaces of its own.".into());
        }
        // a tab inside a Space's worktree belongs to that Space's repository
        let here = resolve_repo(&env, cwd.path()).ok_or("Not inside a git repository.")?;
        let parent = from
            .or_else(|| caller_space.clone())
            .or_else(|| self.space_for_cwd(&cwd));
        let repo_root = parent
            .as_ref()
            .map_or_else(|| env_path_of(&env, &here.root), |p| p.repo_root.clone());

        let max = self.ceiling(&repo_root);
        let live = self.agent_load(&repo_root);
        if from_agent && live >= max {
            return Err(format!("Limit reached: {live} of {max} agent Spaces are open in this repository. Merge or delete one first."));
        }

        let base = a
            .base_branch
            .clone()
            .or_else(|| match &parent {
                Some(p) if p.kind == SpaceKind::Worktree => Some(p.branch.clone()),
                _ => wt::current_branch(&env, cwd.path()),
            })
            .filter(|b| !b.is_empty())
            .ok_or("Cannot tell which branch to start from (detached HEAD). Pass a base branch.")?;

        let taken: HashSet<String> = self
            .lock()
            .in_repo(&repo_root)
            .iter()
            .map(|s| s.name.clone())
            .collect();
        if a.branch.as_deref().is_some_and(|b| !valid_branch_name(b)) {
            return Err("That is not a valid branch name.".into());
        }
        let wanted = a
            .name
            .clone()
            .or_else(|| a.branch.as_ref().map(|b| b.replace('/', "-")));
        let name = unique_name(wanted.as_deref(), &taken);
        let folder = wt::worktree_path_for(repo_root.path(), &name);
        let branch = a.branch.clone().unwrap_or_else(|| branch_for(&name));
        let existing = a
            .branch
            .as_deref()
            .is_some_and(|b| wt::branch_exists(&env, repo_root.path(), b));
        wt::add_worktree(&env, repo_root.path(), &folder, &branch, &base, existing)?;

        let space = Space {
            id: uuid(),
            kind: SpaceKind::Worktree,
            slot: Some(self.free_slot(&repo_root)),
            repo_root,
            name: name.clone(),
            branch,
            base_branch: base,
            path: env_path_of(&env, &folder),
            parent_id: parent.map(|p| p.id),
            created_by: if from_agent {
                CreatedBy::Agent
            } else {
                CreatedBy::User
            },
            creator_session_id: a.caller.clone().filter(|_| caller_space.is_none()),
            agent_id: Some(a.agent_id.unwrap_or_else(|| self.last_agent())),
            session_ids: Vec::new(),
            state: SpaceState::Creating,
            error: None,
            custom_name: false,
            created_at: now_ms(),
        };
        self.put(space.clone());
        if from_agent {
            self.deps.notify(&format!(
                "An agent opened Space \"{name}\" ({}/{max})",
                live + 1
            ));
        }
        self.copy_files(&space);
        if a.shell {
            self.launch_shell(&space)
        } else {
            self.launch_agent(&space, a.prompt.as_deref(), false, true)
        }
    }

    fn last_agent(&self) -> AgentId {
        self.deps
            .sessions()
            .iter()
            .rev()
            .filter(|i| i.kind == SessionKind::Agent)
            .find_map(|i| i.agent_id)
            .unwrap_or(AgentId::ClaudeCode)
    }

    fn failed(&self, id: &str, message: &str) -> Outcome<Space> {
        self.update(id, |s| {
            s.state = SpaceState::Failed;
            s.error = Some(message.into());
        });
        Err(message.into())
    }

    fn spec(&self, space: &Space, profile: String, title: String) -> SessionSpec {
        SessionSpec {
            profile_id: profile,
            kind: SessionKind::Shell,
            cwd: Some(space.path.clone()),
            agent: None,
            presentation: None,
            title: Some(title),
            space_id: Some(space.id.clone()),
            placement: None,
            cols: 120,
            rows: 30,
        }
    }

    fn add_tab(&self, space: &Space, tab: &str) -> Space {
        let tab = tab.to_string();
        self.update(&space.id, |s| {
            s.session_ids.push(tab);
            s.state = SpaceState::Ready;
            s.error = None;
        })
        .unwrap_or_else(|| space.clone())
    }

    /// The agent, with the first prompt or resuming, and the setup command in a shell of its own.
    fn launch_agent(
        &self,
        space: &Space,
        prompt: Option<&str>,
        resume: bool,
        setup: bool,
    ) -> Outcome<Space> {
        let env = env_ref_of(&space.path);
        let Some(profile) = self.deps.profile_for(&env, true) else {
            return self.failed(&space.id, "No profile for this environment.");
        };
        let mut spec = self.spec(space, profile, space.name.clone());
        spec.kind = SessionKind::Agent;
        spec.agent = Some(AgentSpec {
            adapter_id: space.agent_id.unwrap_or_else(|| self.last_agent()),
            options: LaunchOptions {
                resume: resume.then(|| "last".into()),
                ..Default::default()
            },
        });
        let info = match self.deps.create(spec) {
            Ok(i) => i,
            Err(e) => return self.failed(&space.id, &e),
        };
        let space = self.add_tab(space, &info.id);
        if let Some(prompt) = prompt.filter(|p| !p.trim().is_empty()) {
            self.send_to_session(&info.id, prompt);
        }
        if setup {
            if let Err(e) = self.run_setup(&space) {
                return self.failed(&space.id, &e);
            }
        }
        Ok(self.get(&space.id).unwrap_or(space))
    }

    /// The rail's "new": a plain terminal in the worktree. The setup command, if any, is typed into it.
    fn launch_shell(&self, space: &Space) -> Outcome<Space> {
        let env = env_ref_of(&space.path);
        let Some(profile) = self.deps.profile_for(&env, false) else {
            return self.failed(&space.id, "No profile for this environment.");
        };
        let mut spec = self.spec(space, profile, space.name.clone());
        spec.presentation = Some(Presentation::Blocks);
        let info = match self.deps.create(spec) {
            Ok(i) => i,
            Err(e) => return self.failed(&space.id, &e),
        };
        let ready = self.add_tab(space, &info.id);
        if let Some(cmd) = self.setup_command(&ready) {
            self.type_later(info.id, cmd);
        }
        Ok(ready)
    }

    fn setup_command(&self, space: &Space) -> Option<String> {
        self.deps
            .settings(&space.repo_root)
            .setup_command
            .map(|c| c.trim().to_string())
            .filter(|c| !c.is_empty())
    }

    /// The shell needs a moment before it takes input.
    fn type_later(&self, session: String, command: String) {
        let key = format!("setup:{session}");
        self.later(key, self.waits.setup, move |s| {
            s.deps.write(&session, &format!("{command}\r"));
        });
    }

    fn run_setup(&self, space: &Space) -> Result<(), String> {
        let env = env_ref_of(&space.path);
        let (Some(cmd), Some(profile)) = (
            self.setup_command(space),
            self.deps.profile_for(&env, false),
        ) else {
            return Ok(());
        };
        let info = self
            .deps
            .create(self.spec(space, profile, format!("{} setup", space.name)))?;
        let tab = info.id.clone();
        self.update(&space.id, |s| s.session_ids.push(tab));
        self.type_later(info.id, cmd);
        Ok(())
    }

    fn copy_files(&self, space: &Space) {
        // a WSL share is slow and the setup command can do it inside the distribution
        if matches!(space.repo_root, EnvPath::Wsl { .. }) {
            return;
        }
        let globs = self
            .deps
            .settings(&space.repo_root)
            .copy_globs
            .unwrap_or_default();
        for g in globs {
            // plain relative paths only
            let drive = g.len() > 1 && g.as_bytes()[1] == b':';
            if g.contains("..")
                || g.starts_with(['/', '\\'])
                || drive
                || g.contains(['*', '?', '[', ']', '{', '}'])
            {
                continue;
            }
            let from = Path::new(space.repo_root.path()).join(&g);
            let to = Path::new(space.path.path()).join(&g);
            if from.exists() && !to.exists() {
                // a file that cannot be copied is not worth failing the Space
                let _ = copy_all(&from, &to);
            }
        }
    }

    /// Types a message into the Space's agent when it is waiting; otherwise keeps it until it is.
    pub fn send(&self, id: &str, text: &str) -> Outcome<bool> {
        if self.get(id).is_none() {
            return Err("No such Space.".into());
        }
        let sid = self
            .agent_session(id)
            .ok_or("There is no agent in this Space.")?;
        Ok(self.send_to_session(&sid, text))
    }

    /// Queues a message for one agent tab; true when it has to wait.
    fn send_to_session(&self, sid: &str, text: &str) -> bool {
        {
            let mut state = self.lock();
            state
                .queue
                .entry(sid.into())
                .or_default()
                .push_back(text.into());
            state.awaiting_start.insert(sid.into());
        }
        let delivered = self.flush(sid, false);
        let key = format!("fallback:{sid}");
        if !delivered && !self.timers.is_set(&key) {
            // an agent without hooks never reports a state: after a while the message goes in anyway
            let sid = sid.to_string();
            self.later(key, self.waits.fallback, move |s| {
                if s.deps.status_of(&sid).is_none() {
                    s.flush(&sid, true);
                }
            });
        }
        !delivered
    }

    /// The agent of a Space: an agent tab, or a shell where `claude` / `codex` was typed.
    pub fn agent_session(&self, id: &str) -> Option<String> {
        self.get(id)?.session_ids.into_iter().find(|sid| {
            self.deps
                .session(sid)
                .is_some_and(|i| runs_agent(&i) && !ended(&i))
        })
    }

    /// Called on every agent status change; delivers a waiting message when its agent has stopped.
    pub fn on_status(&self, sid: &str) {
        let status = self.deps.status_of(sid);
        match status {
            Some(AgentState::Working | AgentState::Starting) => {
                let own = {
                    let mut state = self.lock();
                    state.awaiting_start.remove(sid);
                    let own = state.of_session(sid).map(|s| s.id.clone());
                    if let Some(id) = &own {
                        state.auto_merging.remove(id);
                        state.auto_merge_tried.remove(id);
                    }
                    own
                };
                if let Some(id) = own {
                    self.timers.cancel(&format!("auto:{id}"));
                }
            }
            Some(AgentState::Finished) if !self.lock().awaiting_start.contains(sid) => {
                self.schedule_auto_merge(sid);
            }
            _ => {}
        }
        self.flush(sid, false);
        self.check_waiters(sid);
    }

    fn flush(&self, sid: &str, force: bool) -> bool {
        if !force && !self.deps.status_of(sid).is_some_and(idle) {
            return false;
        }
        let text = {
            let mut state = self.lock();
            let Some(q) = state.queue.get_mut(sid) else {
                return false;
            };
            let Some(text) = q.pop_front() else {
                return false;
            };
            if q.is_empty() {
                state.queue.remove(sid);
            }
            text
        };
        self.deps.write(
            sid,
            &format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', "")),
        );
        let id = sid.to_string();
        let n = self.next();
        self.later(format!("enter:{n}"), self.waits.enter, move |s| {
            s.deps.write(&id, "\r");
        });
        // a prompt that never makes the agent work must not hold a waiter forever
        let id = sid.to_string();
        self.later(format!("start:{n}"), self.waits.start, move |s| {
            s.lock().awaiting_start.remove(&id);
            s.check_waiters(&id);
        });
        true
    }

    /// Another agent in a pane beside the caller (the same Space and folder) with a task.
    pub fn open_agent_here(
        &self,
        caller: &str,
        cwd: Option<&EnvPath>,
        prompt: &str,
        agent_id: Option<AgentId>,
        down: bool,
    ) -> Outcome<(Space, String)> {
        let _changing = self.changing();
        if self.lock().spawned_by.contains_key(caller) {
            return Err(
                "An agent that was started by another agent cannot start agents of its own.".into(),
            );
        }
        let space = self
            .space_of_session(caller)
            .or_else(|| cwd.and_then(|c| self.ensure_project_locked(c).ok()))
            .ok_or("Cannot tell which project you are in.")?;
        let max = self.ceiling(&space.repo_root);
        let load = self.agent_load(&space.repo_root);
        if load >= max {
            return Err(format!("Limit reached: {load} of {max} agent Spaces and agent tabs are open in this repository. Merge or delete one first."));
        }
        let profile = self
            .deps
            .profile_for(&env_ref_of(&space.path), true)
            .ok_or("No profile for this environment.")?;
        let mut spec = self.spec(&space, profile, space.name.clone());
        spec.kind = SessionKind::Agent;
        spec.placement = Some(Placement {
            beside: caller.into(),
            edge: if down { Edge::Bottom } else { Edge::Right },
        });
        spec.agent = Some(AgentSpec {
            adapter_id: agent_id.unwrap_or_else(|| self.last_agent()),
            options: LaunchOptions::default(),
        });
        let info = self.deps.create(spec)?;
        {
            let mut state = self.lock();
            state.agent_tabs.insert(info.id.clone());
            state.spawned_by.insert(info.id.clone(), caller.into());
        }
        let tab = info.id.clone();
        let space = self
            .update(&space.id, |s| s.session_ids.push(tab))
            .unwrap_or(space);
        self.send_to_session(&info.id, prompt);
        self.deps.notify(&format!(
            "An agent started another agent in \"{}\"",
            space.name
        ));
        Ok((self.get(&space.id).unwrap_or(space), info.id))
    }

    fn is_agent_tab(&self, sid: &str) -> bool {
        self.deps.session(sid).is_some_and(|i| runs_agent(&i))
    }

    /// The agents in the Space of the caller (its own tab included), with their state.
    pub fn list_agents(&self, caller: &str) -> Vec<Value> {
        let Some(space) = self.space_of_session(caller) else {
            return Vec::new();
        };
        space
            .session_ids
            .iter()
            .filter_map(|sid| {
                let i = self.deps.session(sid).filter(runs_agent)?;
                let agent = i
                    .agent_id
                    .or_else(|| i.running_agent.as_ref().map(|r| r.agent_id))
                    .unwrap_or(AgentId::ClaudeCode);
                let state = if ended(&i) {
                    "exited".to_string()
                } else {
                    self.deps
                        .status_of(sid)
                        .map_or_else(|| "unknown".into(), state_word)
                };
                let mine = self.lock().spawned_by.get(sid).map(String::as_str) == Some(caller);
                Some(
                    json!({ "id": sid, "agent": agent, "state": state, "title": i.title,
                    "mine": mine, "you": sid == caller }),
                )
            })
            .collect()
    }

    fn same_space(&self, a: &str, b: &str) -> bool {
        let state = self.lock();
        match (state.of_session(a), state.of_session(b)) {
            (Some(x), Some(y)) => x.id == y.id,
            _ => false,
        }
    }

    /// What an agent in the same Space shows on its screen.
    pub fn read_agent(&self, caller: &str, sid: &str, lines: u32) -> Outcome<String> {
        if !self.is_agent_tab(sid) || !self.same_space(caller, sid) {
            return Err("No such agent in this workspace.".into());
        }
        self.deps
            .screen_of(sid, lines)
            .ok_or_else(|| "The screen of that agent is not available.".into())
    }

    fn spawned(&self, caller: &str, sid: &str) -> bool {
        self.lock().spawned_by.get(sid).map(String::as_str) == Some(caller)
    }

    /// Sends more work to an agent the caller started; true when it has to wait.
    pub fn send_to_agent(&self, caller: &str, sid: &str, text: &str) -> Outcome<bool> {
        if !self.spawned(caller, sid) {
            return Err("Only the agent that started an agent can send to it.".into());
        }
        Ok(self.send_to_session(sid, text))
    }

    /// Closes the pane of an agent the caller started.
    pub fn close_agent(&self, caller: &str, sid: &str) -> Outcome<()> {
        if !self.spawned(caller, sid) {
            return Err("Only the agent that started an agent can close it.".into());
        }
        self.deps.close(sid);
        Ok(())
    }

    /// The state that ends a wait, or nothing while the agent is still busy.
    fn wait_outcome(&self, sid: &str, until: WaitUntil) -> Option<String> {
        if self.deps.session(sid).is_none_or(|i| ended(&i)) {
            return Some("exited".into());
        }
        {
            let state = self.lock();
            if state.queue.contains_key(sid) || state.awaiting_start.contains(sid) {
                return None;
            }
        }
        self.deps
            .status_of(sid)
            .filter(|&s| until.matches(s))
            .map(state_word)
    }

    /// Returns when the agent stops (or is blocked, or is done), when it ends, or after the timeout.
    pub fn wait_agent(
        &self,
        caller: &str,
        sid: &str,
        until: WaitUntil,
        timeout: Duration,
    ) -> Outcome<WaitResult> {
        if !self.is_agent_tab(sid) || !self.same_space(caller, sid) {
            return Err("No such agent in this workspace.".into());
        }
        let (answer, rx) = channel();
        let key = self.next();
        self.lock().waiters.push(Waiter {
            key,
            session: sid.into(),
            until,
            answer,
        });
        // registered first, so a change between the look and the wait is not lost
        if let Some(state) = self.wait_outcome(sid, until) {
            self.lock().waiters.retain(|w| w.key != key);
            return Ok(WaitResult {
                state,
                timed_out: false,
            });
        }
        let timeout = timeout.clamp(Duration::from_secs(1), Duration::from_secs(600));
        let result = rx.recv_timeout(timeout).unwrap_or_else(|_| {
            self.lock().waiters.retain(|w| w.key != key);
            WaitResult {
                state: self
                    .deps
                    .status_of(sid)
                    .map_or_else(|| "unknown".into(), state_word),
                timed_out: true,
            }
        });
        Ok(result)
    }

    fn check_waiters(&self, sid: &str) {
        let waiting: Vec<(u64, WaitUntil)> = self
            .lock()
            .waiters
            .iter()
            .filter(|w| w.session == sid)
            .map(|w| (w.key, w.until))
            .collect();
        for (key, until) in waiting {
            let Some(state) = self.wait_outcome(sid, until) else {
                continue;
            };
            let mut s = self.lock();
            if let Some(at) = s.waiters.iter().position(|w| w.key == key) {
                let w = s.waiters.remove(at);
                let _ = w.answer.send(WaitResult {
                    state,
                    timed_out: false,
                });
            }
        }
    }

    /// Merges a worktree without an agent: commits what is not committed, brings the base in, merges into the
    /// base and removes the worktree. Touches nothing when the base has uncommitted work.
    fn quick_merge(&self, id: &str) -> Result<(), MergeError> {
        let s = self
            .get(id)
            .filter(|s| s.kind == SpaceKind::Worktree)
            .ok_or_else(|| refused("git", "No such Space."))?;
        let env = env_ref_of(&s.path);
        let base = self.base_checkout(&env, &s)?;
        if wt::is_dirty(&env, &base) {
            return Err(refused("dirty-base", format!("{} has changes that are not committed. Commit or stash them, then merge again.", s.base_branch)));
        }
        let save = format!("Save the work of {}", s.name);
        wt::commit_all(&env, s.path.path(), &save).map_err(|e| refused("git", e))?;
        wt::merge_base_into(&env, s.path.path(), &s.base_branch)?;
        let message = format!("Merge {}", s.branch);
        wt::merge_into(&env, s.path.path(), &base, &s.branch, &message)?;
        self.remove_locked(id, true, None).map_err(|e| {
            refused(
                "git",
                format!("Merged, but the worktree could not be removed: {e}"),
            )
        })
    }

    fn base_checkout(&self, env: &EnvRef, s: &Space) -> Result<String, MergeError> {
        wt::worktree_of_branch(env, s.repo_root.path(), &s.base_branch).ok_or_else(|| {
            refused(
                "git",
                format!(
                    "Branch {} is not checked out anywhere, so it cannot be merged into.",
                    s.base_branch
                ),
            )
        })
    }

    /// "Merge" on a row: done here at once. Only a conflict needs a mind, so then the Space's own agent is asked;
    /// with no agent running, one is started. Answers `(opened, queued, merged)`.
    pub fn request_merge(&self, id: &str) -> Outcome<(bool, bool, bool)> {
        let _changing = self.changing();
        let s = self
            .get(id)
            .filter(|s| s.kind == SpaceKind::Worktree)
            .ok_or("No such Space.")?;
        let Err(e) = self.quick_merge(id) else {
            return Ok((false, false, true));
        };
        if e.reason != "conflict" {
            return Err(e.message);
        }
        let prompt = merge_prompt(&s);
        if let Some(sid) = self.agent_session(id) {
            return Ok((false, self.send_to_session(&sid, &prompt), false));
        }
        self.launch_agent(&s, Some(&prompt), false, false)?;
        Ok((true, true, false))
    }

    /// A worktree an agent opened, whose agent has stopped: merge it after a short wait.
    fn schedule_auto_merge(&self, sid: &str) {
        let Some(s) = self.space_of_session(sid) else {
            return;
        };
        if s.kind != SpaceKind::Worktree
            || s.state != SpaceState::Ready
            || s.created_by != CreatedBy::Agent
            || !self.deps.auto_merge()
        {
            return;
        }
        {
            let mut state = self.lock();
            if state.auto_merge_tried.contains(&s.id) || !state.auto_merging.insert(s.id.clone()) {
                return;
            }
        }
        let (id, sid) = (s.id.clone(), sid.to_string());
        self.later(format!("auto:{id}"), self.waits.auto_merge, move |svc| {
            svc.lock().auto_merging.remove(&id);
            svc.auto_merge(&id, &sid);
        });
    }

    fn auto_merge(&self, id: &str, sid: &str) {
        let _changing = self.changing();
        let Some(s) = self.get(id) else { return };
        if self.deps.status_of(sid) != Some(AgentState::Finished) || !self.deps.auto_merge() {
            return;
        }
        let env = env_ref_of(&s.path);
        // nothing done in it: an empty worktree is not "finished work", leave it for the person
        if !wt::is_dirty(&env, s.path.path())
            && wt::ahead_count(&env, s.path.path(), &s.base_branch, &s.branch) == 0
        {
            return;
        }
        if let Err(e) = self.quick_merge(id) {
            self.lock().auto_merge_tried.insert(id.into());
            self.deps.notify(&format!(
                "{}: could not merge by itself. {}",
                s.name, e.message
            ));
            self.deps
                .alert(sid, &format!("{}: not merged", s.name), &e.message);
            return;
        }
        self.deps.notify(&format!(
            "{}: merged into {} and removed.",
            s.name, s.base_branch
        ));
        if let Some(creator) = &s.creator_session_id {
            let text = format!("The Space \"{}\" finished: its work was merged into {} and the Space was removed. Nothing more to merge.", s.name, s.base_branch);
            self.send_to_session(creator, &text);
        }
    }

    /// Only the name shown in the rail changes: the branch and the folder keep theirs.
    pub fn rename(&self, id: &str, name: &str) -> Outcome<Space> {
        let clean: String = name.trim().chars().take(60).collect();
        if clean.is_empty() {
            return Err("No such Space.".into());
        }
        self.update(id, |s| {
            s.name = clean;
            s.custom_name = true;
        })
        .ok_or_else(|| "No such Space.".into())
    }

    /// A tab opened by the page belongs to the Space the person was in.
    pub fn assign_session(&self, sid: &str, space: &str) {
        if self
            .get(space)
            .is_some_and(|s| !s.session_ids.iter().any(|x| x == sid))
        {
            let sid = sid.to_string();
            self.update(space, |s| s.session_ids.push(sid));
        }
    }

    /// Takes a workspace off the rail and closes its tabs. The files (and a worktree's branch) stay.
    pub fn close_space(&self, id: &str) -> Outcome<()> {
        let _changing = self.changing();
        let s = self.get(id).ok_or("No such workspace.")?;
        if self
            .list()
            .iter()
            .any(|x| x.parent_id.as_deref() == Some(id))
        {
            return Err("Close the worktrees opened from it first.".into());
        }
        for sid in &s.session_ids {
            self.deps.close(sid);
        }
        self.drop_space(id);
        self.deps.emit(&self.list());
        Ok(())
    }

    /// The checkouts of the repository a workspace belongs to, and which of them already are workspaces.
    pub fn list_checkouts(&self, id: &str) -> Outcome<Vec<Value>> {
        let s = self.get(id).ok_or("No such workspace.")?;
        let env = env_ref_of(&s.repo_root);
        let known: Vec<(String, String)> = self
            .lock()
            .in_repo(&s.repo_root)
            .iter()
            .map(|x| (real(&x.path), x.id.clone()))
            .collect();
        Ok(wt::list_worktrees(&env, s.repo_root.path())
            .into_iter()
            .map(|c| {
                let at = real(&env_path_of(&env, &c.path));
                let mine = known.iter().find(|(p, _)| *p == at);
                let mut out =
                    json!({ "path": c.path, "isMain": c.is_main, "open": mine.is_some() });
                if let Some(b) = c.branch {
                    out["branch"] = b.into();
                }
                if let Some((_, id)) = mine {
                    out["spaceId"] = id.clone().into();
                }
                out
            })
            .collect())
    }

    /// Makes a checkout that already exists a workspace (nothing is created in git).
    pub fn open_checkout(&self, id: &str, path: &str) -> Outcome<Space> {
        let _changing = self.changing();
        let s = self.get(id).ok_or("No such workspace.")?;
        let env = env_ref_of(&s.repo_root);
        let wanted = real(&env_path_of(&env, path));
        let c = wt::list_worktrees(&env, s.repo_root.path())
            .into_iter()
            .find(|c| real(&env_path_of(&env, &c.path)) == wanted)
            .ok_or("That checkout is not part of this repository.")?;
        let there = env_path_of(&env, &c.path);
        let at = real(&there);
        let in_repo: Vec<Space> = self
            .lock()
            .in_repo(&s.repo_root)
            .into_iter()
            .cloned()
            .collect();
        if let Some(have) = in_repo.iter().find(|x| real(&x.path) == at) {
            return Ok(have.clone());
        }
        if c.is_main {
            return self.ensure_project_locked(&there);
        }
        let project = in_repo.iter().find(|x| x.kind == SpaceKind::Project);
        let base = match project {
            Some(p) => wt::current_branch(&env, p.path.path()).unwrap_or_else(|| p.branch.clone()),
            None => wt::current_branch(&env, s.repo_root.path()).unwrap_or_default(),
        };
        let taken = in_repo.iter().map(|x| x.name.clone()).collect();
        let name = unique_name(Some(folder_name(&c.path)), &taken);
        let space = Space {
            id: uuid(),
            kind: SpaceKind::Worktree,
            slot: Some(self.free_slot(&s.repo_root)),
            repo_root: s.repo_root.clone(),
            name,
            branch: c.branch.unwrap_or_default(),
            base_branch: base,
            path: there,
            parent_id: project.map(|p| p.id.clone()),
            created_by: CreatedBy::User,
            creator_session_id: None,
            agent_id: Some(self.last_agent()),
            session_ids: Vec::new(),
            state: SpaceState::Creating,
            error: None,
            custom_name: false,
            created_at: now_ms(),
        };
        self.put(space.clone());
        self.launch_shell(&space)
    }

    fn worktree(&self, id: &str) -> Outcome<Space> {
        self.get(id)
            .filter(|s| s.kind == SpaceKind::Worktree)
            .ok_or_else(|| "No such Space.".into())
    }

    /// Pushes the Space's branch and opens a pull request with `gh`, returning its address.
    pub fn open_pr(&self, id: &str) -> Outcome<String> {
        let s = self.worktree(id)?;
        let env = env_ref_of(&s.path);
        if wt::is_dirty(&env, s.path.path()) {
            return Err("The Space has uncommitted changes. Commit them first.".into());
        }
        let options = Options {
            timeout: Some(Duration::from_secs(180)),
            ..Default::default()
        };
        let args = ["push", "-u", "origin", &s.branch];
        let push = git::run(&env, s.path.path(), &args, options);
        if push.code != 0 {
            return Err(git::error_text(&push));
        }
        let args = [
            "pr",
            "create",
            "--fill",
            "--base",
            &s.base_branch,
            "--head",
            &s.branch,
        ];
        let out = self.deps.run_gh(&env, s.path.path(), &args)?;
        Ok(out.trim().lines().last().unwrap_or("").to_string())
    }

    pub fn diff(&self, id: &str) -> Outcome<wt::DiffSummary> {
        let s = self.worktree(id)?;
        let env = env_ref_of(&s.path);
        Ok(wt::diff_summary(
            &env,
            s.path.path(),
            &s.base_branch,
            &s.branch,
        ))
    }

    pub fn diff_text(&self, id: &str) -> Outcome<String> {
        let s = self.worktree(id)?;
        let env = env_ref_of(&s.path);
        Ok(wt::diff_text(
            &env,
            s.path.path(),
            &s.base_branch,
            &s.branch,
        ))
    }

    /// Merges a Space into its base and (unless the caller works in it) removes it at once.
    pub fn merge(&self, id: &str, caller: Option<&str>) -> Result<(), MergeError> {
        let _changing = self.changing();
        let s = self.worktree(id).map_err(|e| refused("git", e))?;
        // the agent working in a Space may merge its own work
        let itself = caller.is_some_and(|c| self.space_of_session(c).is_some_and(|o| o.id == s.id));
        if !itself && !self.can_manage(&s, caller) {
            return Err(refused(
                "git",
                "Only the agent that created a Space can merge it.",
            ));
        }
        let env = env_ref_of(&s.path);
        let base = self.base_checkout(&env, &s)?;
        let message = format!("Merge {}", s.branch);
        wt::merge_into(&env, s.path.path(), &base, &s.branch, &message)?;
        if itself {
            // the agent is still waiting for this answer; its tab is closed a moment later
            self.update(id, |s| s.state = SpaceState::Merged);
            let (id, name) = (s.id.clone(), s.name.clone());
            self.later(format!("remove:{id}"), self.waits.remove_own, move |svc| {
                if let Err(e) = svc.remove(&id, true, None) {
                    svc.deps
                        .notify(&format!("{name}: merged, but not removed: {e}"));
                }
            });
        } else {
            // the merge stands even when the folder cannot be removed
            let _ = self.remove_locked(id, true, None);
        }
        Ok(())
    }

    /// What would be lost by deleting the Space: `(uncommitted changes, unmerged commits)`.
    pub fn risk(&self, id: &str) -> Outcome<(bool, u32)> {
        let s = self.worktree(id)?;
        let env = env_ref_of(&s.path);
        Ok((
            wt::is_dirty(&env, s.path.path()),
            wt::ahead_count(&env, s.path.path(), &s.base_branch, &s.branch),
        ))
    }

    pub fn remove(&self, id: &str, force: bool, caller: Option<&str>) -> Outcome<()> {
        let _changing = self.changing();
        self.remove_locked(id, force, caller)
    }

    fn remove_locked(&self, id: &str, force: bool, caller: Option<&str>) -> Outcome<()> {
        let s = self.worktree(id)?;
        if !self.can_manage(&s, caller) {
            return Err("Only the agent that created a Space can delete it.".into());
        }
        if self
            .list()
            .iter()
            .any(|x| x.parent_id.as_deref() == Some(id))
        {
            return Err("This Space has child Spaces. Delete those first.".into());
        }
        let env = env_ref_of(&s.path);
        if !force {
            let (dirty, unmerged) = self.risk(id)?;
            if dirty || unmerged > 0 {
                let mut what = Vec::new();
                if dirty {
                    what.push("uncommitted changes".to_string());
                }
                if unmerged > 0 {
                    what.push(format!("{unmerged} unmerged commit(s)"));
                }
                return Err(format!(
                    "It has {}. Pass force to discard them.",
                    what.join(" and ")
                ));
            }
        }
        for sid in &s.session_ids {
            self.deps.close(sid);
        }
        wt::remove_worktree(&env, s.repo_root.path(), s.path.path(), &s.branch, true)?;
        {
            let mut state = self.lock();
            for sid in &s.session_ids {
                state.queue.remove(sid);
            }
        }
        self.drop_space(id);
        self.deps.emit(&self.list());
        Ok(())
    }

    /// A tab was closed.
    pub fn session_closed(&self, sid: &str) {
        let own = {
            let mut state = self.lock();
            state.queue.remove(sid);
            state.agent_tabs.remove(sid);
            state.spawned_by.remove(sid);
            state.awaiting_start.remove(sid);
            state.of_session(sid).map(|s| s.id.clone())
        };
        self.check_waiters(sid);
        if let Some(id) = own {
            self.update(&id, |s| s.session_ids.retain(|x| x != sid));
        }
    }

    /// After a restart: forget Spaces whose folder is gone and bring the others' agents back, resuming.
    /// `live` are the sessions still running, `saved` the Spaces the window has tabs saved for.
    pub fn restore(&self, live: &HashSet<String>, saved: &HashSet<String>) {
        let _changing = self.changing();
        for s in self.list() {
            if !matches!(s.path, EnvPath::Wsl { .. }) && !Path::new(s.path.path()).exists() {
                self.drop_space(&s.id);
                continue;
            }
            // one an agent opened gets its agent back, unless the background process kept it running
            if s.kind == SpaceKind::Worktree
                && s.created_by == CreatedBy::Agent
                && matches!(s.state, SpaceState::Ready | SpaceState::Creating)
                && !s.session_ids.iter().any(|id| live.contains(id))
            {
                let mut fresh = s.clone();
                fresh.session_ids.clear();
                self.put(fresh.clone());
                // where the window saved tabs it reopens them itself, agent included
                if !saved.contains(&s.id) {
                    // a failure is kept on the Space
                    let _ = self.launch_agent(&fresh, None, true, false);
                }
            }
        }
        self.deps.emit(&self.list());
    }
}

fn copy_all(from: &Path, to: &Path) -> std::io::Result<()> {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if from.is_dir() {
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            copy_all(&entry.path(), &to.join(entry.file_name()))?;
        }
    } else {
        std::fs::copy(from, to)?;
    }
    Ok(())
}

/// What the agent of a Space is told when its row's Merge is pressed.
pub fn merge_prompt(s: &Space) -> String {
    let base = &s.base_branch;
    [
        format!("Merge this task's work into `{base}` and finish. Do exactly this:"),
        "1. Commit everything that is not committed yet, with a clear message.".into(),
        format!("2. Run `git merge {base}` here to bring in the latest {base}. If there are conflicts, resolve them so both sides' intent is kept, then commit."),
        "3. Run the project's tests or checks if it has any, and fix what you broke.".into(),
        format!("4. Call the arctri MCP tool `space_merge` with no arguments. It merges this branch into {base} and removes this Space."),
        "If something is unclear or fails, stop and explain instead of guessing.".into(),
    ]
    .join("\n")
}

#[cfg(all(test, unix))]
#[path = "service_tests.rs"]
pub(crate) mod tests;
