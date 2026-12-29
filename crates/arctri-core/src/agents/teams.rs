//! `teams.ts`: the teammates and subagents of the Claude Code sessions running in tabs.
//!
//! The members of a team are in `~/.claude/teams/<team>/config.json`, the subagents of a session in
//! `<transcript>/subagents/agent-<id>.meta.json`. Both are Claude Code's own and undocumented, so they are only
//! read, and anything unexpected means "none". What each member is doing comes from the hooks.

use super::team::{MemberState, Phase, SubagentEvent, TaskEvent, TeamMember, TeamTask};
use crate::timers::Timers;
use crate::util::now_ms;
use indexmap::IndexMap;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

const INTERVAL: Duration = Duration::from_secs(3);

fn read_json(file: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()
}

fn short(s: Option<&str>, max: usize) -> String {
    s.unwrap_or("").chars().take(max).collect()
}

/// The members of each team by the session id of its lead, the lead itself left out.
pub fn read_teams(root: &Path) -> HashMap<String, Vec<TeamMember>> {
    let mut out = HashMap::new();
    for entry in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let Some(c) = read_json(&entry.path().join("config.json")) else {
            continue;
        };
        let Some(lead) = c["leadSessionId"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(all) = c["members"].as_array() else {
            continue;
        };
        if all.iter().any(|m| !m["name"].is_string()) {
            continue;
        }
        let members: Vec<TeamMember> = all
            .iter()
            .filter(|m| m["agentType"] != "team-lead" && m["name"] != "team-lead")
            .map(|m| TeamMember {
                name: short(m["name"].as_str(), 60),
                kind: short(m["agentType"].as_str(), 60),
                ..Default::default()
            })
            .collect();
        if !members.is_empty() {
            out.insert(lead.to_string(), members);
        }
    }
    out
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SubagentMeta {
    pub id: String,
    pub agent_type: String,
    pub description: String,
    pub finished: bool,
    /// An in-process teammate of an agent team: it is never marked finished, its life is the team's.
    pub teammate: bool,
    pub name: Option<String>,
}

pub fn read_subagent_metas(transcript: &Path) -> Vec<SubagentMeta> {
    let text = transcript.to_string_lossy();
    let base = text.strip_suffix(".jsonl").unwrap_or(&text);
    let dir = Path::new(base).join("subagents");
    let mut files: Vec<String> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|f| f.ends_with(".meta.json"))
        .collect();
    files.sort();
    files
        .iter()
        .filter_map(|f| {
            let id = f.strip_prefix("agent-")?.strip_suffix(".meta.json")?;
            let m = read_json(&dir.join(f))?;
            m.is_object().then(|| SubagentMeta {
                id: id.to_string(),
                agent_type: short(m["agentType"].as_str(), 60),
                description: short(m["description"].as_str(), 80),
                finished: m["finished"] == true,
                teammate: m["taskKind"] == "in_process_teammate",
                name: m["name"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(|s| short(Some(s), 60)),
            })
        })
        .collect()
}

/// The subagents a session is running: not finished, and not teammates (the team folder lists those).
pub fn read_subagents(transcript: &Path) -> Vec<TeamMember> {
    read_subagent_metas(transcript)
        .into_iter()
        .filter(|m| !m.finished && !m.teammate)
        .map(|m| {
            let name = [&m.description, &m.agent_type]
                .into_iter()
                .find(|s| !s.is_empty())
                .map_or("agent", |s| s.as_str());
            TeamMember {
                id: Some(m.id.clone()),
                name: short(Some(name), 80),
                kind: m.agent_type,
                ..Default::default()
            }
        })
        .collect()
}

/// An agent tab that has reported the id of its Claude Code session.
#[derive(Debug, Clone)]
pub struct Tab {
    pub id: String,
    pub agent_session_id: String,
    /// The session's transcript file, where its subagents are recorded.
    pub transcript: Option<PathBuf>,
}

pub trait TeamDeps: Send + Sync {
    fn tabs(&self) -> Vec<Tab>;
    fn changed(&self, session: &str, members: &[TeamMember]);
    fn tasks(&self, session: &str, tasks: &[TeamTask]);
    fn read(&self) -> HashMap<String, Vec<TeamMember>>;
    fn now(&self) -> i64 {
        now_ms()
    }
    fn subagents(&self, transcript: &Path) -> Vec<TeamMember> {
        read_subagents(transcript)
    }
    fn metas(&self, transcript: &Path) -> Vec<SubagentMeta> {
        read_subagent_metas(transcript)
    }
}

/// What the hooks said about one member.
struct Heard {
    kind: String,
    state: MemberState,
    activity: Option<String>,
    tool: Option<String>,
    asked_at: Option<i64>,
}

/// The id Claude Code gives a teammate is `a<name>-<hex>`, and its hooks name the teammate as its agent type.
fn is_teammate_id(id: &str, name: &str) -> bool {
    id.strip_prefix('a')
        .and_then(|r| r.strip_prefix(name))
        .is_some_and(|r| r.starts_with('-'))
}

/// `localeCompare(..., { numeric: true })`: "2" comes before "10".
fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    let number = |s: &str| s.parse::<u64>().ok();
    match (number(a), number(b)) {
        (Some(x), Some(y)) => x.cmp(&y),
        _ => a.cmp(b),
    }
}

