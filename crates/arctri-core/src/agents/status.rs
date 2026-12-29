//! `status-service.ts`, `status/spool.ts`, `status/model-watch.ts` and `shared/agents/status-rules.ts`: the single
//! owner of agent status. With no trustworthy signal a tab's state is `unknown`: output is never interpreted.

use super::parse::{clean_model, parse_envelope, sent_at_ms, Confidence, Event, Source, State};
use super::team::{
    summarize, with_team, Member, SubagentEvent, TaskEvent, TeamMember, TeamSummary,
};
use crate::osc::{AgentReport, ReportedState};
use crate::timers::Timers;
use crate::types::AgentId;
use crate::util::now_ms;
use regex::Regex;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, Weak};
use std::time::Duration;

const NO_EVENTS: Duration = Duration::from_secs(20);
/// How long after an agent's own report the PostToolUse of the call that made it is still ignored.
const REPORT_HOLD_MS: i64 = 3000;
const IDLE_POLL: Duration = Duration::from_millis(1000);
const FAST_POLL: Duration = Duration::from_millis(250);
const MAX_PER_PASS: usize = 25;
/// A teammate that goes idle wakes its lead a moment later: the tab is not called finished in between.
const SETTLE: Duration = Duration::from_millis(3000);

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    #[serde(flatten)]
    pub event: Event,
    /// When the state last changed.
    pub since: i64,
    /// When the current turn began: it stays through approvals and questions inside the turn.
    pub turn_since: i64,
    /// The tab was not on screen when it got here, and nobody has looked at it since.
    pub unread: bool,
    /// The member of the team the state comes from (it is the one asking).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub member: Option<Member>,
    /// Decided with the team in view: its times are its own, not the last event's.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub from_team: bool,
}

/// Folds one event into the status of a tab. `None` when the event changes nothing.
pub fn reduce(prev: Option<&Status>, mut ev: Event, watching: bool) -> Option<Status> {
    // only a high-confidence structured source may claim an approval request
    if ev.state == State::NeedsApproval
        && (ev.confidence != Confidence::High || ev.source == Source::TerminalSignal)
    {
        ev.state = State::Unknown;
    }
    if let Some(p) = prev {
        if ev.timestamp < p.event.timestamp || p.event.state == State::Exited {
            return None;
        }
        // a weaker source never overrides a known state
        if ev.confidence < p.event.confidence
            && !matches!(p.event.state, State::Unknown | State::Starting)
        {
            return None;
        }
        // Antigravity says `idle` both at startup and after a turn: after work it means finished, unless /clear
        // dropped or changed the conversation
        if ev.source == Source::AntigravityTitle && ev.event() == "title:idle" {
            let reset = p.event.agent_session_id.is_some()
                && ev.agent_session_id != p.event.agent_session_id;
            let after_work = matches!(
                p.event.state,
                State::Working | State::NeedsApproval | State::Waiting | State::Finished
            );
            if !reset && after_work {
                ev.state = State::Finished;
            }
        }
    }
    let changed = prev.is_none_or(|p| p.event.state != ev.state);
    let exit_code = ev.detail.as_ref().and_then(|d| d.exit_code).unwrap_or(0);
    let attention = matches!(
        ev.state,
        State::NeedsApproval | State::Waiting | State::Finished
    ) || ev.source == Source::TerminalSignal
        || (ev.state == State::Exited && exit_code != 0);
    let unread = if attention && !watching {
        true
    } else {
        !changed && prev.is_some_and(|p| p.unread)
    };
    ev.model = ev
        .model
        .or_else(|| prev.and_then(|p| p.event.model.clone()));
    let since = match prev {
        Some(p) if !changed => p.since,
        _ => ev.timestamp,
    };
    let in_turn = |s| matches!(s, State::Working | State::NeedsApproval | State::Waiting);
    let turn_since = match prev {
        Some(p) if in_turn(p.event.state) && in_turn(ev.state) => p.turn_since,
        _ => since,
    };
    Some(Status {
        event: ev,
        since,
        turn_since,
        unread,
        member: None,
        from_team: false,
    })
}

