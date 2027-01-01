//! The bar under an agent's terminal: `src/renderer/features/agents/AgentBar.tsx`.
use super::attachment_preview;
use super::components::{agent_logo, button, icon, Kind};
use super::status;
use super::theme::{self, palette, sz};
use crate::i18n::{t, tf};
use crate::platform::System;
use crate::terminal::attachments::{self, meta, Tracked};
use crate::terminal::view::{AgentAction, TermEvent, TerminalView};
use arctri_core::types::{AgentId, SessionState};
use gpui::{
    div, img, prelude::*, Anchor, Context, Entity, Focusable, Image, ObjectFit, SharedString,
    StyledImage, Subscription, WeakEntity, Window,
};
use gpui_component::button::Button;
use gpui_component::input::{Enter, Escape, Textarea, TextareaState};
use gpui_component::menu::{DropdownMenu, PopupMenu, PopupMenuItem};
use gpui_component::tooltip::Tooltip;
use gpui_component::{Icon, Sizable};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

/// The most changed files a menu lists.
const LISTED: usize = 100;

#[derive(Clone)]
struct Changed {
    path: String,
    added: u64,
    deleted: u64,
}

#[derive(Default)]
struct Changes {
    files: Vec<Changed>,
    count: usize,
    added: u64,
    deleted: u64,
}

pub struct AgentBar {
    pane: WeakEntity<TerminalView>,
    rich: Entity<TextareaState>,
    rich_open: bool,
    changes: Changes,
    notice: Option<SharedString>,
    /// Decoded previews, by attachment id and the length of its data.
    thumbs: Vec<(u64, usize, Arc<Image>)>,
    _watch: Subscription,
}

fn emit(pane: &WeakEntity<TerminalView>, event: TermEvent, cx: &mut gpui::App) {
    let _ = pane.update(cx, |_, cx| cx.emit(event));
}

/// Types a command into the agent and presses Enter once it has it.
fn command(pane: &WeakEntity<TerminalView>, text: &str, cx: &mut gpui::App) {
    let text = text.to_string();
    let _ = pane.update(cx, |view, cx| {
        view.input(text.as_bytes(), cx);
        cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(60))
                .await;
            let _ = view.update(cx, |view, cx| view.input(b"\r", cx));
        })
        .detach();
    });
}

