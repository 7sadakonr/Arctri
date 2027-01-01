//! What it takes to open a workspace's tabs again: port of `snapshot.ts`. The JSON is the one the old app saved.
//! A terminal itself cannot be saved, only where it was and what it ran.
use super::model::{file_key, session_key, Group, Layout, TabRef};
use super::tree::Node;
use arctri_core::types::ViaAlias;
use arctri_core::types::{AgentId, EnvPath, SessionInfo, SessionKind, SessionState, TitleSource};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentPane {
    pub adapter_id: AgentId,
    #[serde(default)]
    pub display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via_alias: Option<ViaAlias>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pane {
    /// The session id at the time (the tabs of the layout name it).
    pub id: String,
    pub profile_id: String,
    pub kind: SessionKind,
    #[serde(default)]
    pub title: String,
    pub title_source: TitleSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<EnvPath>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentPane>,
    /// What the shell ran when it was an agent started by hand (for the record; it is not typed again).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub v: u8,
    pub saved_at: i64,
    pub layout: Layout,
    pub panes: Vec<Pane>,
    /// The old app's side panel of this workspace; carried through untouched.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ui: Option<Value>,
    /// Set on the workspace that was in front when saved: its grid again, so that it comes back first.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window: Option<Layout>,
}

/// How a saved terminal comes back.
#[derive(Debug, PartialEq)]
pub enum Plan {
    /// The agent, resuming its last conversation.
    Agent,
    /// A shell, with a command to run in it.
    Shell { submit: Option<String> },
}

/// A word that can be typed back into a shell as it is.
fn is_alias_name(word: &str) -> bool {
    !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
}

/// An agent started through an alias goes back through that alias or not at all: the alias may use another account
/// or API, so opening the plain agent would send the conversation somewhere else.
pub fn restore_plan(pane: &Pane) -> Plan {
    let Some(agent) = &pane.agent else {
        return Plan::Shell { submit: None };
    };
    let Some(alias) = &agent.via_alias else {
        return Plan::Agent;
    };
    let submit = alias
        .name
        .as_deref()
        .filter(|name| is_alias_name(name))
        .map(|name| {
            let resume = if agent.adapter_id == AgentId::Codex {
                "resume --last"
            } else {
                "--continue"
            };
            format!("{name} {resume}")
        });
    Plan::Shell { submit }
}

fn display_name(agent: AgentId) -> &'static str {
    match agent {
        AgentId::ClaudeCode => "Claude Code",
        AgentId::Codex => "Codex",
        AgentId::Antigravity => "Antigravity",
    }
}

/// The pane of one session; none when it could not be opened again.
fn pane_of(s: &SessionInfo) -> Option<Pane> {
    if s.state == SessionState::Failed || (s.kind == SessionKind::Agent && s.agent_id.is_none()) {
        return None;
    }
    let mut pane = Pane {
        id: s.id.clone(),
        profile_id: s.profile_id.clone(),
        kind: s.kind,
        title: s.title.clone(),
        title_source: s.title_source,
        cwd: s.cwd.clone(),
        agent: None,
        command: None,
    };
    let agent = |adapter_id, via_alias| AgentPane {
        adapter_id,
        display_name: display_name(adapter_id).to_string(),
        model: None,
        via_alias,
    };
    if s.kind == SessionKind::Agent {
        pane.agent = s.agent_id.map(|id| agent(id, None));
    } else if let Some(running) = &s.running_agent {
        // an agent started by hand in a shell tab comes back like one started from the button
        pane.command = Some(running.command.clone());
        pane.agent = Some(agent(running.agent_id, running.via_alias.clone()));
    }
    Some(pane)
}

impl Layout {
    /// Drops the tabs `keep` refuses, closing the grid up.
    pub fn retain(&mut self, keep: impl Fn(&TabRef) -> bool) {
        let gone: Vec<String> = self
            .tabs
            .values()
            .filter(|t| !keep(t))
            .map(|t| t.key().to_string())
            .collect();
        for key in gone {
            self.close_tab(&key);
        }
    }

    /// Makes a layout read from disk consistent: every group of the tree has tabs that exist, every tab is in one
    /// group, sizes match their children and the focus is on a group.
    pub fn repair(&mut self) {
        fn walk(
            node: Node,
            groups: &BTreeMap<String, Group>,
            seen: &mut HashSet<String>,
        ) -> Option<Node> {
            match node {
                Node::Group { id } => {
                    let fresh = groups.contains_key(&id) && seen.insert(id.clone());
                    fresh.then_some(Node::Group { id })
                }
                Node::Split {
                    id,
                    dir,
                    children,
                    sizes,
                } => {
                    let count = children.len();
                    let good =
                        sizes.len() == count && sizes.iter().all(|s| s.is_finite() && *s > 0.0);
                    let mut kept = Vec::new();
                    let mut shares = Vec::new();
                    for (i, child) in children.into_iter().enumerate() {
                        if let Some(child) = walk(child, groups, seen) {
                            kept.push(child);
                            shares.push(if good { sizes[i] } else { 1.0 });
                        }
                    }
                    if kept.len() < 2 {
                        return kept.pop();
                    }
                    let sum: f32 = shares.iter().sum();
                    Some(Node::Split {
                        id,
                        dir,
                        children: kept,
                        sizes: shares.iter().map(|s| s / sum).collect(),
                    })
                }
            }
        }
        let mut placed = HashSet::new();
        for (id, g) in &mut self.groups {
            g.id.clone_from(id);
            g.tabs
                .retain(|k| self.tabs.contains_key(k) && placed.insert(k.clone()));
            if !g.tabs.contains(&g.active) {
                g.active = g.tabs.first().cloned().unwrap_or_default();
            }
        }
        self.tabs.retain(|k, t| placed.contains(k) && t.key() == k);
        for g in self.groups.values_mut() {
            g.tabs.retain(|k| self.tabs.contains_key(k));
        }
        self.groups.retain(|_, g| !g.tabs.is_empty());
        let mut seen = HashSet::new();
        self.root = self
            .root
            .take()
            .and_then(|r| walk(r, &self.groups, &mut seen));
        self.groups.retain(|id, _| seen.contains(id));
        let in_grid: HashSet<String> = self
            .groups
            .values()
            .flat_map(|g| g.tabs.iter().cloned())
            .collect();
        self.tabs.retain(|k, _| in_grid.contains(k));
        for g in self.groups.values_mut() {
            if !g.tabs.contains(&g.active) {
                g.active = g.tabs.first().cloned().unwrap_or_default();
            }
        }
        if !self.focused.as_ref().is_some_and(|f| seen.contains(f)) {
            self.focused = self.group_ids().into_iter().next();
        }
        if !self.zoomed.as_ref().is_some_and(|z| seen.contains(z)) {
            self.zoomed = None;
        }
    }

