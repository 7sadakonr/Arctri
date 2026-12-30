//! The bar under an agent's terminal: `src/renderer/features/agents/AgentBar.tsx`.
use super::components::{agent_logo, button, chip, icon, Kind};
use super::theme::{self, palette, sz};
use crate::i18n::{t, tf};
use crate::platform::System;
use crate::terminal::attachments::{self, meta, Tracked};
use crate::terminal::view::{AgentAction, TermEvent, TerminalView};
use arctri_core::types::{AgentId, SessionState};
use gpui::{
    div, img, prelude::*, Anchor, ClipboardItem, Context, Entity, Focusable, Image, ImageFormat,
    SharedString, Subscription, WeakEntity, Window,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Enter, Escape, Textarea, TextareaState};
use gpui_component::menu::{DropdownMenu, PopupMenu, PopupMenuItem};
use gpui_component::Sizable;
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

fn decode(data_url: &str) -> Option<Arc<Image>> {
    use base64::Engine;
    let data = data_url.split_once("base64,")?.1;
    if data.len() > 2_000_000 {
        return None;
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .ok()?;
    Some(Arc::new(Image::from_bytes(ImageFormat::Png, bytes)))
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
                if let Some(image) = decode(data) {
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
                    .map(|s| match thumb {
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
                    // the file opens with the app the system would use
                    .when_some(src, |s, src| {
                        s.cursor_pointer().on_click(move |_, _, cx| {
                            cx.open_with_system(std::path::Path::new(&src))
                        })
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
        let summary = format!("{label}  +{} −{}", self.changes.added, self.changes.deleted);
        let files = self.changes.files.clone();
        let pane = self.pane.clone();
        Some(
            Button::new("agent-changes")
                .ghost()
                .xsmall()
                .label(summary)
                .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu: PopupMenu, _, _| {
                    files.iter().fold(menu.scrollable(true), |menu, f| {
                        let pane = pane.clone();
                        let rel = f.path.clone();
                        let label = format!("{}   +{} −{}", f.path, f.added, f.deleted);
                        menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                            let rel = rel.clone();
                            emit(&pane, TermEvent::OpenChange(rel), cx);
                        }))
                    })
                }),
        )
    }

    fn commands_button(&self, agent: AgentId) -> impl IntoElement {
        let pane = self.pane.clone();
        Button::new("agent-commands")
            .ghost()
            .xsmall()
            .label("/")
            .dropdown_menu_with_anchor(Anchor::BottomRight, move |menu: PopupMenu, _, _| {
                meta(agent).commands.iter().fold(menu, |menu, &text| {
                    let pane = pane.clone();
                    menu.item(
                        PopupMenuItem::new(text).on_click(move |_, _, cx| command(&pane, text, cx)),
                    )
                })
            })
    }

    fn more_button(&self, agent: AgentId, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let view = self.pane.upgrade()?;
        let view = view.read(cx);
        let info = view.info()?.clone();
        let state = cx.global::<System>().statuses.get(&info.id);
        let hooks = state.is_some_and(|s| s.reason.as_deref() == Some("no-hooks-antigravity"));
        let resume = info.kind == arctri_core::types::SessionKind::Agent
            && info
                .agent_caps
                .as_ref()
                .is_some_and(|c| c["resumeLast"] == true);
        let backend = view.backend()?.clone();
        let env = serde_json::to_value(&info.env).unwrap_or_default();
        let pane = self.pane.clone();
        let text = (
            t(cx, "agent.enableHooks"),
            t(cx, "agent.resume"),
            t(cx, "agent.openShell"),
            t(cx, "agent.remoteControl"),
        );
        Some(
            Button::new("agent-more")
                .ghost()
                .xsmall()
                .label("⋯")
                .tooltip(t(cx, "agent.more"))
                .dropdown_menu_with_anchor(Anchor::BottomRight, move |menu: PopupMenu, _, _| {
                    let mut menu = menu;
                    if hooks {
                        let (backend, env) = (backend.clone(), env.clone());
                        menu = menu.item(PopupMenuItem::new(text.0.clone()).on_click(
                            move |_, _, _| {
                                backend.send(
                                    "agents:antigravityHooks",
                                    json!({ "env": env, "action": "enable" }),
                                );
                            },
                        ));
                    }
                    if let Some(remote) = meta(agent).remote_control {
                        let pane = pane.clone();
                        menu = menu.item(
                            PopupMenuItem::new(text.3.clone())
                                .on_click(move |_, _, cx| command(&pane, remote, cx)),
                        );
                    }
                    if resume {
                        let pane = pane.clone();
                        menu = menu.item(PopupMenuItem::new(text.1.clone()).on_click(
                            move |_, _, cx| emit(&pane, TermEvent::Agent(AgentAction::Resume), cx),
                        ));
                    }
                    let pane = pane.clone();
                    menu.item(
                        PopupMenuItem::new(text.2.clone()).on_click(move |_, _, cx| {
                            emit(&pane, TermEvent::Agent(AgentAction::OpenShell), cx)
                        }),
                    )
                }),
        )
    }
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
        let state_label = state.map(|s| t(cx, s.label_key()));
        let folder = info.cwd.as_ref().map(|c| c.path().to_string());
        let chips = self.attachment_chips(&list, cx);
        let changes = self.changes_button(cx);
        let more = self.more_button(agent, cx);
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
                    .child(agent_logo(agent.as_str(), 14.0, cx))
                    .child(div().flex_none().text_color(p.fg).child(meta(agent).name))
                    .children(state_label)
                    .children(model.map(|m| {
                        div()
                            .max_w(sz(160.0))
                            .truncate()
                            .child(SharedString::from(m))
                    }))
                    .children(folder.map(|path| {
                        let leaf = path
                            .trim_end_matches(['/', '\\'])
                            .rsplit(['/', '\\'])
                            .next()
                            .unwrap_or_default()
                            .to_string();
                        chip(leaf, cx)
                            .id("agent-folder")
                            .cursor_pointer()
                            .max_w(sz(160.0))
                            .truncate()
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(path.clone()))
                            })
                    }))
                    .children(changes)
                    .child(div().flex_1())
                    .map(|s| {
                        if exited {
                            return s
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
                            Button::new("agent-attach")
                                .ghost()
                                .xsmall()
                                .label(t(cx, "agent.attach"))
                                .on_click(cx.listener(|bar, _, _, cx| bar.attach(cx))),
                        )
                        .child(
                            Button::new("agent-rich")
                                .ghost()
                                .xsmall()
                                .label(t(cx, "agent.richInput"))
                                .tooltip(t(cx, "agent.richInputHint"))
                                .on_click(
                                    cx.listener(|bar, _, window, cx| bar.toggle_rich(window, cx)),
                                ),
                        )
                        .child(self.commands_button(agent))
                        .children(more)
                    }),
            )
    }
}

impl Focusable for AgentBar {
    fn focus_handle(&self, cx: &gpui::App) -> gpui::FocusHandle {
        self.rich.read(cx).focus_handle(cx)
    }
}
