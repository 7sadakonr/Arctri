//! What a teammate or subagent said and did (`features/transcript/TranscriptView.tsx`), read while it is on screen.
use super::theme::{self, palette, sz};
use crate::backend::Backend;
use crate::i18n::t;
use gpui::{
    div, list, prelude::*, px, AnyElement, Context, FocusHandle, Focusable, ListAlignment,
    ListState, SharedString, Window,
};
use serde_json::{json, Value};
use std::time::Duration;

/// The most entries kept; older ones are dropped.
const MOST: usize = 2000;
/// The most characters of one entry that are drawn.
const LONGEST: usize = 20_000;

#[derive(Clone, PartialEq, Debug)]
enum Entry {
    Text {
        user: bool,
        text: SharedString,
    },
    Tool {
        name: SharedString,
        summary: SharedString,
    },
    Result(SharedString),
}

fn parse(entries: &Value) -> Vec<Entry> {
    let text = |v: &Value| -> SharedString {
        let s = v.as_str().unwrap_or_default();
        s.chars().take(LONGEST).collect::<String>().into()
    };
    let all = entries.as_array().map(Vec::as_slice).unwrap_or_default();
    all[all.len().saturating_sub(MOST)..]
        .iter()
        .filter_map(|e| match e["type"].as_str()? {
            "text" => Some(Entry::Text {
                user: e["role"] == "user",
                text: text(&e["text"]),
            }),
            "tool" => Some(Entry::Tool {
                name: text(&e["name"]),
                summary: text(&e["summary"]),
            }),
            "result" => Some(Entry::Result(text(&e["text"]))),
            _ => None,
        })
        .collect()
}

pub struct TranscriptView {
    pub focus_handle: FocusHandle,
    entries: Vec<Entry>,
    list: ListState,
    /// `None` until the first answer; then whether the transcript is there.
    there: Option<bool>,
}

impl TranscriptView {
    pub fn new(backend: Backend, session: String, agent: String, cx: &mut Context<Self>) -> Self {
        // ends when the tab is closed and the view with it
        cx.spawn(async move |this, cx| {
            let mut since: Option<Value> = None;
            loop {
                let mut asked = json!({ "sessionId": session, "agentId": agent });
                if let Some(since) = &since {
                    asked["since"] = since.clone();
                }
                let answer = backend.call("agentTranscript:read", asked).await;
                let Ok(Ok(found)) = answer else {
                    return;
                };
                since = found.get("mtime").cloned();
                if this.update(cx, |view, cx| view.take(&found, cx)).is_err() {
                    return;
                }
                cx.background_executor().timer(Duration::from_secs(1)).await;
            }
        })
        .detach();
        Self {
            focus_handle: cx.focus_handle(),
            entries: Vec::new(),
            list: ListState::new(0, ListAlignment::Bottom, px(400.0)),
            there: None,
        }
    }

    fn take(&mut self, found: &Value, cx: &mut Context<Self>) {
        if found.is_null() {
            if self.there != Some(false) {
                self.there = Some(false);
                cx.notify();
            }
            return;
        }
        let first = self.there != Some(true);
        self.there = Some(true);
        if found["changed"] == false {
            if first {
                cx.notify();
            }
            return;
        }
        let next = parse(&found["entries"]);
        let old = self.entries.len();
        // new entries at the end keep the place of someone reading further up
        if next.len() >= old && next[..old] == self.entries[..] {
            self.list.splice(old..old, next.len() - old);
        } else {
            self.list.reset(next.len());
        }
        self.entries = next;
        cx.notify();
    }

    fn entry(&self, ix: usize, cx: &gpui::App) -> AnyElement {
        let p = palette(cx);
        let row = div().w_full().px(sz(14.0)).py(sz(4.0));
        let Some(entry) = self.entries.get(ix) else {
            return row.into_any_element();
        };
        match entry {
            Entry::Text { user, text } => row
                .child(div().text_size(sz(11.0)).text_color(p.subtle).child(t(
                    cx,
                    if *user {
                        "transcript.you"
                    } else {
                        "transcript.agent"
                    },
                )))
                .child(
                    div()
                        .text_size(sz(13.0))
                        .text_color(p.fg)
                        .when(*user, |s| {
                            s.px(sz(10.0))
                                .py(sz(6.0))
                                .rounded(sz(theme::RADIUS_SM))
                                .bg(p.surface)
                        })
                        .child(text.clone()),
                ),
            Entry::Tool { name, summary } => row.child(
                div()
                    .flex()
                    .gap(sz(8.0))
                    .font_family(theme::FONT_MONO)
                    .text_size(sz(11.5))
                    .text_color(p.muted)
                    .child(div().flex_none().text_color(p.accent).child(name.clone()))
                    .child(div().min_w_0().truncate().child(summary.clone())),
            ),
            Entry::Result(text) => row.child(
                div()
                    .pl(sz(10.0))
                    .border_l_2()
                    .border_color(p.border)
                    .font_family(theme::FONT_MONO)
                    .text_size(sz(11.5))
                    .text_color(p.subtle)
                    .max_h(sz(160.0))
                    .overflow_hidden()
                    .child(text.clone()),
            ),
        }
        .into_any_element()
    }
}

impl Focusable for TranscriptView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for TranscriptView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let note = match self.there {
            None => Some("viewer.loading"),
            Some(false) => Some("transcript.gone"),
            Some(true) if self.entries.is_empty() => Some("transcript.empty"),
            Some(true) => None,
        };
        let root = div()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus_handle);
        if let Some(note) = note {
            return root
                .items_center()
                .justify_center()
                .text_size(sz(12.5))
                .text_color(p.muted)
                .child(div().px(sz(16.0)).text_center().child(t(cx, note)));
        }
        let view = cx.entity();
        root.child(
            list(self.list.clone(), move |ix, _, cx| {
                view.read(cx).entry(ix, cx)
            })
            .flex_1()
            .min_h_0()
            .w_full(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_of_unknown_kinds_are_left_out_and_the_oldest_dropped() {
        let entries = json!([
            { "type": "text", "role": "user", "text": "go" },
            { "type": "new-kind" },
            { "type": "tool", "name": "Bash", "summary": "ls" },
        ]);
        assert_eq!(parse(&entries).len(), 2);
        let many: Vec<Value> = (0..MOST + 5)
            .map(|i| json!({ "type": "result", "text": i.to_string() }))
            .collect();
        let kept = parse(&Value::Array(many));
        assert_eq!(kept.len(), MOST);
        assert_eq!(kept[0], Entry::Result("5".into()));
    }
}
