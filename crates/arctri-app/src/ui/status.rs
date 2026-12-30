//! What a tab's status is and how it is drawn (`shared/agents/tab-status.ts`, `StatusIndicator.tsx`,
//! `TabTooltip.tsx`): one rule and one mark for the tabs, the agent bar, the bell, the palette and the Agents column.
use super::components::icon;
use super::theme::{palette, sz};
use crate::i18n::{t, tf};
use crate::platform::{system, AgentState};
use arctri_core::types::{IntegrationStatus, SessionKind};
use arctri_core::types::{SessionInfo, SessionState, ShellPhase, TitleSource};
use gpui::{div, prelude::*, radians, svg, AnyElement, App, SharedString, Transformation};
use std::cell::Cell;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TabStatus {
    Starting,
    Ready,
    Running,
    Working,
    Waiting,
    Approval,
    Finished,
    Error,
    Unknown,
    Exited,
}

impl TabStatus {
    pub fn key(self) -> &'static str {
        match self {
            Self::Starting => "agent.state.starting",
            Self::Ready => "agent.state.ready",
            Self::Running => "agent.state.running",
            Self::Working => "agent.state.working",
            Self::Waiting => "agent.state.waiting",
            Self::Approval => "agent.state.approval",
            Self::Finished => "agent.state.finished",
            Self::Error => "agent.state.error",
            Self::Unknown => "agent.state.unknown",
            Self::Exited => "agent.state.exited",
        }
    }

    /// Where the bell lists it, or `None` when it has nothing to tell the person.
    pub fn attention_rank(self) -> Option<u8> {
        match self {
            Self::Approval => Some(0),
            Self::Waiting => Some(1),
            Self::Finished => Some(2),
            Self::Error => Some(3),
            _ => None,
        }
    }

    /// An open request: it stays until the agent moves on, seen or not.
    pub fn unresolved(self) -> bool {
        matches!(self, Self::Approval | Self::Waiting)
    }
}

/// The one place that turns session facts into what a tab shows. Agent states come from evidence only (hooks, the
/// process); with none, an agent tab is `Unknown`.
pub fn tab_status(info: &SessionInfo, agent: Option<&str>) -> TabStatus {
    let code = info.exit.as_ref().and_then(|e| e.code).unwrap_or(0);
    match info.state {
        SessionState::Failed => return TabStatus::Error,
        SessionState::Exited if code != 0 => return TabStatus::Error,
        SessionState::Exited => return TabStatus::Exited,
        _ => {}
    }
    let starting = info.state == SessionState::Starting;
    if info.kind == SessionKind::Agent || info.running_agent.is_some() {
        if starting {
            return TabStatus::Starting;
        }
        return match agent {
            Some("starting") => TabStatus::Starting,
            Some("ready") => TabStatus::Ready,
            Some("working") => TabStatus::Working,
            Some("waiting") => TabStatus::Waiting,
            Some("needs-approval") => TabStatus::Approval,
            Some("finished") => TabStatus::Finished,
            _ => TabStatus::Unknown,
        };
    }
    if starting || info.integration == IntegrationStatus::Pending {
        TabStatus::Starting
    } else if info.phase == ShellPhase::Executing {
        TabStatus::Running
    } else {
        TabStatus::Ready
    }
}

/// What the core last said about the agent of a session.
pub fn agent_state<'a>(id: &str, cx: &'a App) -> Option<&'a AgentState> {
    system(cx).statuses.get(id)
}

/// The status of a session, and whether it holds news nobody has seen. `output` is a shell's own unread mark.
pub fn of(info: &SessionInfo, output: bool, cx: &App) -> (TabStatus, bool) {
    let agent = agent_state(&info.id, cx);
    let status = tab_status(info, agent.map(|a| a.state.as_str()));
    let unread = if info.agent_in_tab().is_some() {
        agent.is_some_and(|a| a.unread)
    } else {
        output
    };
    (status, unread)
}

/// An unknown caused by a setup that cannot report reads "Status tracking unavailable", not a vague "Unknown".
pub fn label_key(status: TabStatus, reason: Option<&str>) -> &'static str {
    match reason {
        Some(r) if status == TabStatus::Unknown && r.starts_with("no-hooks") => {
            "agent.state.unavailable"
        }
        _ => status.key(),
    }
}

pub fn label(info: &SessionInfo, status: TabStatus, cx: &App) -> SharedString {
    let reason = agent_state(&info.id, cx).and_then(|a| a.reason.as_deref());
    t(cx, label_key(status, reason))
}

/// The name a session goes by: the person's own name wins, else what the agent is doing now, else the subject of
/// its conversation, else the tab's title.
pub fn tab_label(info: &SessionInfo) -> &str {
    if info.title_source == TitleSource::User {
        return &info.title;
    }
    let told = info.agent_activity.as_ref().or(info.agent_topic.as_ref());
    told.map(String::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&info.title)
}

