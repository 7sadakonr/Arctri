//! What shows under an agent of the Agents list (`features/spaces/TeamRows.tsx`): the task list of its team, then one
//! row per teammate or subagent.
use super::Rail;
use crate::i18n::{t, tf};
use crate::ui::theme::{self, palette, sz};
use gpui::{div, prelude::*, AnyElement, Context, SharedString};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Deserialize)]
pub struct Member {
    id: Option<String>,
    name: String,
    #[serde(default)]
    state: Option<String>,
    activity: Option<String>,
    tool: Option<String>,
}

#[derive(Clone, Deserialize)]
pub struct Task {
    subject: String,
    owner: Option<String>,
    #[serde(default)]
    status: String,
}

#[derive(Default)]
pub struct Teams {
    members: HashMap<String, Vec<Member>>,
    tasks: HashMap<String, Vec<Task>>,
    open: HashSet<String>,
}

impl Teams {
    /// Takes `agent:team` and `agent:tasks`; says whether anything changed.
    pub fn take(&mut self, channel: &str, payload: &serde_json::Value) -> bool {
        let Some(id) = payload["sessionId"].as_str() else {
            return false;
        };
        fn list<T: serde::de::DeserializeOwned>(v: &serde_json::Value) -> Vec<T> {
            let mut all: Vec<T> = serde_json::from_value(v.clone()).unwrap_or_default();
            all.truncate(100);
            all
        }
        match channel {
            "agent:team" => {
                let members: Vec<Member> = list(&payload["members"]);
                if members.is_empty() {
                    self.members.remove(id);
                } else {
                    self.members.insert(id.to_string(), members);
                }
            }
            "agent:tasks" => {
                let tasks: Vec<Task> = list(&payload["tasks"]);
                if tasks.is_empty() {
                    self.tasks.remove(id);
                } else {
                    self.tasks.insert(id.to_string(), tasks);
                }
            }
            _ => return false,
        }
        true
    }

    pub fn keep(&mut self, open: impl Fn(&str) -> bool) {
        self.members.retain(|id, _| open(id));
        self.tasks.retain(|id, _| open(id));
        self.open.retain(|id| open(id));
    }
}

impl Rail {
    pub(super) fn team_rows(&self, session: &str, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = palette(cx);
        let mut out = Vec::new();
        let line = || {
            div()
                .w_full()
                .flex()
                .flex_none()
                .items_center()
                .gap(sz(6.0))
                .py(sz(2.0))
                .pr(sz(8.0))
                .pl(sz(28.0))
                .rounded(sz(theme::RADIUS_SM))
                .text_size(sz(11.0))
                .text_color(p.muted)
        };
        if let Some(tasks) = self.teams.tasks.get(session) {
            let done = tasks.iter().filter(|t| t.status == "completed").count();
            let open = self.teams.open.contains(session);
            let id = session.to_string();
            let params = [
                ("done", done.to_string()),
                ("total", tasks.len().to_string()),
            ];
            let label = tf(
                cx,
                "team.tasks",
                &[("done", &params[0].1), ("total", &params[1].1)],
            );
            out.push(
                line()
                    .id(SharedString::from(format!("tasks-{session}")))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .child(super::chevron(open, cx))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.teams.open.remove(&id) {
                            this.teams.open.insert(id.clone());
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
            );
            if open {
                for task in tasks {
                    let mark = match task.status.as_str() {
                        "completed" => "✓",
                        "in_progress" => "▸",
                        _ => "·",
                    };
                    out.push(
                        line()
                            .pl(sz(36.0))
                            .child(div().w(sz(12.0)).flex_none().child(mark))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .when(task.status == "completed", |s| s.line_through())
                                    .child(task.subject.clone()),
                            )
                            .children(task.owner.clone().map(|o| div().flex_none().child(o)))
                            .into_any_element(),
                    );
                }
            }
        }
        for (ix, member) in self
            .teams
            .members
            .get(session)
            .into_iter()
            .flatten()
            .enumerate()
        {
            let state = member.state.as_deref().unwrap_or_default();
            let asks = matches!(state, "needs-approval" | "waiting");
            let doing = match state {
                "needs-approval" => tf(
                    cx,
                    "team.asks",
                    &[("tool", member.tool.as_deref().unwrap_or_default())],
                ),
                "waiting" => t(cx, "team.waiting"),
                "idle" => t(cx, "team.idle"),
                _ => member.activity.clone().unwrap_or_default().into(),
            };
            let dot = match state {
                "working" => p.accent,
                "needs-approval" | "waiting" => p.warn,
                _ => p.subtle,
            };
            let (session_id, agent, name) =
                (session.to_string(), member.id.clone(), member.name.clone());
            out.push(
                line()
                    .id(SharedString::from(format!("member-{session}-{ix}")))
                    .py(sz(4.0))
                    .text_size(sz(12.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .child(div().size(sz(6.0)).flex_none().rounded_full().bg(dot))
                    .child(
                        div()
                            .flex_none()
                            .text_color(p.fg)
                            .child(member.name.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .when(asks, |s| s.text_color(p.warn))
                            .child(doing),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.store.update(cx, |store, cx| {
                            // the lead's workspace and tab come to the front first
                            store.activate(&session_id, window, cx);
                            if let Some(agent) = &agent {
                                store.arrange(
                                    |l| l.open_transcript(&session_id, agent, &name),
                                    window,
                                    cx,
                                );
                            }
                        });
                    }))
                    .into_any_element(),
            );
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_empty_team_takes_its_rows_away() {
        let mut teams = Teams::default();
        let member = json!({ "name": "a", "kind": "general", "state": "idle" });
        assert!(teams.take(
            "agent:team",
            &json!({ "sessionId": "s", "members": [member] })
        ));
        assert_eq!(teams.members["s"].len(), 1);
        assert!(teams.take("agent:team", &json!({ "sessionId": "s", "members": [] })));
        assert!(teams.members.is_empty());
        assert!(!teams.take("agent:team", &json!({ "members": [] })));
    }
}
