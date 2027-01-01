//! The rules of the left column (`features/spaces/priority.ts`, `running.ts` and the naming in `stores/spaces.ts`).
use arctri_core::types::{AgentId, SessionInfo, SessionState, ShellPhase, Space, TitleSource};
use std::collections::{HashMap, HashSet};

/// What `agentStatus:*` says about one tab.
#[derive(serde::Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Status {
    pub session_id: String,
    pub state: String,
    pub unread: bool,
    pub since: i64,
    pub turn_since: i64,
    pub message: Option<String>,
}

/// The five words the column uses: what an agent is doing, in terms a person scans at a glance.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Five {
    // in the order they are listed: what needs the person first
    Blocked,
    Done,
    Working,
    Idle,
    Unknown,
}

impl Five {
    pub const ALL: [Five; 5] = [
        Five::Blocked,
        Five::Done,
        Five::Working,
        Five::Idle,
        Five::Unknown,
    ];

    pub fn of(state: &str, unread: bool) -> Self {
        match state {
            "working" | "starting" => Five::Working,
            "waiting" | "needs-approval" => Five::Blocked,
            "finished" if unread => Five::Done,
            "finished" | "ready" => Five::Idle,
            _ => Five::Unknown,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Five::Blocked => "spaces.five.blocked",
            Five::Done => "spaces.five.done",
            Five::Working => "spaces.five.working",
            Five::Idle => "spaces.five.idle",
            Five::Unknown => "spaces.five.unknown",
        }
    }
}

/// Lower comes first: what needs the person before what is merely running.
pub fn urgency(state: &str, unread: bool) -> u8 {
    match state {
        "needs-approval" => 0,
        "waiting" => 1,
        "finished" if unread => 2,
        "finished" => 5,
        "working" | "starting" => 3,
        "ready" => 4,
        "exited" => 7,
        _ => 6,
    }
}

#[derive(Clone, Debug)]
pub struct AgentRow {
    pub session_id: String,
    pub space_id: Option<String>,
    pub agent: &'static str,
    /// The name of the session: what the person called it, else the conversation's topic, else the tab's title.
    pub title: String,
    pub since: i64,
    pub turn_since: i64,
    pub five: Five,
    pub message: Option<String>,
    rank: (u8, usize),
}

fn agent_name(id: Option<AgentId>) -> &'static str {
    match id {
        Some(AgentId::Codex) => "codex",
        Some(AgentId::Antigravity) => "antigravity",
        _ => "claude",
    }
}

fn ended(info: &SessionInfo) -> bool {
    matches!(info.state, SessionState::Exited | SessionState::Failed)
}

/// Every agent running in any workspace (an agent tab, or a shell where one was typed), most urgent first; ties
/// keep tab order.
pub fn agent_rows<'a>(
    tabs: impl Iterator<Item = &'a SessionInfo>,
    status: &HashMap<String, Status>,
    space_of: &HashMap<String, String>,
) -> Vec<AgentRow> {
    let mut rows: Vec<AgentRow> = tabs
        .enumerate()
        .filter(|(_, info)| info.has_agent() && !ended(info))
        .map(|(index, info)| {
            let st = status.get(&info.id);
            let (state, unread) = st.map_or(("", false), |s| (s.state.as_str(), s.unread));
            let agent = agent_name(info.agent_in_tab());
            let named = if info.title_source == TitleSource::User {
                &info.title
            } else {
                info.agent_topic.as_ref().unwrap_or(&info.title)
            };
            let since = st.map_or(info.created_at, |s| s.since);
            AgentRow {
                session_id: info.id.clone(),
                space_id: space_of.get(&info.id).cloned(),
                agent,
                title: match named.trim() {
                    "" => agent.to_string(),
                    name => name.to_string(),
                },
                since,
                turn_since: st.map_or(since, |s| s.turn_since),
                five: Five::of(state, unread),
                message: st.and_then(|s| s.message.clone()),
                rank: (urgency(state, unread), index),
            }
        })
        .collect();
    rows.sort_by_key(|r| r.rank);
    rows
}

/// A workspace's state is the most urgent one among its agents.
pub fn space_five(rows: &[AgentRow], space: &str) -> Option<Five> {
    Five::ALL.into_iter().find(|five| {
        rows.iter()
            .any(|r| r.five == *five && r.space_id.as_deref() == Some(space))
    })
}