/// The lines of a session's tooltip.
pub fn details(info: &SessionInfo, cx: &App) -> SharedString {
    let agent = agent_state(&info.id, cx);
    let (status, _) = of(info, false, cx);
    let id = info.agent_in_tab();
    let mut lines: Vec<String> = Vec::new();
    lines.push(match id {
        Some(id) => crate::terminal::attachments::meta(id).name.to_string(),
        None => info
            .title
            .split(" · ")
            .next()
            .unwrap_or_default()
            .to_string(),
    });
    let state = label(info, status, cx);
    lines.push(tf(cx, "tooltip.status", &[("state", &state)]).to_string());
    if id.is_some() {
        let name = tab_label(info);
        lines.push(tf(cx, "tooltip.session", &[("name", name)]).to_string());
        if name != info.title {
            let other = info.agent_topic.as_deref().filter(|topic| *topic != name);
            lines.push(other.unwrap_or(&info.title).to_string());
        }
    }
    let live = !matches!(
        status,
        TabStatus::Exited | TabStatus::Error | TabStatus::Starting
    );
    if let Some(agent) = agent.filter(|a| live && a.since > 0) {
        let now = super::git::now_secs() as i64 * 1000;
        let time = super::rail::format_elapsed(now - agent.since);
        lines.push(tf(cx, "tooltip.elapsed", &[("time", &time)]).to_string());
    }
    if status == TabStatus::Approval {
        lines.push(t(cx, "tooltip.actionInTerminal").to_string());
    } else if id.is_some() && matches!(status, TabStatus::Unknown | TabStatus::Starting) {
        lines.push(match agent.and_then(|a| a.reason.as_deref()) {
            Some(reason) => t(cx, &format!("tooltip.reason.{reason}")).to_string(),
            None => t(cx, "tooltip.noEventsYet").to_string(),
        });
    }
    if id == Some(arctri_core::types::AgentId::Codex)
        && !matches!(status, TabStatus::Unknown | TabStatus::Starting)
    {
        lines.push(t(cx, "tooltip.codexLimit").to_string());
    }
    if let Some(agent) = agent.filter(|a| !a.source.is_empty() && a.source != "pty") {
        let source = t(cx, &format!("agent.source.{}", agent.source));
        let confidence = t(cx, &format!("agent.confidence.{}", agent.confidence));
        lines.push(
            tf(
                cx,
                "tooltip.source",
                &[("source", &source), ("confidence", &confidence)],
            )
            .to_string(),
        );
    }
    if let Some(cwd) = &info.cwd {
        lines.push(cwd.path().to_string());
    }
    lines.join("\n").into()
}

// The spinners turn in steps on one slow clock: an animation that asks for every frame would redraw the window
// all the time a command runs. The clock stops when no spinner was drawn since its last tick.
const STEPS: u8 = 12;
thread_local! {
    static STEP: Cell<u8> = const { Cell::new(0) };
    static DRAWN: Cell<bool> = const { Cell::new(false) };
    static TICKING: Cell<bool> = const { Cell::new(false) };
}

/// The angle of the spinners now, in radians.
fn turn(cx: &App) -> f32 {
    DRAWN.set(true);
    if !TICKING.replace(true) {
        let cx = cx.to_async();
        cx.foreground_executor()
            .clone()
            .spawn(async move {
                #[cfg(not(test))]
                let still = reduced_motion();
                // the system's setting cannot be changed for a test
                #[cfg(test)]
                let still = STILL.get();
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(100))
                        .await;
                    if still || !DRAWN.replace(false) {
                        break;
                    }
                    STEP.set((STEP.get() + 1) % STEPS);
                    cx.update(|cx| cx.refresh_windows());
                }
                // with reduced motion the clock is not asked for again for a while
                if still {
                    cx.background_executor().timer(Duration::from_secs(5)).await;
                }
                TICKING.set(false);
            })
            .detach();
    }
    f32::from(STEP.get()) / f32::from(STEPS) * std::f32::consts::TAU
}

#[cfg(target_os = "macos")]
pub(crate) fn reduced_motion() -> bool {
    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    let Some(class) = AnyClass::get(c"NSWorkspace") else {
        return false;
    };
    // SAFETY: both are property getters of AppKit, asked on the main thread
    unsafe {
        let shared: *mut AnyObject = msg_send![class, sharedWorkspace];
        if shared.is_null() {
            return false;
        }
        let on: Bool = msg_send![shared, accessibilityDisplayShouldReduceMotion];
        on.as_bool()
    }
}

#[cfg(all(not(target_os = "macos"), not(test)))]
pub(crate) fn reduced_motion() -> bool {
    false
}

