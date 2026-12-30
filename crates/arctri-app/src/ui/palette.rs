//! The command palette: every command that can run now and every open session, searched and run from the keyboard.
//! It also asks for the address of a repository to clone.
use super::components::{agent_logo, icon};
use super::status;
use super::theme::{self, palette, sz};
use crate::i18n::t;
use crate::platform::commands::{self, shortcut, Command};
use crate::platform::fuzzy::rank;
use crate::platform::{take_request, Request, System};
use crate::store::{Launch, Overlay, Store};
use gpui::{
    div, prelude::*, Action, Context, Entity, ScrollHandle, SharedString, Subscription, Window,
};
use gpui_component::input::{Escape, Input, InputEvent, InputState, MoveDown, MoveUp};

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    All,
    Sessions,
    Clone,
}

enum Row {
    Command(Command),
    Session {
        id: String,
        title: String,
        detail: String,
        agent: Option<&'static str>,
    },
}

/// The heading each row stands under: commands, the sessions, then the commands that follow them.
fn sections(rows: &[Row]) -> Vec<&'static str> {
    let mut seen_session = false;
    rows.iter()
        .map(|row| match row {
            Row::Session { .. } => {
                seen_session = true;
                "system.palette.sessions"
            }
            Row::Command(_) if seen_session => "system.palette.more",
            Row::Command(_) => "system.palette.commands",
        })
        .collect()
}

pub struct Palette {
    store: Entity<Store>,
    input: Entity<InputState>,
    mode: Mode,
    cursor: usize,
    shown: bool,
    /// The address that was refused; the reason shows while it is still what is written.
    bad_url: Option<String>,
    scroll: ScrollHandle,
    _input: Subscription,
}

/// What `git clone` may be given: no shell syntax, and nothing git would read as an option.
fn safe_url(url: &str) -> bool {
    !url.is_empty()
        && !url.starts_with('-')
        && url
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_.@:/~+%=?#-".contains(c))
}

fn agent_name(id: &str) -> &str {
    match id {
        "claude-code" => "Claude Code",
        "codex" => "Codex",
        "antigravity" => "Antigravity",
        other => other,
    }
}