/// Workspaces in the order they were added, each followed by the worktrees made from it, one level further in.
pub fn rail_tree(spaces: &[Space]) -> Vec<(&Space, usize)> {
    fn walk<'a>(
        s: &'a Space,
        depth: usize,
        by_age: &[&'a Space],
        seen: &mut HashSet<&'a str>,
        out: &mut Vec<(&'a Space, usize)>,
    ) {
        if !seen.insert(&s.id) {
            return;
        }
        out.push((s, depth));
        for child in by_age
            .iter()
            .filter(|x| x.parent_id.as_deref() == Some(&s.id))
        {
            walk(child, depth + 1, by_age, seen, out);
        }
    }
    let mut by_age: Vec<&Space> = spaces.iter().collect();
    by_age.sort_by_key(|s| s.created_at);
    let (mut seen, mut out) = (HashSet::new(), Vec::new());
    for s in &by_age {
        let has_parent = s
            .parent_id
            .as_ref()
            .is_some_and(|p| spaces.iter().any(|x| &x.id == p));
        if !has_parent {
            walk(s, 0, &by_age, &mut seen, &mut out);
        }
    }
    out
}

/// Where the tab in front of a workspace is now.
#[derive(Clone, Debug, PartialEq)]
pub struct Where {
    pub path: String,
    pub branch: Option<String>,
}

fn last_folder(path: &str) -> &str {
    let trimmed = path.trim_end_matches(['/', '\\']);
    match trimmed.rsplit(['/', '\\']).next() {
        Some("") | None => path,
        Some(name) => name,
    }
}

/// The name a workspace goes by: the folder its tab is in now. A name the person typed stays, and so does a
/// worktree's.
pub fn space_name<'a>(space: &'a Space, at: Option<&'a Where>) -> &'a str {
    match at {
        Some(at) if !space.custom_name && space.kind == arctri_core::types::SpaceKind::Project => {
            last_folder(&at.path)
        }
        _ => &space.name,
    }
}

/// The names shown, one per workspace: two that would read the same get a number after the first, oldest first.
pub fn unique_names(spaces: &[Space], at: &HashMap<String, Where>) -> HashMap<String, String> {
    let mut by_age: Vec<&Space> = spaces.iter().collect();
    by_age.sort_by_key(|s| s.created_at);
    let mut used = HashSet::new();
    let mut out = HashMap::new();
    for s in by_age {
        let name = space_name(s, at.get(&s.id));
        let mut shown = name.to_string();
        let mut n = 2;
        while !used.insert(shown.to_lowercase()) {
            shown = format!("{name} {n}");
            n += 1;
        }
        out.insert(s.id.clone(), shown);
    }
    out
}

/// A colour (an index below `count`) for each workspace. It comes from the folder, so it is the same after a
/// restart; when an older workspace has it, the next free one is taken.
pub fn space_colors(spaces: &[Space], count: usize) -> HashMap<String, usize> {
    let mut by_age: Vec<&Space> = spaces.iter().collect();
    by_age.sort_by_key(|s| s.created_at);
    let mut taken = HashSet::new();
    let mut out = HashMap::new();
    for s in by_age {
        if taken.len() == count {
            taken.clear();
        }
        // FNV-1a over UTF-16, as the page hashed it
        let hash = s.path.path().encode_utf16().fold(2_166_136_261u32, |h, c| {
            (h ^ u32::from(c)).wrapping_mul(16_777_619)
        });
        let mut color = hash as usize % count;
        while taken.contains(&color) {
            color = (color + 1) % count;
        }
        taken.insert(color);
        out.insert(s.id.clone(), color);
    }
    out
}

/// What closing a workspace would stop: agents at work, and commands running in plain shells.
pub fn count_running<'a>(
    tabs: impl Iterator<Item = &'a SessionInfo>,
    status: &HashMap<String, Status>,
) -> (usize, usize) {
    let (mut agents, mut commands) = (0, 0);
    for info in tabs.filter(|i| !ended(i)) {
        if info.has_agent() {
            let state = status.get(&info.id).map(|s| s.state.as_str());
            if matches!(state, Some("working" | "starting")) {
                agents += 1;
            }
        } else if info.phase == ShellPhase::Executing {
            commands += 1;
        }
    }
    (agents, commands)
}