/// Esc / Ctrl+C while it works or asks, or Enter in a finished Codex tab, make the status untrustworthy.
pub fn after_user_input(prev: &Status, now: i64, interrupt: bool) -> Option<Status> {
    let state = prev.event.state;
    let reason = if interrupt && matches!(state, State::NeedsApproval | State::Working) {
        "interrupted"
    } else if !interrupt && prev.event.agent_id == AgentId::Codex && state == State::Finished {
        "turn-unconfirmed"
    } else {
        return None;
    };
    let mut next = prev.clone();
    next.event.detail = None;
    next.event.state = State::Unknown;
    next.event.confidence = Confidence::Low;
    next.event.reason = Some(reason);
    next.event.timestamp = now;
    next.since = now;
    next.unread = false;
    Some(next)
}

/// What `/model` writes into the transcript the moment a model is picked.
pub fn last_set_model(text: &str) -> Option<&str> {
    static SET: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"Set model to `([^`\n]{1,80})`").unwrap());
    SET.captures_iter(text)
        .last()
        .map(|c| c.get(1).map_or("", |m| m.as_str()))
}

pub trait StatusDeps: Send + Sync {
    /// Only a tab that runs an agent may have its status changed by an event file.
    fn accepts_events(&self, session: &str) -> bool;
    /// Where a transcript the agent named can be read from here.
    fn transcript_file(&self, session: &str, agent_path: &str) -> Option<PathBuf>;
    /// What the agent is doing now, for the name of the tab.
    fn activity(&self, session: &str, activity: Option<&str>);
    fn topic(&self, session: &str, topic: Option<&str>);
    fn changed(&self, session: &str, status: Option<&Status>);
    /// A subagent or teammate of the agent in a tab did something.
    fn subagent(&self, _session: &str, _event: &SubagentEvent) {}
    fn task(&self, _session: &str, _task: &TaskEvent) {}
    /// The agent ended a turn and said which of its subagents still run.
    fn running(&self, _session: &str, _ids: &[String]) {}
    /// The person pressed Esc or Ctrl+C while a member was asking: the request is gone.
    fn interrupted(&self, _session: &str) {}
}

struct Spool {
    nonce: String,
    /// An agent runs in the tab: look more often, the file watcher is not reliable everywhere.
    fast: bool,
    last_sent: Option<f64>,
}

struct Transcript {
    file: PathBuf,
    offset: Option<u64>,
}

#[derive(Default)]
struct Inner {
    /// What each tab shows.
    status: HashMap<String, Status>,
    /// What the agent of each tab says about itself, before its team is taken into account.
    own: HashMap<String, Status>,
    teams: HashMap<String, TeamSummary>,
    /// The transcript the agent of each tab last named, as the agent sees it.
    agent_paths: HashMap<String, String>,
    spools: HashMap<String, Spool>,
    transcripts: HashMap<String, Transcript>,
    hook_tabs: HashSet<String>,
    no_hooks: HashMap<String, &'static str>,
    active: Option<String>,
    focused: bool,
}

impl Inner {
    fn watching(&self, id: &str) -> bool {
        self.focused && self.active.as_deref() == Some(id)
    }

    /// Puts the agent's own status and its team together and tells what the tab shows now, when that changed.
    fn publish(&mut self, id: &str, effects: &mut Vec<Effect>) {
        let Some(own) = self.own.get(id) else {
            return;
        };
        let prev = self.status.get(id);
        let mixed = with_team(own, self.teams.get(id), prev, self.watching(id), now_ms());
        let same = match (&mixed, prev) {
            (Some(n), Some(p)) => {
                n.event.state == p.event.state
                    && n.since == p.since
                    && n.unread == p.unread
                    && n.event.model == p.event.model
                    && n.event.message == p.event.message
            }
            _ => false,
        };
        if same {
            return;
        }
        let next = mixed.unwrap_or_else(|| own.clone());
        effects.push(Effect::Changed(id.into(), Some(Box::new(next.clone()))));
        self.status.insert(id.into(), next);
    }