impl Palette {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx));
        let subscription =
            cx.subscribe_in(&input, window, |view, _, event, window, cx| match event {
                InputEvent::Change => {
                    view.cursor = 0;
                    view.scroll.scroll_to_item(0);
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => view.run(view.cursor, window, cx),
                _ => {}
            });
        cx.observe_in(&store, window, |view, store, window, cx| {
            let open = store.read(cx).overlay == Some(Overlay::Palette);
            if open && !view.shown {
                view.opened(window, cx);
            }
            view.shown = open;
            cx.notify();
        })
        .detach();
        cx.observe_global::<System>(|_, cx| cx.notify()).detach();
        Self {
            store,
            input,
            mode: Mode::All,
            cursor: 0,
            shown: false,
            bad_url: None,
            scroll: ScrollHandle::new(),
            _input: subscription,
        }
    }

    fn opened(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.mode = match take_request(cx) {
            Some(Request::Sessions) => Mode::Sessions,
            Some(Request::Clone) => Mode::Clone,
            _ => Mode::All,
        };
        self.cursor = 0;
        self.bad_url = None;
        self.scroll.scroll_to_item(0);
        let placeholder = t(
            cx,
            match self.mode {
                Mode::All => "system.palette.placeholder",
                Mode::Sessions => "palette.placeholderTabs",
                Mode::Clone => "welcome.cloneUrl",
            },
        );
        self.input.update(cx, |input, cx| {
            input.set_placeholder(placeholder, window, cx);
            input.set_value("", window, cx);
            input.focus(window, cx);
        });
    }

    /// The commands that match, then the sessions that match.
    fn rows(&self, cx: &Context<Self>) -> Vec<Row> {
        if self.mode == Mode::Clone {
            return Vec::new();
        }
        let query = self.input.read(cx).value();
        let mut more = Vec::new();
        let store = self.store.read(cx);
        let mut rows = Vec::new();
        if self.mode == Mode::All {
            let mut commands: Vec<Option<Command>> =
                commands::all(store, cx).into_iter().map(Some).collect();
            let fields: Vec<Vec<&str>> = commands
                .iter()
                .flatten()
                .map(|c| vec![c.title.as_ref(), c.keywords.as_str()])
                .collect();
            let order = rank(&fields, &query);
            for command in order.into_iter().filter_map(|i| commands[i].take()) {
                // while something is typed the best match leads, common or not
                if command.common || !query.trim().is_empty() {
                    rows.push(Row::Command(command));
                } else {
                    more.push(Row::Command(command));
                }
            }
        }
        let sessions: Vec<(String, String, String, String, Option<&'static str>)> = store
            .tabs
            .iter()
            .map(|tab| {
                let info = &tab.info;
                let agent = info.agent_in_tab().map(|a| agent_name(a.as_str()));
                let (shown, _) = status::of(info, false, cx);
                let folder = info.cwd.as_ref().map(|c| c.path().to_string());
                let detail = [
                    agent.map(str::to_string),
                    Some(status::label(info, shown, cx).to_string()),
                    folder,
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · ");
                let branch = info.git_branch.clone().unwrap_or_default();
                (
                    info.id.clone(),
                    status::tab_label(info).to_string(),
                    detail,
                    branch,
                    info.agent_in_tab().map(|a| a.as_str()),
                )
            })
            .collect();
        let fields: Vec<Vec<&str>> = sessions
            .iter()
            .map(|s| vec![s.1.as_str(), s.2.as_str(), s.3.as_str()])
            .collect();
        for i in rank(&fields, &query) {
            let (id, title, detail, _, agent) = sessions[i].clone();
            rows.push(Row::Session {
                id,
                title,
                detail,
                agent,
            });
        }
        rows.extend(more);
        rows
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.store.update(cx, |s, cx| s.show(None, window, cx));
    }

    fn step(&mut self, step: isize, cx: &mut Context<Self>) {
        let count = self.rows(cx).len();
        if count > 0 {
            self.cursor = (self.cursor as isize + step).rem_euclid(count as isize) as usize;
            // the headings are children of the list too
            let headings = sections(&self.rows(cx))[..=self.cursor]
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len();
            self.scroll.scroll_to_item(self.cursor + headings);
            cx.notify();
        }
    }

    fn run(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode == Mode::Clone {
            return self.clone_repository(window, cx);
        }
        let Some(row) = self.rows(cx).into_iter().nth(at) else {
            return;
        };
        self.close(window, cx);
        match row {
            Row::Session { id, .. } => {
                self.store.update(cx, |s, cx| s.activate(&id, window, cx));
            }
            // on the next frame, when the focus is back where the command belongs
            Row::Command(command) => {
                let action: Box<dyn Action> = command.action;
                window.on_next_frame(move |window, cx| window.dispatch_action(action, cx));
            }
        }
    }

    fn clone_repository(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = self.input.read(cx).value().trim().to_string();
        if !safe_url(&url) {
            self.bad_url = Some(url);
            return cx.notify();
        }
        self.close(window, cx);
        let chosen = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(t(cx, "welcome.cloneStart")),
        });
        let store = self.store.clone();
        cx.spawn_in(window, async move |_, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let Some(path) = paths.first().map(|p| p.to_string_lossy().into_owned()) else {
                return;
            };
            let env = if cfg!(windows) { "windows" } else { "local" };
            let launch = Launch {
                cwd: Some(serde_json::json!({ "env": env, "path": path })),
                command: Some(format!("git clone {url}")),
                ..Launch::default()
            };
            let _ = store.update_in(cx, |s, window, cx| s.open(launch, window, cx));
        })
        .detach();
    }
}

impl Render for Palette {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let rem = f32::from(window.rem_size()) / 16.0;
        let view_size = window.viewport_size();
        let width = f32::min(640.0, f32::from(view_size.width) / rem - 32.0);
        let list_height = f32::min(440.0, f32::from(view_size.height) / rem - 190.0);
        let rows = self.rows(cx);
        self.cursor = self.cursor.min(rows.len().saturating_sub(1));
        let cursor = self.cursor;

        let heading = |text: SharedString| {
            div()
                .flex_none()
                .px(sz(10.0))
                .pt(sz(10.0))
                .pb(sz(6.0))
                .text_size(sz(10.5))
                .text_color(p.subtle)
                .child(text.to_uppercase())
        };
        let key = |text: String| {
            div()
                .min_w(sz(22.0))
                .px(sz(7.0))
                .py(sz(2.0))
                .flex()
                .justify_center()
                .rounded(sz(theme::RADIUS_XS))
                .bg(p.surface)
                .text_size(sz(10.5))
                .text_color(p.muted)
                .child(text)
        };