impl AgentBar {
    pub fn new(pane: Entity<TerminalView>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let rich = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 8)
                .submit_on_enter(true)
                .placeholder(t(cx, "agent.richPlaceholder"))
        });
        let watch = cx.observe(&pane, |_, _, cx| cx.notify());
        let pane = pane.downgrade();
        // the changed files follow the agent's work while the tab is on screen
        cx.spawn(async move |this, cx| loop {
            let Ok(asked) = this.update(cx, |bar, cx| {
                let view = bar.pane.upgrade()?;
                let view = view.read(cx);
                let info = view.info()?;
                view.visible.then(|| {
                    view.backend()
                        .map(|b| b.call("git:changes", json!({ "sessionId": info.id })))
                })?
            }) else {
                return;
            };
            if let Some(Ok(Ok(found))) = match asked {
                Some(asked) => Some(asked.await),
                None => None,
            } {
                if this.update(cx, |bar, cx| bar.changed(&found, cx)).is_err() {
                    return;
                }
            }
            cx.background_executor().timer(Duration::from_secs(3)).await;
        })
        .detach();
        Self {
            pane,
            rich,
            rich_open: false,
            changes: Changes::default(),
            notice: None,
            thumbs: Vec::new(),
            _watch: watch,
        }
    }

    fn changed(&mut self, found: &Value, cx: &mut Context<Self>) {
        let all = found["files"].as_array();
        let next = Changes {
            count: all.map_or(0, Vec::len),
            files: all
                .into_iter()
                .flatten()
                .take(LISTED)
                .filter_map(|f| {
                    Some(Changed {
                        path: f["path"].as_str()?.to_string(),
                        added: f["added"].as_u64().unwrap_or(0),
                        deleted: f["deleted"].as_u64().unwrap_or(0),
                    })
                })
                .collect(),
            added: found["added"].as_u64().unwrap_or(0),
            deleted: found["deleted"].as_u64().unwrap_or(0),
        };
        let same = (self.changes.count, self.changes.added, self.changes.deleted)
            == (next.count, next.added, next.deleted);
        self.changes = next;
        if !same {
            cx.notify();
        }
    }

    pub fn toggle_rich(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.rich_open = !self.rich_open;
        if self.rich_open {
            self.rich.update(cx, |state, cx| state.focus(window, cx));
        } else if let Some(view) = self.pane.upgrade() {
            let focus = view.read(cx).focus_handle.clone();
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.rich.read(cx).value().to_string();
        if text.trim().is_empty() {
            return;
        }
        let _ = self.pane.update(cx, |view, cx| {
            view.paste_now(&text, cx);
            cx.spawn(async move |view, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                let _ = view.update(cx, |view, cx| view.input(b"\r", cx));
            })
            .detach();
        });
        self.rich
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.toggle_rich(window, cx);
    }

    fn attach(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        let pane = self.pane.clone();
        cx.spawn(async move |_, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let paths = paths
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect();
            let _ = pane.update(cx, |view, cx| view.attach_paths(paths, cx));
        })
        .detach();
    }

    fn remove(&mut self, id: u64, cx: &mut Context<Self>) {
        self.notice = None;
        let bar = cx.weak_entity();
        let _ = self.pane.update(cx, |view, cx| {
            view.remove_attachment(
                id,
                move |cx| {
                    let _ = bar.update(cx, |bar, cx| {
                        bar.notice = Some(t(cx, "agent.attachmentRemoveFailed"));
                        cx.notify();
                    });
                },
                cx,
            );
        });
        cx.notify();
    }

    fn attachment_chips(
        &mut self,
        list: &[Tracked],
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let p = palette(cx);
        self.thumbs
            .retain(|(id, ..)| list.iter().any(|a| a.id == *id));
        for a in list {
            let Some(data) = &a.thumb else { continue };
            if !self.thumbs.iter().any(|t| t.0 == a.id && t.1 == data.len()) {
                self.thumbs.retain(|t| t.0 != a.id);
                if let Some(image) = attachment_preview::decode(data, 2_000_000) {
                    self.thumbs.push((a.id, data.len(), image));
                }
            }
        }
        list.iter()
            .map(|a| {
                let id = a.id;
                let label = match attachments::number_of(a) {
                    Some(n) if a.name.starts_with("Image #") => format!("Image #{n}"),
                    _ => a.name.clone(),
                };
                let thumb = self.thumbs.iter().find(|t| t.0 == id).map(|t| t.2.clone());
                let src = a.src.clone();
                let title = match attachments::number_of(a) {
                    Some(n) => format!("#{n} · {}", a.name),
                    None => a.name.clone(),
                };
                let reference = a.reference.clone();
                // a picture is shown large here; any other file is opened in its own app
                let hint = match (&thumb, &src) {
                    (Some(_), _) => Some("agent.attachmentPreview"),
                    (None, Some(_)) => Some("agent.attachmentOpenHint"),
                    (None, None) => None,
                };
                let tip: Option<(SharedString, SharedString)> = hint.map(|key| {
                    let name = if thumb.is_some() { &a.name } else { &reference };
                    (name.clone().into(), t(cx, key))
                });
                let shown = thumb.clone();
                div()
                    .id(("attachment", id as usize))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(sz(6.0))
                    .h(sz(26.0))
                    .px(sz(6.0))
                    .rounded(sz(theme::RADIUS_XS))
                    .border_1()
                    .border_color(p.border)
                    .bg(p.surface)
                    .map(|s| match thumb.clone() {
                        Some(image) => s.child(img(image).size(sz(20.0)).rounded(sz(4.0))),
                        None => {
                            s.child(icon(if a.image { "image" } else { "file" }, 13.0, p.muted))
                        }
                    })
                    .child(
                        div()
                            .max_w(sz(180.0))
                            .truncate()
                            .text_size(sz(11.5))
                            .child(SharedString::from(label)),
                    )
                    .when_some(tip, |s, (name, hint)| {
                        s.tooltip(move |window, cx| {
                            let (shown, name, hint) = (shown.clone(), name.clone(), hint.clone());
                            Tooltip::element(move |_, _| {
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(sz(4.0))
                                    .when_some(shown.clone(), |s, image| {
                                        s.child(
                                            img(image)
                                                .max_w(sz(320.0))
                                                .h(sz(200.0))
                                                .object_fit(ObjectFit::ScaleDown),
                                        )
                                    })
                                    .child(name.clone())
                                    .child(
                                        div().text_size(sz(10.0)).opacity(0.7).child(hint.clone()),
                                    )
                            })
                            .build(window, cx)
                        })
                    })
                    .when(hint.is_some(), |s| {
                        s.cursor_pointer()
                            .on_click(cx.listener(move |bar, _, window, cx| match (&thumb, &src) {
                                (Some(thumb), src) => {
                                    let backend = bar
                                        .pane
                                        .upgrade()
                                        .and_then(|v| v.read(cx).backend().cloned());
                                    attachment_preview::open(
                                        title.clone(),
                                        reference.clone(),
                                        thumb.clone(),
                                        src.clone(),
                                        backend,
                                        window,
                                        cx,
                                    )
                                }
                                (None, Some(src)) => cx.open_with_system(std::path::Path::new(src)),
                                (None, None) => {}
                            }))
                    })
                    .child(
                        div()
                            .id(("detach", id as usize))
                            .cursor_pointer()
                            .rounded_full()
                            .hover(|s| s.bg(p.hover))
                            .child(icon("x", 12.0, p.muted))
                            .on_click(cx.listener(move |bar, _, _, cx| {
                                cx.stop_propagation();
                                bar.remove(id, cx);
                            })),
                    )
                    .into_any_element()
            })
            .collect()
    }

    fn changes_button(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if self.changes.count == 0 {
            return None;
        }
        let label = tf(
            cx,
            "agent.changes",
            &[("n", &self.changes.count.to_string())],
        );
        let p = palette(cx);
        let (ok, danger) = (p.ok, p.danger);
        let counts = move |added: u64, deleted: u64| {
            div()
                .flex()
                .gap(sz(6.0))
                .child(div().text_color(ok).child(format!("+{added}")))
                .child(div().text_color(danger).child(format!("−{deleted}")))
        };
        let summary = counts(self.changes.added, self.changes.deleted);
        let files = self.changes.files.clone();
        let pane = self.pane.clone();
        Some(
            Button::new("agent-changes")
                .outline()
                .small()
                .icon(Icon::default().path(SharedString::from("icons/file-diff.svg")))
                .child(label)
                .child(summary)
                .dropdown_caret(true)
                .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu: PopupMenu, _, _| {
                    files.iter().fold(menu.scrollable(true), |menu, f| {
                        let pane = pane.clone();
                        let rel = f.path.clone();
                        let (path, added, deleted) = (f.path.clone(), f.added, f.deleted);
                        let row = PopupMenuItem::element(move |_, _| {
                            div()
                                .flex()
                                .gap(sz(12.0))
                                .child(path.clone())
                                .child(counts(added, deleted))
                        });
                        menu.item(row.on_click(move |_, _, cx| {
                            let rel = rel.clone();
                            emit(&pane, TermEvent::OpenChange(rel), cx);
                        }))
                    })
                }),
        )
    }

    fn commands_button(&self, agent: AgentId, cx: &mut Context<Self>) -> impl IntoElement {
        let pane = self.pane.clone();
        let session = self.session_items(agent, cx);
        action("agent-commands", "square-slash", t(cx, "agent.commands"))
            .dropdown_caret(true)
            .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu: PopupMenu, _, _| {
                let menu = meta(agent).commands.iter().fold(menu, |menu, &text| {
                    let pane = pane.clone();
                    menu.item(
                        PopupMenuItem::new(text).on_click(move |_, _, cx| command(&pane, text, cx)),
                    )
                });
                session.iter().fold(menu.separator(), |menu, item| {
                    let (label, pane, run) = item.clone();
                    menu.item(
                        PopupMenuItem::new(label).on_click(move |_, _, cx| match &run {
                            Run::Command(text) => command(&pane, text, cx),
                            Run::Agent(what) => emit(&pane, TermEvent::Agent(what()), cx),
                        }),
                    )
                })
            })
    }

    /// What can be done with the session besides writing to the agent. An entry is here only if it can do its job.
    fn session_items(
        &self,
        agent: AgentId,
        cx: &mut Context<Self>,
    ) -> Vec<(SharedString, WeakEntity<TerminalView>, Run)> {
        let mut out = Vec::new();
        let Some(view) = self.pane.upgrade() else {
            return out;
        };
        let Some(info) = view.read(cx).info().cloned() else {
            return out;
        };
        let owns = info.kind == arctri_core::types::SessionKind::Agent;
        if let Some(remote) = meta(agent).remote_control {
            let label = t(cx, "agent.remoteControl");
            out.push((label, self.pane.clone(), Run::Command(remote)));
        }
        if owns
            && info
                .agent_caps
                .as_ref()
                .is_some_and(|c| c["resumeLast"] == true)
        {
            let run = Run::Agent(|| AgentAction::Resume);
            out.push((t(cx, "agent.resume"), self.pane.clone(), run));
        }
        if owns {
            let run = Run::Agent(|| AgentAction::OpenShell);
            out.push((t(cx, "agent.openShell"), self.pane.clone(), run));
        }
        out
    }

    /// Shown only while Antigravity cannot report its status.
    fn hooks_button(&self, cx: &mut Context<Self>) -> Option<Button> {
        let view = self.pane.upgrade()?;
        let view = view.read(cx);
        let info = view.info()?;
        let needed = cx
            .global::<System>()
            .statuses
            .get(&info.id)
            .is_some_and(|s| s.reason.as_deref() == Some("no-hooks-antigravity"));
        let env = serde_json::to_value(&info.env).unwrap_or_default();
        let backend = view.backend().cloned().filter(|_| needed)?;
        Some(
            action("agent-hooks", "activity", t(cx, "agent.enableHooks")).on_click(
                move |_, _, _| {
                    backend.send(
                        "agents:antigravityHooks",
                        json!({ "env": env, "action": "enable" }),
                    );
                },
            ),
        )
    }
}