    /// The grid with its tabs pointing at the sessions opened for them (old id to new). A session that could not be
    /// opened takes its tabs with it, and the grid closes up.
    pub fn remap(&self, ids: &HashMap<String, String>) -> Layout {
        let mut rename: HashMap<String, String> = HashMap::new();
        let mut tabs = BTreeMap::new();
        let mut lost = Vec::new();
        for tab in self.tabs.values() {
            let old = tab.key().to_string();
            let Some(to) = ids.get(tab.session_id()) else {
                lost.push(old.clone());
                tabs.insert(old, tab.clone());
                continue;
            };
            let next = match tab {
                TabRef::Session { .. } => TabRef::session(to),
                TabRef::File(file) => {
                    let mut file = file.clone();
                    file.key = file_key(to, &file.rel);
                    file.session_id.clone_from(to);
                    TabRef::File(file)
                }
                TabRef::Transcript {
                    key,
                    agent_id,
                    title,
                    ..
                } => TabRef::Transcript {
                    key: key.clone(),
                    session_id: to.clone(),
                    agent_id: agent_id.clone(),
                    title: title.clone(),
                },
            };
            rename.insert(old, next.key().to_string());
            tabs.insert(next.key().to_string(), next);
        }
        let new_name = |k: &String| rename.get(k).unwrap_or(k).clone();
        let mut out = self.clone();
        out.tabs = tabs;
        for g in out.groups.values_mut() {
            g.tabs = g.tabs.iter().map(new_name).collect();
            g.active = new_name(&g.active);
        }
        for key in lost {
            out.close_tab(&key);
        }
        out
    }

    /// The layout with only the tabs of these sessions, and no transcripts (they are not saved).
    pub fn only(&self, sessions: &HashSet<&str>) -> Layout {
        let mut l = self.clone();
        l.retain(|t| !matches!(t, TabRef::Transcript { .. }) && sessions.contains(t.session_id()));
        l
    }

    /// Adds a terminal tab for a session the layout does not know, without taking the front.
    pub fn ensure_session(&mut self, id: &str) {
        if !self.tabs.contains_key(&session_key(id)) {
            self.insert_tab(TabRef::session(id), None, None, false);
        }
    }
}

/// The tabs of a workspace as they are now. Tabs of sessions that are not given (or have failed) are left out.
pub fn build(layout: &Layout, sessions: &[&SessionInfo], saved_at: i64) -> Snapshot {
    let panes: Vec<Pane> = sessions.iter().filter_map(|s| pane_of(s)).collect();
    let known: HashSet<&str> = panes.iter().map(|p| p.id.as_str()).collect();
    Snapshot {
        v: 1,
        saved_at,
        layout: layout.only(&known),
        panes,
        ui: None,
        window: None,
    }
}

fn layout_of(value: &Value) -> Option<Layout> {
    let tabs = value.get("tabs")?.as_object()?;
    value.get("groups")?.as_object()?;
    let mut rest = value.clone();
    rest["tabs"] = Value::Object(Default::default());
    let mut layout: Layout = serde_json::from_value(rest).ok()?;
    // one tab of a kind this version does not know must not lose the others
    layout.tabs = tabs
        .iter()
        .filter_map(|(k, v)| Some((k.clone(), serde_json::from_value(v.clone()).ok()?)))
        .collect();
    layout.repair();
    Some(layout)
}

/// A snapshot from storage; anything that does not look like one is refused rather than trusted.
pub fn parse(json: &str) -> Option<Snapshot> {
    let s: Value = serde_json::from_str(json).ok()?;
    if s.get("v")?.as_u64()? != 1 {
        return None;
    }
    let panes = s
        .get("panes")?
        .as_array()?
        .iter()
        .filter_map(|p| serde_json::from_value(p.clone()).ok())
        .collect();
    Some(Snapshot {
        v: 1,
        saved_at: s["savedAt"].as_i64().unwrap_or(0),
        layout: layout_of(s.get("layout")?)?,
        panes,
        ui: s.get("ui").cloned(),
        window: s.get("window").and_then(layout_of),
    })
}

/// Whether [`parse`] had to leave saved terminals out, so that saving over the JSON would lose them.
pub fn lost_panes(json: &str, parsed: &Snapshot) -> bool {
    serde_json::from_str::<Value>(json)
        .ok()
        .and_then(|s| s.get("panes")?.as_array().map(Vec::len))
        .is_some_and(|saved| saved > parsed.panes.len())
}

#[cfg(test)]
mod tests;