enum Effect {
    Members(String, Vec<TeamMember>),
    Tasks(String, Vec<TeamTask>),
}

#[derive(Default)]
struct Inner {
    last: HashMap<String, Vec<TeamMember>>,
    /// The subagents started by a hook and not yet stopped, by tab.
    started: HashMap<String, IndexMap<String, String>>,
    stopped: HashMap<String, HashSet<String>>,
    session_of: HashMap<String, String>,
    seen_live: HashSet<String>,
    /// The members last read for a lead, and whether one poll has already missed its folder.
    team_seen: HashMap<String, (Vec<TeamMember>, bool)>,
    started_at: HashMap<(String, String), i64>,
    heard: HashMap<String, IndexMap<String, Heard>>,
    tasks: HashMap<String, IndexMap<String, TeamTask>>,
    last_tasks: HashMap<String, Vec<TeamTask>>,
    roster: HashMap<String, Vec<TeamMember>>,
    effects: Vec<Effect>,
}

impl Inner {
    fn task_list(&self, id: &str) -> Vec<TeamTask> {
        let mut list: Vec<TeamTask> = self
            .tasks
            .get(id)
            .into_iter()
            .flat_map(|t| t.values().cloned())
            .collect();
        list.sort_by(|a, b| natural(&a.id, &b.id));
        list
    }

    fn emit_tasks(&mut self, id: &str) {
        let list = self.task_list(id);
        if self.last_tasks.get(id).map_or(&[][..], Vec::as_slice) == list.as_slice() {
            return;
        }
        self.last_tasks.insert(id.into(), list.clone());
        self.effects.push(Effect::Tasks(id.into(), list));
    }

    /// The members of a tab with what the hooks said about them, told when it differs from what was told last.
    fn emit(&mut self, id: &str) {
        let heard = self.heard.get(id);
        let tasks = self.tasks.get(id);
        let members: Vec<TeamMember> = self
            .roster
            .get(id)
            .into_iter()
            .flatten()
            .map(|m| {
                let mut out = m.clone();
                if let Some(h) = m.id.as_ref().and_then(|i| heard?.get(i)) {
                    out.state = Some(h.state);
                    out.activity = h.activity.clone().or(out.activity);
                    out.tool = h.tool.clone();
                    out.asked_at = h.asked_at;
                }
                out.task = tasks.and_then(|t| {
                    t.values()
                        .find(|t| {
                            t.owner.as_deref() == Some(m.name.as_str()) && t.status == "in_progress"
                        })
                        .map(|t| t.subject.clone())
                });
                out
            })
            .collect();
        if self.last.get(id).map_or(&[][..], Vec::as_slice) == members.as_slice() {
            return;
        }
        self.last.insert(id.into(), members.clone());
        self.effects.push(Effect::Members(id.into(), members));
    }

    fn forget(&mut self, id: &str) {
        self.started.remove(id);
        self.stopped.remove(id);
        self.heard.remove(id);
        self.tasks.remove(id);
        self.emit_tasks(id);
        self.last_tasks.remove(id);
    }