/// `0:07`, `1:32`, `1:02:05`.
pub fn format_elapsed(ms: i64) -> String {
    let total = (ms / 1000).max(0);
    let (h, m, s) = (total / 3600, total % 3600 / 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn info(id: &str, over: Value) -> SessionInfo {
        let mut base = json!({
            "id": id, "title": "zsh", "titleSource": "auto", "profileId": "zsh",
            "env": { "kind": "local" }, "shell": "zsh", "kind": "agent", "agentId": "claude-code",
            "presentation": "classic", "integration": "active", "phase": "editing", "pid": 1,
            "state": "running", "nonce": "n", "createdAt": 1
        });
        let fields = base.as_object_mut().unwrap();
        fields.extend(over.as_object().unwrap().clone());
        serde_json::from_value(base).unwrap()
    }

    fn status(state: &str) -> Status {
        Status {
            state: state.into(),
            ..Status::default()
        }
    }

    fn space(id: &str, path: &str, parent: Option<&str>, created: i64) -> Space {
        serde_json::from_value(json!({
            "id": id, "kind": if parent.is_some() { "worktree" } else { "project" },
            "repoRoot": { "env": "local", "path": path }, "name": last_folder(path), "branch": "",
            "baseBranch": "", "path": { "env": "local", "path": path }, "parentId": parent,
            "createdBy": "user", "sessionIds": [], "state": "ready", "createdAt": created
        }))
        .unwrap()
    }

    #[test]
    fn ranks_what_needs_the_person_first() {
        assert!(urgency("needs-approval", false) < urgency("waiting", false));
        assert!(urgency("waiting", false) < urgency("finished", true));
        assert!(urgency("finished", true) < urgency("working", false));
        assert!(urgency("working", false) < urgency("ready", false));
        assert!(urgency("finished", false) > urgency("ready", false));
    }

    #[test]
    fn maps_every_state_to_one_of_five_words() {
        assert_eq!(Five::of("starting", false), Five::Working);
        assert_eq!(Five::of("needs-approval", false), Five::Blocked);
        assert_eq!(Five::of("finished", true), Five::Done);
        assert_eq!(Five::of("finished", false), Five::Idle);
        assert_eq!(Five::of("", false), Five::Unknown);
    }

    #[test]
    fn lists_agents_by_urgency_without_shells_or_ended_ones() {
        let codex = json!({ "agentId": "codex", "startedAt": 0, "command": "codex" });
        let tabs = [
            info("a", json!({})),
            info(
                "b",
                json!({ "kind": "shell", "agentId": null, "runningAgent": codex }),
            ),
            info("c", json!({ "kind": "shell", "agentId": null })),
            info("d", json!({ "agentTopic": "Refactor the rail" })),
            info("e", json!({ "state": "exited" })),
        ];
        let status = HashMap::from([
            ("a".to_string(), status("working")),
            ("b".to_string(), status("waiting")),
            ("d".to_string(), status("needs-approval")),
        ]);
        let spaces = HashMap::from([("a".to_string(), "S1".to_string())]);
        let rows = agent_rows(tabs.iter(), &status, &spaces);
        let ids: Vec<&str> = rows.iter().map(|r| r.session_id.as_str()).collect();
        assert_eq!(ids, ["d", "b", "a"]);
        assert_eq!(rows[0].title, "Refactor the rail");
        assert_eq!(rows[1].agent, "codex");
        assert_eq!(space_five(&rows, "S1"), Some(Five::Working));
        assert_eq!(space_five(&rows, "S3"), None);
    }

    #[test]
    fn counts_work_in_progress() {
        let tabs = [
            info("a", json!({})),
            info(
                "b",
                json!({ "kind": "shell", "agentId": null, "phase": "executing" }),
            ),
            info("c", json!({ "kind": "shell", "agentId": null })),
        ];
        let status = HashMap::from([("a".to_string(), status("working"))]);
        assert_eq!(count_running(tabs.iter(), &status), (1, 1));
    }

    #[test]
    fn orders_worktrees_under_their_workspace_and_numbers_twins() {
        let spaces = [
            space("b", "/x/two", None, 2),
            space("a", "/x/app", None, 1),
            space("w", "/x/app-feature", Some("a"), 3),
            space("c", "/y/app", None, 4),
        ];
        let tree: Vec<(&str, usize)> = rail_tree(&spaces)
            .iter()
            .map(|(s, d)| (s.id.as_str(), *d))
            .collect();
        assert_eq!(tree, [("a", 0), ("w", 1), ("b", 0), ("c", 0)]);
        let names = unique_names(&spaces, &HashMap::new());
        assert_eq!(names["a"], "app");
        assert_eq!(names["c"], "app 2");
        let colors = space_colors(&spaces, 8);
        assert_eq!(colors.values().collect::<HashSet<_>>().len(), 4);
    }

    #[test]
    fn formats_elapsed_time() {
        assert_eq!(format_elapsed(7_400), "0:07");
        assert_eq!(format_elapsed(92_000), "1:32");
        assert_eq!(format_elapsed(3_725_000), "1:02:05");
        assert_eq!(format_elapsed(-5), "0:00");
    }
}