/// What an entry of the Commands menu does.
#[derive(Clone)]
enum Run {
    Command(&'static str),
    Agent(fn() -> AgentAction),
}

/// A button of the bar: bordered, so it reads as one, with an icon and what it does in words.
fn action(id: &'static str, glyph: &str, label: impl Into<SharedString>) -> Button {
    Button::new(id)
        .outline()
        .small()
        .icon(Icon::default().path(SharedString::from(format!("icons/{glyph}.svg"))))
        .label(label)
}

impl Render for AgentBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let Some(view) = self.pane.upgrade() else {
            return div();
        };
        let view = view.read(cx);
        let (Some(info), Some(agent)) = (view.info().cloned(), view.agent()) else {
            return div();
        };
        let list = view.attachments.list.clone();
        let exited = info.state == SessionState::Exited;
        let state = cx.global::<System>().statuses.get(&info.id);
        let model = state.and_then(|s| s.model.clone());
        let (shown, unread) = status::of(&info, false, cx);
        let state_label = status::label(&info, shown, cx);
        let why = status::details(&info, cx);
        let chips = self.attachment_chips(&list, cx);
        let changes = self.changes_button(cx);
        let hooks = self.hooks_button(cx);
        let commands = self.commands_button(agent, cx);
        let pane = self.pane.clone();
        let again = self.pane.clone();