        let mut list = div()
            .id("palette-list")
            .flex()
            .flex_col()
            .max_h(sz(list_height))
            .overflow_y_scroll()
            .track_scroll(&self.scroll);
        let mut last = "";
        for ((i, row), section) in rows.iter().enumerate().zip(sections(&rows)) {
            if last != section {
                last = section;
                list = list.child(heading(t(cx, section)));
            }
            let base = div()
                .id(("palette-row", i))
                .flex()
                .flex_none()
                .items_center()
                .gap(sz(10.0))
                .px(sz(10.0))
                .rounded(sz(theme::RADIUS_SM))
                .cursor_pointer()
                .when(i == cursor, |s| s.bg(p.hover))
                .on_mouse_move(cx.listener(move |view, _, _, cx| {
                    if view.cursor != i {
                        view.cursor = i;
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |view, _, window, cx| view.run(i, window, cx)));
            list = list.child(match row {
                Row::Command(command) => base
                    .h(sz(36.0))
                    .child(icon(command.icon, 14.0, p.muted))
                    .child(div().flex_1().truncate().child(command.title.clone()))
                    .children(shortcut(command.action.as_ref(), cx).into_iter().map(key)),
                Row::Session {
                    id,
                    title,
                    detail,
                    agent,
                    ..
                } => base
                    .h(sz(46.0))
                    .child(match agent {
                        Some(agent) => agent_logo(agent, 14.0, cx),
                        None => icon("square-terminal", 14.0, p.muted),
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().truncate().child(title.clone()))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(sz(11.0))
                                    .text_color(p.muted)
                                    .child(detail.clone()),
                            ),
                    )
                    .children(
                        self.store
                            .read(cx)
                            .tabs
                            .iter()
                            .find(|t| t.info.id == *id)
                            .map(|t| {
                                status::indicator(status::of(&t.info, false, cx).0, false, cx)
                            }),
                    )
                    .child(
                        div()
                            .text_size(sz(11.0))
                            .text_color(p.muted)
                            .child(t(cx, "palette.session")),
                    ),
            });
        }

        let hint = |keys: &str, label: &str| {
            div()
                .flex()
                .items_center()
                .gap(sz(6.0))
                .child(key(keys.to_string()))
                .child(t(cx, label))
        };
        let refused = self.bad_url.as_deref() == Some(self.input.read(cx).value().trim());
        let note = match self.mode {
            Mode::Clone if refused => Some(("system.clone.badUrl", p.danger)),
            Mode::Clone => Some(("system.clone.hint", p.muted)),
            _ if rows.is_empty() => Some(("palette.empty", p.muted)),
            _ => None,
        };

        div()
            .key_context("Dialog")
            .w(sz(width))
            .flex()
            .flex_col()
            .p(sz(8.0))
            .rounded(sz(theme::RADIUS_XL))
            .bg(p.panel)
            .border_1()
            .border_color(p.border_strong)
            .shadow_lg()
            .capture_action(cx.listener(|view, _: &MoveUp, _, cx| {
                view.step(-1, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|view, _: &MoveDown, _, cx| {
                view.step(1, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|view, _: &Escape, window, cx| {
                view.close(window, cx);
                cx.stop_propagation();
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(sz(10.0))
                    .h(sz(46.0))
                    .px(sz(12.0))
                    .rounded(sz(theme::RADIUS_LG))
                    .bg(p.surface)
                    .border_1()
                    .border_color(p.border_strong)
                    .child(icon(
                        if self.mode == Mode::Clone {
                            "git-fork"
                        } else {
                            "search"
                        },
                        15.0,
                        p.muted,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&self.input).appearance(false)),
                    )
                    .child(key("Esc".into())),
            )
            .children(note.map(|(text, color)| {
                div()
                    .px(sz(12.0))
                    .py(sz(12.0))
                    .text_size(sz(12.0))
                    .text_color(color)
                    .child(t(cx, text))
            }))
            .child(list)
            .child(
                div()
                    .mt(sz(8.0))
                    .pt(sz(10.0))
                    .pb(sz(2.0))
                    .px(sz(8.0))
                    .flex()
                    .gap(sz(18.0))
                    .border_t_1()
                    .border_color(p.border)
                    .text_size(sz(11.0))
                    .text_color(p.muted)
                    .when(self.mode != Mode::Clone, |s| {
                        s.child(hint("↑↓", "system.palette.navigate"))
                    })
                    .child(hint("↵", "system.palette.run"))
                    .child(hint("Esc", "common.close")),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_addresses_without_shell_syntax_are_cloned() {
        assert!(safe_url("https://github.com/a/b.git"));
        assert!(safe_url("git@github.com:a/b.git"));
        for bad in [
            "",
            "a b",
            "x;rm -rf /",
            "$(x)",
            "--upload-pack=x",
            "a|b",
            "a`b`",
        ] {
            assert!(!safe_url(bad), "{bad}");
        }
    }
}