    /// The folder of Claude Code lists some subagents a hook has already ended (or never saw): the hooks win.
    fn subagents_of(
        &mut self,
        deps: &dyn TeamDeps,
        tab: &Tab,
        metas: &[SubagentMeta],
        teammates: &[TeamMember],
    ) -> Vec<TeamMember> {
        let id = &tab.id;
        let over: HashSet<&str> = metas
            .iter()
            .filter(|m| m.finished)
            .map(|m| m.id.as_str())
            .collect();
        let known: HashSet<&str> = metas.iter().map(|m| m.id.as_str()).collect();
        if let Some(stopped) = self.stopped.get_mut(id) {
            if stopped.len() > 200 {
                stopped.clear();
            } else {
                stopped.retain(|s| !over.contains(s.as_str()));
            }
        }
        // started by a hook, never stopped, and the folder knows nothing of it a minute on: it was cut short
        if tab.transcript.is_some() && !metas.is_empty() {
            let now = deps.now();
            let started_at = &self.started_at;
            if let Some(started) = self.started.get_mut(id) {
                started.retain(|s, _| {
                    let at = started_at.get(&(id.clone(), s.clone()));
                    known.contains(s.as_str()) || at.is_none_or(|&at| now - at <= 60_000)
                });
            }
        }
        let stopped = self.stopped.get(id);
        let mut out: Vec<TeamMember> = tab
            .transcript
            .as_deref()
            .map(|t| deps.subagents(t))
            .unwrap_or_default()
            .into_iter()
            .filter(|m| {
                !m.id
                    .as_ref()
                    .is_some_and(|i| stopped.is_some_and(|s| s.contains(i)))
            })
            .collect();
        let seen: HashSet<String> = out.iter().filter_map(|m| m.id.clone()).collect();
        let team: HashSet<&str> = metas
            .iter()
            .filter(|m| m.teammate)
            .map(|m| m.id.as_str())
            .collect();
        for (sub, kind) in self.started.get(id).into_iter().flatten() {
            if seen.contains(sub)
                || over.contains(sub.as_str())
                || team.contains(sub.as_str())
                || teammates
                    .iter()
                    .any(|t| &t.name == kind && is_teammate_id(sub, &t.name))
            {
                continue;
            }
            out.push(TeamMember {
                id: Some(sub.clone()),
                name: if kind.is_empty() {
                    "agent".into()
                } else {
                    kind.clone()
                },
                kind: kind.clone(),
                ..Default::default()
            });
        }
        out
    }

    /// Teammates come from the team folder; the meta file of the same name gives each its id.
    fn teammates_of(
        &self,
        id: &str,
        team: Vec<TeamMember>,
        metas: &[SubagentMeta],
    ) -> Vec<TeamMember> {
        team.into_iter()
            .map(|mut m| {
                // the last of the sorted ids: a teammate that was replaced under the same name
                let meta = metas
                    .iter()
                    .rfind(|x| x.teammate && x.name.as_deref() == Some(m.name.as_str()));
                // before its file is written, the id is the one its own hooks gave
                let found = meta.map(|x| x.id.clone()).or_else(|| {
                    self.heard
                        .get(id)?
                        .keys()
                        .rfind(|x| is_teammate_id(x, &m.name))
                        .cloned()
                });
                m.id = found.or(m.id);
                m
            })
            .collect()
    }

