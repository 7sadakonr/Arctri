//! The attachments of an agent tab: added as `@path` references, followed on the screen, taken out again.
use super::attachments::{self as track, Tracked};
use super::session::now_ms;
use super::view::TerminalView;
use crate::platform::System;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags;
use arctri_core::types::AgentId;
use gpui::{AsyncApp, Context, WeakEntity};
use serde_json::{json, Value};
use std::time::Duration;

/// More than a message box holds; what is over it is not followed.
const MOST: usize = 50;

#[derive(Default)]
pub struct Attachments {
    pub list: Vec<Tracked>,
    next_id: u64,
    scheduled: bool,
    removing: bool,
    /// Until then the screen is watched for a placeholder although the list is empty.
    watch_until: i64,
    /// Which preview was asked for, how often and when.
    asked: Vec<(u32, u8, i64)>,
}

impl TerminalView {
    pub fn agent(&self) -> Option<AgentId> {
        self.pane.as_ref()?.info.agent_in_tab()
    }

    /// The rows of the screen as text.
    fn screen_lines(&self) -> Vec<String> {
        let emulator = self.session.emulator();
        let grid = emulator.term.grid();
        (0..grid.screen_lines())
            .map(|row| {
                let mut line = String::new();
                for col in 0..grid.columns() {
                    let cell = &grid[Line(row as i32)][Column(col)];
                    if !cell.flags.intersects(Flags::WIDE_CHAR_SPACER) {
                        line.push(cell.c);
                        line.extend(cell.zerowidth().unwrap_or_default());
                    }
                }
                line.trim_end().to_string()
            })
            .collect()
    }

    fn message_rows(&self, agent: AgentId) -> Vec<track::MessageRow> {
        let lines = self.screen_lines();
        let Some(start) = track::message_start(&lines, agent) else {
            return Vec::new();
        };
        let emulator = self.session.emulator();
        let grid = emulator.term.grid();
        let cursor = grid.cursor.point;
        let shown = emulator
            .term
            .mode()
            .contains(alacritty_terminal::term::TermMode::SHOW_CURSOR);
        (start..grid.screen_lines())
            .map(|row| track::MessageRow {
                cells: (0..grid.columns())
                    .filter_map(|col| {
                        let cell = &grid[Line(row as i32)][Column(col)];
                        (!cell.flags.intersects(Flags::WIDE_CHAR_SPACER)).then(|| {
                            let mut ch = cell.c.to_string();
                            ch.extend(cell.zerowidth().unwrap_or_default());
                            track::Cell {
                                x: col,
                                ch,
                                inverse: cell.flags.contains(Flags::INVERSE),
                            }
                        })
                    })
                    .collect(),
                cursor_x: (shown && cursor.line.0 == row as i32).then_some(cursor.column.0),
            })
            .collect()
    }