    fn drop_team(&mut self, id: &str) {
        self.teams.remove(id);
        self.own.remove(id);
        self.agent_paths.remove(id);
    }
}

/// What a change tells the rest of the core, done after the lock is released, in order.
enum Effect {
    Activity(String, Option<String>),
    Topic(String, Option<String>),
    Changed(String, Option<Box<Status>>),
}

pub struct StatusService {
    /// Event files that were too large or not ours, for diagnostics.
    dropped: AtomicU64,
    deps: Box<dyn StatusDeps>,
    me: Weak<StatusService>,
    /// `<userData>/agent-events`
    root: PathBuf,
    state: Mutex<Inner>,
    /// Held while effects are delivered, so they arrive in the order the changes were made.
    order: Mutex<()>,
    timers: Timers,
}

impl StatusService {
    pub fn new(root: PathBuf, deps: Box<dyn StatusDeps>) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            deps,
            me: me.clone(),
            root,
            state: Mutex::new(Inner {
                focused: true,
                ..Default::default()
            }),
            order: Mutex::new(()),
            timers: Timers::new(),
            dropped: AtomicU64::new(0),
        })
    }

    pub fn spool_dir(&self, id: &str) -> PathBuf {
        self.root.join(id)
    }

    pub fn settings_path(&self, id: &str) -> PathBuf {
        self.root.join(format!("{id}.settings.json"))
    }

    pub fn agy_settings_path(&self, id: &str) -> PathBuf {
        self.root.join(format!("{id}.agy-settings.json"))
    }

    fn with<T>(&self, change: impl FnOnce(&mut Inner, &mut Vec<Effect>) -> T) -> T {
        let _order = self.order.lock().unwrap_or_else(|e| e.into_inner());
        let mut effects = Vec::new();
        let out = change(&mut self.state.lock().unwrap(), &mut effects);
        for effect in effects {
            match effect {
                Effect::Activity(id, a) => self.deps.activity(&id, a.as_deref()),
                Effect::Topic(id, t) => self.deps.topic(&id, t.as_deref()),
                Effect::Changed(id, s) => self.deps.changed(&id, s.as_deref()),
            }
        }
        out
    }

    fn later(
        &self,
        key: String,
        delay: Duration,
        job: impl FnOnce(&StatusService) + Send + 'static,
    ) {
        let me = self.me.clone();
        self.timers.set(key, delay, move || {
            if let Some(me) = me.upgrade() {
                job(&me);
            }
        });
    }

    /// Starts listening for the hook events of a tab; returns the directory the agent must write to.
    pub fn watch(&self, id: &str, nonce: &str) -> PathBuf {
        let dir = self.spool_dir(id);
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        let _ = builder.create(&dir);
        let spool = Spool {
            nonce: nonce.into(),
            fast: false,
            last_sent: None,
        };
        self.state.lock().unwrap().spools.insert(id.into(), spool);
        self.poll(id);
        dir
    }

    fn poll(&self, id: &str) {
        let delay = match self.state.lock().unwrap().spools.get(id) {
            Some(s) if s.fast => FAST_POLL,
            Some(_) => IDLE_POLL,
            None => return,
        };
        let id = id.to_string();
        self.later(format!("spool:{id}"), delay, move |s| {
            s.drain(&id, false);
            s.follow_transcript(&id);
            s.poll(&id);
        });
    }

    /// Reads each finished file of a tab once, checks the secret and the shape, and deletes it.
    pub fn drain(&self, id: &str, discard: bool) {
        let dir = self.spool_dir(id);
        let Some(nonce) = self
            .state
            .lock()
            .unwrap()
            .spools
            .get(id)
            .map(|s| s.nonce.clone())
        else {
            return;
        };
        let mut names: Vec<PathBuf> = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            .collect();
        names.sort();
        if !discard {
            names.truncate(MAX_PER_PASS);
        }
        for file in names {
            let small = std::fs::metadata(&file).is_ok_and(|m| m.len() <= 64 * 1024);
            let text = small.then(|| std::fs::read_to_string(&file).ok()).flatten();
            let _ = std::fs::remove_file(&file);
            let Some(text) = text.filter(|_| !discard) else {
                if !discard {
                    self.dropped.fetch_add(1, Ordering::Relaxed);
                }
                continue;
            };
            if let Some(ev) = parse_envelope(&text, &nonce, id, now_ms()) {
                self.apply(ev, sent_at_ms(&text));
            } else {
                self.dropped.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// A tab that starts an agent. With hooks it is `starting` until the first event, else `unknown` at once.
    pub fn begin(&self, id: &str, agent: AgentId, no_hooks: Option<&'static str>) {
        if let Some(spool) = self.state.lock().unwrap().spools.get_mut(id) {
            spool.fast = true;
            spool.last_sent = None;
        }
        self.poll(id);
        let (state, event) = match no_hooks {
            None => (State::Starting, "start"),
            Some(_) => (State::Unknown, "start-no-hooks"),
        };
        let mut ev = Event::new(id, agent, state, Source::Pty, now_ms(), event);
        ev.reason = no_hooks;
        self.apply(ev, None);
        let key = format!("start:{id}");
        self.timers.cancel(&key);
        if no_hooks.is_some() {
            return;
        }
        let id = id.to_string();
        self.later(key, NO_EVENTS, move |s| {
            let starting = s
                .state
                .lock()
                .unwrap()
                .status
                .get(&id)
                .is_some_and(|x| x.event.state == State::Starting);
            if starting {
                let mut ev = Event::new(
                    &id,
                    agent,
                    State::Unknown,
                    Source::Pty,
                    now_ms(),
                    "no-events",
                );
                ev.reason = Some("no-events");
                s.apply(ev, None);
            }
        });
    }

    pub fn apply(&self, mut ev: Event, sent_at: Option<f64>) {
        let id = ev.session_id.clone();
        if ev.source != Source::Pty && !self.deps.accepts_events(&id) {
            return;
        }
        if let Some(task) = ev.task.take() {
            self.deps.task(&id, &task);
        }
        if let Some(ids) = ev.running.take() {
            self.deps.running(&id, &ids);
        }
        if let Some(subagent) = ev.subagent.take() {
            self.deps.subagent(&id, &subagent);
            return;
        }
        if ev.event() == "TaskCreated" {
            return;
        }
        self.with(|state, effects| {
            let cur = state.own.get(&id);
            // a member's own request already shows what Claude notifies for, and a lead that sits idle while
            // its team works has not gone back to `ready`
            if ev.event() == "Notification"
                && state.teams.get(&id).is_some_and(|t| {
                    (ev.state == State::NeedsApproval && t.asking.is_some())
                        || (ev.state == State::Ready && t.busy)
                })
            {
                return;
            }
            // the PostToolUse of the very call that reported a state must not undo what the agent just said
            if cur.is_some_and(|c| {
                matches!(c.event.source, Source::Osc7501 | Source::McpReport)
                    && c.event.state != State::Working
                    && ev.event().starts_with("PostToolUse")
                    && ev.timestamp - c.event.timestamp < REPORT_HOLD_MS
            }) {
                return;
            }
            // the permission notification that follows a question is not an approval
            if ev.event() == "Notification"
                && ev.state == State::NeedsApproval
                && cur.is_some_and(|c| {
                    c.event.state == State::Waiting
                        && c.event.detail.as_ref().and_then(|d| d.tool.as_deref())
                            == Some("AskUserQuestion")
                })
            {
                return;
            }
            if let (Some(sent), Some(spool)) = (sent_at, state.spools.get_mut(&id)) {
                // one written before the newest one already seen is stale
                if spool.last_sent.is_some_and(|last| sent < last) {
                    return;
                }
                spool.last_sent = Some(sent);
            }
            if ev.source != Source::Pty {
                self.timers.cancel(&format!("start:{id}"));
            }
            if let Some(path) = ev.transcript_path.take() {
                state.agent_paths.insert(id.clone(), path.clone());
                if let Some(file) = self.deps.transcript_file(&id, &path) {
                    if state.transcripts.get(&id).is_none_or(|t| t.file != file) {
                        let t = Transcript { file, offset: None };
                        state.transcripts.insert(id.clone(), t);
                    }
                }
            }
            if let Some(topic) = ev.topic.take() {
                effects.push(Effect::Topic(id.clone(), topic));
            }
            if ev.state == State::Exited {
                state.transcripts.remove(&id);
            }
            let activity = ev.activity.take();
            let tool_done = matches!(ev.event(), "PostToolUse" | "PostToolUseFailure");
            let watching = state.watching(&id);
            let Some(next) = reduce(state.own.get(&id), ev, watching) else {
                return;
            };
            // a tool's label lasts as long as the call; after it the tab goes back to the session's name
            let busy = matches!(
                next.event.state,
                State::Working | State::NeedsApproval | State::Waiting
            );
            if busy && !tool_done {
                if let Some(a) = activity {
                    effects.push(Effect::Activity(id.clone(), Some(a)));
                }
            } else {
                effects.push(Effect::Activity(id.clone(), None));
            }
            state.own.insert(id.clone(), next);
            state.publish(&id, effects);
        });
    }

    /// The members of the team of the agent in a tab, as they are now.
    pub fn set_team(&self, id: &str, members: &[TeamMember]) {
        let next = summarize(members);
        let key = format!("settle:{id}");
        self.timers.cancel(&key);
        let was_busy = self
            .state
            .lock()
            .unwrap()
            .teams
            .get(id)
            .is_some_and(|t| t.busy);
        let now = if was_busy && !next.busy && next.asking.is_none() {
            let (id, quiet) = (id.to_string(), next);
            self.later(key, SETTLE, move |s| {
                s.with(|state, effects| {
                    state.teams.insert(id.clone(), quiet);
                    state.publish(&id, effects);
                });
            });
            TeamSummary {
                busy: true,
                asking: None,
            }
        } else {
            next
        };
        self.with(|state, effects| {
            state.teams.insert(id.into(), now);
            state.publish(id, effects);
        });
    }

    /// The transcript path the agent of a tab last named, as the agent sees it.
    pub fn transcript_path_of(&self, id: &str) -> Option<String> {
        self.state.lock().unwrap().agent_paths.get(id).cloned()
    }

    /// The transcript of a subagent or teammate, next to the transcript of the session (never a path the page gave).
    pub fn subagent_transcript_file(&self, id: &str, agent_id: &str) -> Option<PathBuf> {
        let path = self.transcript_path_of(id)?;
        let safe = (1..=100).contains(&agent_id.len())
            && agent_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
        if !safe {
            return None;
        }
        let base = path.strip_suffix(".jsonl").unwrap_or(&path);
        self.deps
            .transcript_file(id, &format!("{base}/subagents/agent-{agent_id}.jsonl"))
    }

    fn follow_transcript(&self, id: &str) {
        let Some((file, offset)) = self
            .state
            .lock()
            .unwrap()
            .transcripts
            .get(id)
            .map(|t| (t.file.clone(), t.offset))
        else {
            return;
        };
        let Ok(mut f) = std::fs::File::open(&file) else {
            return;
        };
        let Ok(size) = f.metadata().map(|m| m.len()) else {
            return;
        };
        let mut model = None;
        // the first look (or a replaced file) starts at the end: nothing before is news
        let next = match offset.filter(|&o| o <= size) {
            None => size,
            Some(at) if at < size => {
                let mut buf = Vec::new();
                if f.seek(std::io::SeekFrom::Start(at)).is_err()
                    || f.take(1024 * 1024).read_to_end(&mut buf).is_err()
                {
                    return;
                }
                model = last_set_model(&String::from_utf8_lossy(&buf)).and_then(clean_model);
                at + buf.len() as u64
            }
            Some(at) => at,
        };
        self.with(|state, effects| {
            if let Some(t) = state.transcripts.get_mut(id).filter(|t| t.file == file) {
                t.offset = Some(next);
            }
            // a model named on its own: the state, its age and its unread mark stay as they are
            if let (Some(model), Some(s)) = (model, state.status.get_mut(id)) {
                if s.event.model.as_ref() != Some(&model) {
                    if let Some(own) = state.own.get_mut(id) {
                        own.event.model = Some(model.clone());
                    }
                    s.event.model = Some(model);
                    effects.push(Effect::Changed(id.into(), Some(Box::new(s.clone()))));
                }
            }
        });
    }

    /// An agent's own word about itself: OSC 7501 in its tab, or the `agent_report_status` tool.
    pub fn report(&self, id: &str, agent: AgentId, report: &AgentReport, source: Source) {
        let (state, name) = match report.state {
            ReportedState::Working => (State::Working, "working"),
            ReportedState::Blocked => (State::NeedsApproval, "blocked"),
            ReportedState::Done => (State::Finished, "done"),
            ReportedState::Idle => (State::Ready, "idle"),
        };
        let mut ev = Event::new(
            id,
            agent,
            state,
            source,
            now_ms(),
            &format!("report:{name}"),
        );
        ev.message = report.message.clone();
        ev.agent_session_id = self
            .state
            .lock()
            .unwrap()
            .own
            .get(id)
            .and_then(|s| s.event.agent_session_id.clone());
        self.apply(ev, None);
    }

    /// The process ended; a non-zero exit is an abnormal end and counts as news.
    pub fn exited(&self, id: &str, agent: AgentId, exit_code: Option<i64>) {
        let mut ev = Event::new(id, agent, State::Exited, Source::Pty, now_ms(), "exit");
        if let Some(d) = &mut ev.detail {
            d.exit_code = exit_code.filter(|&c| c != 0);
        }
        self.apply(ev, None);
    }

    /// BEL / OSC 9 / OSC 777 in an agent's tab: a hint that something wants attention, nothing more.
    pub fn terminal_signal(&self, id: &str, agent: AgentId) {
        let mut ev = Event::new(
            id,
            agent,
            State::Unknown,
            Source::TerminalSignal,
            now_ms(),
            "signal",
        );
        ev.confidence = Confidence::Low;
        ev.reason = Some("signal");
        self.apply(ev, None);
    }

    pub fn user_input(&self, id: &str, interrupt: bool) {
        let member = self
            .state
            .lock()
            .unwrap()
            .status
            .get(id)
            .is_some_and(|s| s.member.is_some());
        if interrupt && member {
            self.deps.interrupted(id);
        }
        self.with(|state, effects| {
            let next = state
                .own
                .get(id)
                .and_then(|s| after_user_input(s, now_ms(), interrupt));
            if let Some(next) = next {
                state.own.insert(id.into(), next);
                state.publish(id, effects);
            }
        });
    }

    fn mark(state: &mut Inner, id: Option<&str>, effects: &mut Vec<Effect>) {
        for (key, s) in &mut state.status {
            if s.unread && id.is_none_or(|id| id == key) {
                if let Some(own) = state.own.get_mut(key) {
                    own.unread = false;
                }
                s.unread = false;
                effects.push(Effect::Changed(key.clone(), Some(Box::new(s.clone()))));
            }
        }
    }

    /// `None` marks every tab.
    pub fn mark_read(&self, id: Option<&str>) {
        self.with(|state, effects| Self::mark(state, id, effects));
    }

    /// The page's front tab: whatever it has to say is now seen.
    pub fn set_active(&self, id: Option<&str>) {
        self.with(|state, effects| {
            state.active = id.map(String::from);
            if let (Some(id), true) = (id, state.focused) {
                Self::mark(state, Some(id), effects);
            }
        });
    }

    pub fn set_focused(&self, focused: bool) {
        self.with(|state, effects| {
            state.focused = focused;
            if let (true, Some(id)) = (focused, state.active.clone()) {
                Self::mark(state, Some(&id), effects);
            }
        });
    }

    /// This tab's shell was started with the variables that let an agent typed into it report.
    pub fn expect_hooks(&self, id: &str) {
        let mut s = self.state.lock().unwrap();
        s.hook_tabs.insert(id.into());
        s.no_hooks.remove(id);
    }

    pub fn no_hooks(&self, id: &str, reason: &'static str) {
        let mut s = self.state.lock().unwrap();
        s.hook_tabs.remove(id);
        s.no_hooks.insert(id.into(), reason);
    }

    pub fn no_hooks_reason(&self, id: &str) -> Option<&'static str> {
        let s = self.state.lock().unwrap();
        if s.hook_tabs.contains(id) {
            None
        } else {
            Some(s.no_hooks.get(id).copied().unwrap_or("no-hooks-shell"))
        }
    }

    pub fn has(&self, id: &str) -> bool {
        self.state.lock().unwrap().status.contains_key(id)
    }

    pub fn state_of(&self, id: &str) -> Option<State> {
        self.state
            .lock()
            .unwrap()
            .status
            .get(id)
            .map(|s| s.event.state)
    }

    pub fn list(&self) -> Vec<Status> {
        self.state
            .lock()
            .unwrap()
            .status
            .values()
            .cloned()
            .collect()
    }

    /// The agent in a shell tab ended: its status goes, the tab keeps listening for the next one.
    pub fn clear(&self, id: &str) {
        self.timers.cancel(&format!("clear:{id}"));
        self.timers.cancel(&format!("start:{id}"));
        self.timers.cancel(&format!("settle:{id}"));
        // a file the ended agent wrote but we have not read yet must not land on the next one
        self.drain(id, true);
        self.with(|state, effects| {
            if let Some(spool) = state.spools.get_mut(id) {
                spool.fast = false;
                spool.last_sent = None;
            }
            state.transcripts.remove(id);
            state.drop_team(id);
            if state.status.remove(id).is_some() {
                effects.push(Effect::Changed(id.into(), None));
            }
        });
    }

    /// Like `clear`, after a short wait that is cancelled if the agent shows up again.
    pub fn clear_soon(&self, id: &str) {
        let key = format!("clear:{id}");
        if !self.has(id) || self.timers.is_set(&key) {
            return;
        }
        let id = id.to_string();
        self.later(key, Duration::from_millis(1500), move |s| s.clear(&id));
    }

    pub fn cancel_clear(&self, id: &str) {
        self.timers.cancel(&format!("clear:{id}"));
    }

    /// The tab is gone.
    pub fn forget(&self, id: &str) {
        for kind in ["clear", "start", "spool", "settle"] {
            self.timers.cancel(&format!("{kind}:{id}"));
        }
        let listened = self.state.lock().unwrap().spools.contains_key(id);
        self.with(|state, effects| {
            state.spools.remove(id);
            state.hook_tabs.remove(id);
            state.no_hooks.remove(id);
            state.transcripts.remove(id);
            state.drop_team(id);
            if state.status.remove(id).is_some() {
                effects.push(Effect::Changed(id.into(), None));
            }
        });
        if listened {
            let _ = std::fs::remove_dir_all(self.spool_dir(id));
            let _ = std::fs::remove_file(self.settings_path(id));
            let _ = std::fs::remove_file(self.agy_settings_path(id));
        }
    }
}

#[cfg(test)]
#[path = "status_tests.rs"]
mod tests;