    fn poll(&mut self, deps: &dyn TeamDeps, tabs: &[Tab]) {
        let live: HashSet<&str> = tabs.iter().map(|t| t.id.as_str()).collect();
        // a tab that is gone: its rows go too
        let gone: Vec<String> = self
            .last
            .keys()
            .filter(|k| !live.contains(k.as_str()))
            .cloned()
            .collect();
        for id in gone {
            let had = self.last.remove(&id).is_some_and(|l| !l.is_empty());
            self.roster.remove(&id);
            if had {
                self.effects.push(Effect::Members(id, Vec::new()));
            }
        }
        self.seen_live.extend(live.iter().map(|s| s.to_string()));
        let dead: Vec<String> = self
            .seen_live
            .iter()
            .filter(|k| !live.contains(k.as_str()))
            .cloned()
            .collect();
        for id in dead {
            self.seen_live.remove(&id);
            self.session_of.remove(&id);
            self.forget(&id);
        }
        if tabs.is_empty() {
            return;
        }
        let teams = deps.read();
        for t in tabs {
            // a new Claude Code session in the tab: what the hooks said about the old one is over
            if self
                .session_of
                .insert(t.id.clone(), t.agent_session_id.clone())
                .is_some_and(|was| was != t.agent_session_id)
            {
                self.forget(&t.id);
            }
            let metas = t
                .transcript
                .as_deref()
                .map(|p| deps.metas(p))
                .unwrap_or_default();
            // a config rewritten in place keeps its members for one poll
            let key = &t.agent_session_id;
            let team = match (teams.get(key), self.team_seen.get_mut(key)) {
                (Some(team), _) => {
                    self.team_seen.insert(key.clone(), (team.clone(), false));
                    team.clone()
                }
                (None, Some((members, missed))) if !*missed => {
                    *missed = true;
                    members.clone()
                }
                _ => {
                    self.team_seen.remove(key);
                    Vec::new()
                }
            };
            let mut roster = self.teammates_of(&t.id, team, &metas);
            let subagents = self.subagents_of(deps, t, &metas, &roster);
            roster.extend(subagents);
            self.roster.insert(t.id.clone(), roster);
            self.emit(&t.id);
        }
    }
}

pub struct TeamWatcher {
    deps: Box<dyn TeamDeps>,
    inner: Mutex<Inner>,
    /// Held while what changed is told, so it arrives in the order it happened.
    order: Mutex<()>,
    timers: Timers,
    me: Weak<TeamWatcher>,
}