    /// Puts files into the agent's message as `@path` references and remembers them. Nothing is sent.
    pub fn attach_paths(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        let Some(pane) = &self.pane else {
            return;
        };
        let asked = pane.backend.call(
            "app:attachPaths",
            json!({ "sessionId": pane.info.id, "paths": paths }),
        );
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Value::Array(found))) = asked.await else {
                return;
            };
            let _ = this.update(cx, |view, cx| view.add_attachments(&found, cx));
        })
        .detach();
    }

    fn add_attachments(&mut self, found: &[Value], cx: &mut Context<Self>) {
        let before = self
            .agent()
            .map(|agent| track::placeholders_in(&self.screen_lines(), agent))
            .unwrap_or_default();
        let now = now_ms();
        let mut refs = Vec::new();
        for a in found {
            let Some(reference) = a["ref"].as_str() else {
                continue;
            };
            refs.push(reference.to_string());
            self.attachments.next_id += 1;
            let text = |key: &str| a[key].as_str().map(str::to_string);
            self.attachments.list.push(Tracked {
                id: self.attachments.next_id,
                reference: reference.to_string(),
                name: text("name").unwrap_or_default(),
                image: a["image"] == true,
                thumb: text("thumb"),
                src: text("src"),
                added_at: now,
                tokens_before: before.clone(),
                ..Tracked::default()
            });
        }
        let over = self.attachments.list.len().saturating_sub(MOST);
        self.attachments.list.drain(..over);
        if !refs.is_empty() {
            let text = format!("{} ", refs.join(" "));
            self.paste_now(&text, cx);
        }
        self.track_attachments(cx);
        cx.notify();
    }

    /// The agent was sent its own paste key: watch for the placeholder of the picture.
    pub fn watch_for_paste(&mut self, cx: &mut Context<Self>) {
        self.attachments.watch_until = now_ms() + 5000;
        self.track_attachments(cx);
    }

    /// Looks at the message box once the output has settled.
    pub fn track_attachments(&mut self, cx: &mut Context<Self>) {
        let idle = self.attachments.list.is_empty() && now_ms() > self.attachments.watch_until;
        if idle || self.attachments.scheduled {
            return;
        }
        self.attachments.scheduled = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(120))
                .await;
            let _ = this.update(cx, |view, cx| {
                view.attachments.scheduled = false;
                view.reconcile_attachments(cx);
            });
        })
        .detach();
    }

    fn reconcile_attachments(&mut self, cx: &mut Context<Self>) {
        let Some(agent) = self.agent() else {
            if !self.attachments.list.is_empty() {
                self.attachments.list.clear();
                cx.notify();
            }
            return;
        };
        // a removal moves the caret through the message: the list is left alone until it is done
        if self.attachments.removing {
            return;
        }
        let lines = self.screen_lines();
        let next = track::reconcile(
            &lines,
            &self.attachments.list,
            agent,
            now_ms(),
            &mut self.attachments.next_id,
        );
        if next != self.attachments.list {
            self.attachments.list = next;
            cx.notify();
        }
        if agent == AgentId::ClaudeCode {
            self.load_previews(cx);
        }
    }

    /// Claude Code saves a pasted picture as a file: its preview is taken from there.
    fn load_previews(&mut self, cx: &mut Context<Self>) {
        let Some(pane) = &self.pane else {
            return;
        };
        // the agent's own session names where it saves pasted pictures
        let agent_session = cx
            .global::<System>()
            .statuses
            .get(&pane.info.id)
            .and_then(|s| s.agent_session.clone());
        let now = now_ms();
        let wanted: Vec<u32> = self
            .attachments
            .list
            .iter()
            .filter(|a| a.image && a.thumb.is_none())
            .filter_map(track::number_of)
            .collect();
        self.attachments.asked.retain(|a| wanted.contains(&a.0));
        for n in wanted {
            match self.attachments.asked.iter_mut().find(|a| a.0 == n) {
                Some(a) if a.1 >= 17 || now - a.2 < 300 => continue,
                Some(a) => (a.1, a.2) = (a.1 + 1, now),
                None => self.attachments.asked.push((n, 1, now)),
            }
            let asked = pane.backend.call(
                "agent:pastedImage",
                json!({ "sessionId": pane.info.id, "n": n, "agentSessionId": agent_session }),
            );
            cx.spawn(async move |this, cx| {
                let Ok(Ok(found)) = asked.await else {
                    return;
                };
                let Some(thumb) = found["thumb"].as_str().map(str::to_string) else {
                    return;
                };
                let src = found["src"].as_str().map(str::to_string);
                let _ = this.update(cx, |view, cx| {
                    for a in &mut view.attachments.list {
                        if track::number_of(a) == Some(n) {
                            a.thumb = Some(thumb.clone());
                            a.src = src.clone();
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// Takes an attachment out of the message. The chip goes at once and comes back if the message cannot be
    /// changed safely; `failed` is told so.
    pub fn remove_attachment(
        &mut self,
        id: u64,
        failed: impl FnOnce(&mut gpui::App) + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.attachments.removing {
            return;
        }
        let Some(index) = self.attachments.list.iter().position(|a| a.id == id) else {
            return;
        };
        let Some(agent) = self.agent() else {
            self.attachments.list.remove(index);
            return cx.notify();
        };
        let item = self.attachments.list.remove(index);
        // the same file attached twice is in the message twice
        let occurrence = self.attachments.list[..index]
            .iter()
            .filter(|a| a.reference == item.reference)
            .count();
        self.attachments.removing = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let gone = remove(&this, &item, occurrence, agent, cx).await;
            let _ = this.update(cx, |view, cx| {
                view.attachments.removing = false;
                if gone != Some(true) {
                    let at = index.min(view.attachments.list.len());
                    view.attachments.list.insert(at, item);
                    cx.notify();
                }
            });
            if gone != Some(true) {
                cx.update(failed);
            }
        })
        .detach();
    }

    fn locate(&self, agent: AgentId, needle: &str, nth: usize) -> Option<track::Plan> {
        track::plan_removal(&self.message_rows(agent), needle, nth)
    }

    /// How many times `text` is in the message box now.
    fn count_in_message(&self, agent: AgentId, text: &str) -> usize {
        let needle: String = text.split_whitespace().collect();
        track::message_text(&self.screen_lines(), agent).map_or(0, |m| m.matches(&needle).count())
    }

    fn placeholders(&self, agent: AgentId) -> Vec<String> {
        track::placeholders_in(&self.screen_lines(), agent)
    }
}

/// Waits until `done` says so, at most `ms`.
async fn until(
    view: &WeakEntity<TerminalView>,
    ms: u64,
    cx: &mut AsyncApp,
    done: impl Fn(&TerminalView) -> bool,
) -> Option<bool> {
    let mut waited = 0;
    loop {
        if view.update(cx, |view, _| done(view)).ok()? {
            return Some(true);
        }
        if waited >= ms {
            return Some(false);
        }
        cx.background_executor()
            .timer(Duration::from_millis(30))
            .await;
        waited += 30;
    }
}

/// The caret is moved and looked at after every move, and Backspace is pressed only once it is seen right behind the
/// text. If anything is unclear nothing is deleted.
async fn remove(
    view: &WeakEntity<TerminalView>,
    item: &Tracked,
    occurrence: usize,
    agent: AgentId,
    cx: &mut AsyncApp,
) -> Option<bool> {
    let write = |data: String, cx: &mut AsyncApp| {
        view.update(cx, |view, _| view.session.write(data.as_bytes()))
            .ok()
    };
    // media of a banner: Esc clears what is attached without erasing the text
    if track::is_banner(item) {
        let token = item.token.clone()?;
        write("\x1b".into(), cx)?;
        return until(view, 1000, cx, |v| !v.placeholders(agent).contains(&token)).await;
    }
    let mut needles = vec![item.token.clone(), Some(item.reference.clone())];
    needles.dedup();
    for needle in needles.into_iter().flatten() {
        let is_token = item.token.as_deref() == Some(&needle);
        let nth = if is_token { 0 } else { occurrence };
        let locate = |cx: &mut AsyncApp| {
            view.update(cx, |view, _| view.locate(agent, &needle, nth))
                .ok()
                .flatten()
        };
        let Some(mut plan) = locate(cx) else {
            continue;
        };
        let mut stalls = 0;
        for _ in 0..100 {
            if plan.moves == 0 {
                break;
            }
            let before = plan.moves;
            // far away: most of the way at once; close by: one key at a time
            let keys = if before.abs() > 6 {
                before.abs() - 3
            } else {
                1
            };
            let key = if before > 0 { "\x1b[C" } else { "\x1b[D" };
            write(key.repeat(keys as usize), cx)?;
            until(view, 400, cx, |v| {
                v.locate(agent, &needle, nth).map(|p| p.moves) != Some(before)
            })
            .await?;
            if keys > 1 {
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
            }
            let next = locate(cx)?;
            // one key over a swallowed space shows no change; several in a row mean the caret is stuck
            if next.moves == before {
                stalls += 1;
                if stalls > 2 {
                    return Some(false);
                }
            } else {
                stalls = 0;
            }
            plan = next;
        }
        if plan.moves != 0 {
            return Some(false);
        }
        if !is_token {
            let had = view
                .update(cx, |view, _| view.count_in_message(agent, &needle))
                .ok()?;
            write("\x7f".repeat(plan.width), cx)?;
            return until(view, 1000, cx, |v| v.count_in_message(agent, &needle) < had).await;
        }
        // a placeholder is one unit for the agent: never a second Backspace
        write("\x7f".into(), cx)?;
        return until(view, 1000, cx, |v| {
            !v.screen_lines().iter().any(|l| l.contains(&needle))
        })
        .await;
    }
    Some(false)
}
