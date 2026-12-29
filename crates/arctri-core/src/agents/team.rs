//! `shared/types/team.ts`, `shared/agents/team-status.ts`, `shared/agents/task-gate.ts`: what a team of an agent
//! is, and what it means for the tab of its lead.

use super::parse::State;
use super::status::Status;
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum MemberState {
    Working,
    Idle,
    NeedsApproval,
    Waiting,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamMember {
    /// The id Claude Code gives it; a teammate not heard from yet has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub name: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<MemberState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub activity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asked_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TeamTask {
    pub id: String,
    pub subject: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// `pending`, `in_progress` or `completed`.
    pub status: String,
}

/// One change to the task list of a team, as a hook told it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TaskEvent {
    pub created: bool,
    pub id: String,
    pub subject: Option<String>,
    pub owner: Option<String>,
    /// Also `deleted`.
    pub status: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Start,
    Stop,
    Idle,
    Tool,
    NeedsApproval,
    Waiting,
}

/// Something a subagent or teammate did: it never changes the state of the agent itself.
#[derive(Debug, Clone, PartialEq)]
pub struct SubagentEvent {
    pub phase: Phase,
    pub id: String,
    pub kind: String,
    pub activity: Option<String>,
    pub tool: Option<String>,
}

/// The member of the team a tab's state comes from.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Member {
    pub id: String,
    pub name: String,
    pub asked_at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Asking {
    pub member: Member,
    pub state: State,
    pub tool: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TeamSummary {
    /// The member that began to ask the person last.
    pub asking: Option<Asking>,
    /// Some member is still at work.
    pub busy: bool,
}

pub fn summarize(members: &[TeamMember]) -> TeamSummary {
    let mut asking: Option<Asking> = None;
    for m in members {
        let state = match m.state {
            Some(MemberState::NeedsApproval) => State::NeedsApproval,
            Some(MemberState::Waiting) => State::Waiting,
            _ => continue,
        };
        let asked_at = m.asked_at.unwrap_or(0);
        if asking
            .as_ref()
            .is_some_and(|a| a.member.asked_at >= asked_at)
        {
            continue;
        }
        asking = Some(Asking {
            member: Member {
                id: m.id.clone().unwrap_or_else(|| m.name.clone()),
                name: m.name.clone(),
                asked_at,
            },
            state,
            tool: m.tool.clone(),
        });
    }
    TeamSummary {
        busy: members
            .iter()
            .any(|m| m.state == Some(MemberState::Working)),
        asking,
    }
}

/// The status a tab shows, from what its agent says about itself (`own`) and what its team is doing: a member that
/// asks makes the tab ask (unless the agent itself is asking), and an agent that ended its turn is still working
/// while a member is. `None` when the team changes nothing: the tab shows `own`.
pub fn with_team(
    own: &Status,
    team: Option<&TeamSummary>,
    prev: Option<&Status>,
    watching: bool,
    now: i64,
) -> Option<Status> {
    let state = own.event.state;
    let asks = matches!(state, State::NeedsApproval | State::Waiting);
    let asking = team
        .and_then(|t| t.asking.as_ref())
        .filter(|_| state != State::Exited && !asks);
    let held = asking.is_none()
        && team.is_some_and(|t| t.busy)
        && matches!(state, State::Finished | State::Ready);
    if asking.is_none() && !held && !prev.is_some_and(|p| p.from_team) {
        return None;
    }
    let state = match asking {
        Some(a) => a.state,
        None if held => State::Working,
        None => state,
    };
    let member = asking.map(|a| a.member.clone());
    let changed = prev.is_none_or(|p| {
        p.event.state != state
            || p.member.as_ref().map(|m| (&m.id, m.asked_at))
                != member.as_ref().map(|m| (&m.id, m.asked_at))
    });
    let wants = matches!(
        state,
        State::NeedsApproval | State::Waiting | State::Finished
    );
    let unread = wants && !watching && (changed || prev.is_some_and(|p| p.unread));
    let mut next = own.clone();
    next.event.state = state;
    next.since = match prev {
        Some(p) if !changed => p.since,
        _ => now,
    };
    next.turn_since = prev.map_or(own.turn_since, |p| p.turn_since);
    next.unread = unread;
    next.from_team = true;
    next.member = member;
    if let Some(a) = asking {
        next.event.detail = Some(super::parse::Detail {
            event: "team".into(),
            tool: a.tool.clone(),
            ..Default::default()
        });
    }
    Some(next)
}

/// The folder of `gates` whose check applies in `dir`: `dir` itself, a folder it is inside, or a project whose
/// worktrees (`<project>.worktrees/...`) it is inside. The nearest one wins.
pub fn gate_folder<'a>(gates: &'a BTreeMap<String, String>, dir: &str) -> Option<&'a str> {
    gates
        .keys()
        .filter(|k| {
            let base = k.trim_end_matches(['\\', '/']);
            dir == k.as_str()
                || ["/", "\\", ".worktrees/", ".worktrees\\"]
                    .iter()
                    .any(|sep| dir.starts_with(&format!("{base}{sep}")))
        })
        .max_by_key(|k| k.len())
        .map(String::as_str)
}