impl TeamWatcher {
    pub fn new(deps: Box<dyn TeamDeps>) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            deps,
            inner: Mutex::default(),
            order: Mutex::new(()),
            timers: Timers::new(),
            me: me.clone(),
        })
    }

    /// Looks now and then from here on.
    pub fn start(&self) {
        let me = self.me.clone();
        self.timers.set("poll", INTERVAL, move || {
            if let Some(me) = me.upgrade() {
                me.poll();
                me.start();
            }
        });
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Tells what `change` produced. `change` may not call the dependencies that lock the status service.
    fn with<T>(&self, change: impl FnOnce(&mut Inner) -> T) -> T {
        let _order = self.order.lock().unwrap_or_else(|e| e.into_inner());
        let (out, effects) = {
            let mut inner = self.lock();
            let out = change(&mut inner);
            (out, std::mem::take(&mut inner.effects))
        };
        for effect in effects {
            match effect {
                Effect::Members(id, m) => self.deps.changed(&id, &m),
                Effect::Tasks(id, t) => self.deps.tasks(&id, &t),
            }
        }
        out
    }

    pub fn poll(&self) {
        let tabs = self.deps.tabs();
        self.with(|inner| inner.poll(self.deps.as_ref(), &tabs));
    }

    /// The window was reloaded and has no rows: every tab's members are told again.
    pub fn resend(&self) {
        {
            let mut inner = self.lock();
            inner.last.clear();
            inner.last_tasks.clear();
        }
        self.poll();
        self.with(|inner| {
            let ids: Vec<String> = inner.tasks.keys().cloned().collect();
            for id in ids {
                inner.emit_tasks(&id);
            }
        });
    }

    /// A hook told what a subagent or teammate did: the list is brought up to date at once.
    pub fn note_subagent(&self, session: &str, s: &SubagentEvent) {
        let now = self.deps.now();
        let again = self.with(|inner| {
            let running = !matches!(s.phase, Phase::Stop | Phase::Idle);
            let is_new = running
                && !inner
                    .started
                    .get(session)
                    .is_some_and(|m| m.contains_key(&s.id));
            if running {
                inner
                    .started
                    .entry(session.into())
                    .or_default()
                    .insert(s.id.clone(), s.kind.clone());
                if is_new {
                    inner.started_at.insert((session.into(), s.id.clone()), now);
                }
                if let Some(st) = inner.stopped.get_mut(session) {
                    st.remove(&s.id);
                }
            } else if s.phase == Phase::Stop {
                inner
                    .stopped
                    .entry(session.into())
                    .or_default()
                    .insert(s.id.clone());
                if let Some(m) = inner.started.get_mut(session) {
                    m.shift_remove(&s.id);
                }
            }
            let state = match s.phase {
                Phase::Start | Phase::Tool => MemberState::Working,
                Phase::Stop | Phase::Idle => MemberState::Idle,
                Phase::NeedsApproval => MemberState::NeedsApproval,
                Phase::Waiting => MemberState::Waiting,
            };
            let all = inner.heard.entry(session.into()).or_default();
            let was = all.get(&s.id);
            let asks = matches!(state, MemberState::NeedsApproval | MemberState::Waiting);
            let heard = Heard {
                kind: if s.kind.is_empty() {
                    was.map(|w| w.kind.clone()).unwrap_or_default()
                } else {
                    s.kind.clone()
                },
                state,
                activity: (state != MemberState::Idle)
                    .then(|| {
                        s.activity
                            .clone()
                            .or_else(|| was.and_then(|w| w.activity.clone()))
                    })
                    .flatten(),
                tool: asks.then(|| s.tool.clone()).flatten(),
                asked_at: asks.then(|| match was {
                    Some(w) if w.state == state => w.asked_at.unwrap_or(now),
                    _ => now,
                }),
            };
            all.insert(s.id.clone(), heard);
            // who is on the list changes with a start or a stop; anything else changes what is said about one
            let listed = inner
                .roster
                .get(session)
                .is_some_and(|r| r.iter().any(|m| m.id.as_deref() == Some(s.id.as_str())));
            if s.phase != Phase::Stop && !is_new && listed {
                inner.emit(session);
                false
            } else {
                true
            }
        });
        if again {
            self.poll();
        }
    }

    pub fn note_task(&self, session: &str, t: &TaskEvent) {
        self.with(|inner| {
            let all = inner.tasks.entry(session.into()).or_default();
            if t.status.as_deref() == Some("deleted") {
                all.shift_remove(&t.id);
            } else {
                let was = all.get(&t.id);
                let next = TeamTask {
                    id: t.id.clone(),
                    subject: t
                        .subject
                        .clone()
                        .or_else(|| was.map(|w| w.subject.clone()))
                        .unwrap_or_default(),
                    owner: t
                        .owner
                        .clone()
                        .or_else(|| was.and_then(|w| w.owner.clone())),
                    status: t
                        .status
                        .clone()
                        .or_else(|| was.map(|w| w.status.clone()))
                        .unwrap_or_else(|| "pending".into()),
                };
                all.insert(t.id.clone(), next);
            }
            inner.emit_tasks(session);
            inner.emit(session);
        });
    }

    /// The agent ended a turn and said which subagents still run: any other it had started is over.
    pub fn note_running(&self, session: &str, ids: &[String]) {
        let over: Vec<SubagentEvent> = self
            .lock()
            .started
            .get(session)
            .into_iter()
            .flatten()
            // teammates are not in that list as such: theirs is the team's own life
            .filter(|(id, kind)| !ids.contains(id) && !is_teammate_id(id, kind))
            .map(|(id, kind)| SubagentEvent {
                phase: Phase::Stop,
                id: id.clone(),
                kind: kind.clone(),
                activity: None,
                tool: None,
            })
            .collect();
        for s in over {
            self.note_subagent(session, &s);
        }
    }

    /// The person interrupted: what members asked for is off the screen.
    pub fn interrupt(&self, session: &str) {
        self.with(|inner| {
            for h in inner
                .heard
                .get_mut(session)
                .into_iter()
                .flat_map(|m| m.values_mut())
            {
                if matches!(h.state, MemberState::NeedsApproval | MemberState::Waiting) {
                    h.state = MemberState::Idle;
                    h.asked_at = None;
                    h.tool = None;
                    h.activity = None;
                }
            }
            inner.emit(session);
        });
    }
}

#[cfg(test)]
#[path = "teams_tests.rs"]
mod tests;