/// One status mark in a fixed box, so that a change never moves what is next to it.
pub fn indicator(status: TabStatus, unread: bool, cx: &App) -> AnyElement {
    let p = palette(cx);
    let spinner = |color| {
        let angle = turn(cx);
        svg()
            .path("icons/loader-circle.svg")
            .size(sz(13.0))
            .flex_none()
            .text_color(color)
            .with_transformation(Transformation::rotate(radians(angle)))
            .into_any_element()
    };
    let dot = |color| {
        div()
            .size(sz(7.0))
            .flex_none()
            .rounded_full()
            .bg(color)
            .into_any_element()
    };
    let glyph = |name, color| icon(name, 13.0, color).into_any_element();
    let mark = match status {
        TabStatus::Starting => spinner(p.muted),
        TabStatus::Running | TabStatus::Working => spinner(p.accent),
        TabStatus::Ready => dot(p.ok),
        TabStatus::Exited => dot(p.subtle),
        TabStatus::Waiting => glyph("message-circle", p.warn),
        TabStatus::Approval => glyph("shield-alert", p.warn),
        TabStatus::Finished => glyph("circle-check", p.ok),
        TabStatus::Error => glyph("circle-x", p.danger),
        TabStatus::Unknown => glyph("circle-question-mark", p.muted),
    };
    div()
        .relative()
        .size(sz(14.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(mark)
        .when(unread, |s| {
            s.child(
                div()
                    .absolute()
                    .top(sz(-2.0))
                    .right(sz(-2.0))
                    .size(sz(6.0))
                    .rounded_full()
                    .bg(p.accent),
            )
        })
        .into_any_element()
}

#[cfg(test)]
thread_local! {
    static STILL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
mod tests {

    /// The clock of the spinners, asked for as a drawn spinner asks for it, over one second.
    fn spin(still: bool, cx: &mut gpui::TestAppContext) -> u8 {
        STILL.set(still);
        let from = STEP.get();
        for _ in 0..10 {
            cx.update(|cx| {
                turn(cx);
            });
            cx.run_until_parked();
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(100));
            cx.run_until_parked();
        }
        STEP.get() - from
    }

    #[gpui::test]
    fn spinners_turn_and_stop_with_reduced_motion(cx: &mut gpui::TestAppContext) {
        assert_eq!(spin(true, cx), 0);
        // the still clock is asked for again only after a while
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(5));
        cx.run_until_parked();
        assert!(spin(false, cx) >= 5);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_system_answers_whether_motion_is_reduced() {
        // a wrong signature of the message panics in a debug build
        let _ = reduced_motion();
    }
    use super::*;
    use serde_json::json;

    fn info(kind: &str, state: &str, phase: &str, integration: &str) -> SessionInfo {
        serde_json::from_value(json!({
            "id": "s", "title": "zsh · proj", "titleSource": "auto", "profileId": "p",
            "env": { "kind": "local" }, "shell": "zsh", "kind": kind, "presentation": "blocks",
            "integration": integration, "phase": phase, "pid": 1, "state": state, "nonce": "n",
            "createdAt": 0
        }))
        .unwrap()
    }

    #[test]
    fn a_shell_tab_is_starting_ready_or_running() {
        let status = |s, p, i| tab_status(&info("shell", s, p, i), None);
        assert_eq!(status("starting", "editing", "active"), TabStatus::Starting);
        assert_eq!(status("running", "editing", "pending"), TabStatus::Starting);
        assert_eq!(status("running", "editing", "active"), TabStatus::Ready);
        assert_eq!(status("running", "executing", "active"), TabStatus::Running);
        assert_eq!(status("failed", "editing", "active"), TabStatus::Error);
        assert_eq!(status("exited", "editing", "active"), TabStatus::Exited);
    }

    #[test]
    fn an_agent_tab_without_evidence_is_unknown_and_keeps_every_state_the_core_knows() {
        let agent = info("agent", "running", "executing", "active");
        assert_eq!(tab_status(&agent, None), TabStatus::Unknown);
        for (state, shown) in [
            ("starting", TabStatus::Starting),
            ("ready", TabStatus::Ready),
            ("working", TabStatus::Working),
            ("waiting", TabStatus::Waiting),
            ("needs-approval", TabStatus::Approval),
            ("finished", TabStatus::Finished),
            ("unknown", TabStatus::Unknown),
        ] {
            assert_eq!(tab_status(&agent, Some(state)), shown, "{state}");
        }
        assert_eq!(
            label_key(TabStatus::Unknown, Some("no-hooks-shell")),
            "agent.state.unavailable"
        );
        assert_eq!(
            label_key(TabStatus::Unknown, Some("interrupted")),
            "agent.state.unknown"
        );
        assert_eq!(
            label_key(TabStatus::Working, Some("no-hooks-shell")),
            "agent.state.working"
        );
    }
}