#[cfg(test)]
mod tests {
    use super::super::parse::{Event, Source};
    use super::*;
    use crate::types::AgentId;

    fn own(state: State, since: i64, unread: bool) -> Status {
        Status {
            event: Event::new("s", AgentId::ClaudeCode, state, Source::ClaudeHook, 1, "x"),
            since,
            turn_since: 1,
            unread,
            member: None,
            from_team: false,
        }
    }

    fn asking(name: &str, asked_at: i64) -> TeamMember {
        TeamMember {
            id: Some(name.into()),
            name: name.into(),
            state: Some(MemberState::NeedsApproval),
            asked_at: Some(asked_at),
            tool: Some("Bash".into()),
            ..Default::default()
        }
    }

    fn busy() -> TeamSummary {
        TeamSummary {
            busy: true,
            asking: None,
        }
    }

    #[test]
    fn names_the_member_that_asked_last() {
        let working = TeamMember {
            state: Some(MemberState::Working),
            ..Default::default()
        };
        let s = summarize(&[asking("a", 1), asking("b", 2), working]);
        assert!(s.busy);
        assert_eq!(s.asking.unwrap().member.id, "b");
        let idle = TeamMember {
            state: Some(MemberState::Idle),
            ..Default::default()
        };
        assert_eq!(
            summarize(&[idle, TeamMember::default()]),
            Default::default()
        );
    }

    #[test]
    fn leaves_a_tab_without_team_news_alone() {
        let o = own(State::Working, 1, false);
        assert!(with_team(&o, None, Some(&o), false, 9).is_none());
        assert!(with_team(&o, Some(&Default::default()), Some(&o), false, 9).is_none());
    }

    #[test]
    fn asks_while_a_member_does_then_goes_back() {
        let ask = summarize(&[asking("bug-core", 5)]);
        let o = own(State::Working, 1, false);
        let a = with_team(&o, Some(&ask), Some(&o), false, 9).unwrap();
        assert_eq!(
            (a.event.state, a.unread, a.since),
            (State::NeedsApproval, true, 9)
        );
        assert_eq!(a.member.as_ref().unwrap().name, "bug-core");
        assert_eq!(
            a.event.detail.as_ref().unwrap().tool.as_deref(),
            Some("Bash")
        );
        let back = with_team(&o, Some(&busy()), Some(&a), false, 12).unwrap();
        assert_eq!(
            (back.event.state, back.unread, back.since, back.turn_since),
            (State::Working, false, 12, 1)
        );
        assert!(back.member.is_none());
    }

    #[test]
    fn works_while_a_member_does_and_finishes_with_the_team() {
        let before = own(State::Working, 1, false);
        let o = own(State::Finished, 3, true);
        let held = with_team(&o, Some(&busy()), Some(&before), false, 3).unwrap();
        assert_eq!(
            (held.event.state, held.unread, held.turn_since),
            (State::Working, false, 1)
        );
        let done = with_team(&o, Some(&Default::default()), Some(&held), false, 20).unwrap();
        assert_eq!(
            (done.event.state, done.unread, done.since),
            (State::Finished, true, 20)
        );
    }

    #[test]
    fn keeps_a_read_mark_and_lets_the_agents_own_request_come_first() {
        let o = own(State::Finished, 3, false);
        let mut prev = own(State::Finished, 8, false);
        prev.from_team = true;
        let a = with_team(&o, Some(&Default::default()), Some(&prev), false, 30).unwrap();
        assert_eq!((a.unread, a.since), (false, 8));
        let ask = summarize(&[asking("bug-core", 5)]);
        for state in [State::NeedsApproval, State::Exited] {
            let mine = own(state, 1, true);
            assert!(with_team(&mine, Some(&ask), Some(&mine), false, 9).is_none());
        }
    }

    #[test]
    fn finds_the_gate_of_a_folder() {
        let gates: BTreeMap<String, String> = [("/a/p", "x"), ("/a/p/sub", "y")]
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .into();
        assert_eq!(gate_folder(&gates, "/a/p"), Some("/a/p"));
        assert_eq!(gate_folder(&gates, "/a/p/sub/deep"), Some("/a/p/sub"));
        assert_eq!(gate_folder(&gates, "/a/p.worktrees/b"), Some("/a/p"));
        assert_eq!(gate_folder(&gates, "/a/pq"), None);
    }
}