        div()
            .flex_none()
            .w_full()
            .flex()
            .flex_col()
            .gap(sz(6.0))
            .px(sz(10.0))
            .py(sz(6.0))
            .border_t_1()
            .border_color(p.border)
            .text_size(sz(11.5))
            .text_color(p.muted)
            .children((info.unsafe_launch == Some(true)).then(|| {
                div()
                    .flex()
                    .items_center()
                    .gap(sz(6.0))
                    .text_color(p.warn)
                    .child(icon("triangle-alert", 13.0, p.warn))
                    .child(t(cx, "agent.unsafeFlags"))
            }))
            .children(
                self.notice
                    .clone()
                    .map(|n| div().text_color(p.warn).child(n)),
            )
            .when(self.rich_open && !exited, |s| {
                s.child(
                    div()
                        .flex()
                        .items_end()
                        .gap(sz(8.0))
                        .px(sz(10.0))
                        .py(sz(6.0))
                        .rounded(sz(theme::RADIUS_MD))
                        .border_1()
                        .border_color(p.border_strong)
                        .bg(p.surface)
                        .text_color(p.fg)
                        .capture_action(cx.listener(|bar, action: &Enter, window, cx| {
                            if action.shift {
                                return; // a new line
                            }
                            cx.stop_propagation();
                            bar.send(window, cx);
                        }))
                        .capture_action(cx.listener(|bar, _: &Escape, window, cx| {
                            cx.stop_propagation();
                            bar.toggle_rich(window, cx);
                        }))
                        .child(
                            div().flex_1().min_w_0().child(
                                Textarea::new(&self.rich)
                                    .appearance(false)
                                    .aria_label(t(cx, "agent.richInput"))
                                    .text_size(sz(13.0)),
                            ),
                        )
                        .child(
                            button("rich-send", t(cx, "agent.send"), Kind::Primary, cx)
                                .on_click(cx.listener(|bar, _, window, cx| bar.send(window, cx))),
                        ),
                )
            })
            .when(!chips.is_empty(), |s| {
                s.child(div().flex().flex_wrap().gap(sz(6.0)).children(chips))
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(sz(8.0))
                    .child(agent_logo(agent.as_str(), 16.0, cx))
                    .child(
                        div()
                            .flex_none()
                            .text_size(sz(12.5))
                            .text_color(p.fg)
                            .child(meta(agent).name),
                    )
                    .child(
                        div()
                            .id("agent-status")
                            .flex()
                            .items_center()
                            .gap(sz(5.0))
                            .child(status::indicator(shown, unread, cx))
                            .child(state_label)
                            .tooltip(move |window, cx| Tooltip::new(why.clone()).build(window, cx)),
                    )
                    .children(model.map(|m| {
                        div()
                            .max_w(sz(160.0))
                            .truncate()
                            .child(SharedString::from(m))
                    }))
                    .map(|s| {
                        if exited {
                            return s
                                .children(changes)
                                .child(div().flex_1())
                                .child(
                                    button(
                                        "agent-restart",
                                        t(cx, "agent.restart"),
                                        Kind::Primary,
                                        cx,
                                    )
                                    .on_click(
                                        move |_, _, cx| {
                                            emit(&again, TermEvent::Agent(AgentAction::Restart), cx)
                                        },
                                    ),
                                )
                                .child(
                                    button("agent-close", t(cx, "common.close"), Kind::Ghost, cx)
                                        .on_click(move |_, _, cx| {
                                            emit(&pane, TermEvent::Agent(AgentAction::Close), cx)
                                        }),
                                );
                        }
                        s.child(
                            action("agent-attach", "paperclip", t(cx, "agent.attach"))
                                .on_click(cx.listener(|bar, _, _, cx| bar.attach(cx))),
                        )
                        .child(
                            action(
                                "agent-rich",
                                "message-square-plus",
                                t(cx, "agent.richInput"),
                            )
                            .tooltip(t(cx, "agent.richInputHint"))
                            .on_click(
                                cx.listener(|bar, _, window, cx| bar.toggle_rich(window, cx)),
                            ),
                        )
                        .child(commands)
                        .children(changes)
                        .children(hooks)
                    }),
            )
    }
}

impl Focusable for AgentBar {
    fn focus_handle(&self, cx: &gpui::App) -> gpui::FocusHandle {
        self.rich.read(cx).focus_handle(cx)
    }
}
