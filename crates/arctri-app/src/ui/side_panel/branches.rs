//! Local and remote branches. Clicking one switches to it.
use super::super::components::{button, icon, icon_button, Kind};
use super::super::git::{self, valid_new_branch, Branch};
use super::super::theme::{self, palette, sz};
use super::{widgets, SidePanel};
use crate::i18n::{t, tf};
use gpui::{
    div, prelude::*, uniform_list, AnyElement, Context, ElementId, PromptButton, PromptLevel,
    SharedString, Window,
};
use gpui_component::input::Input;
use gpui_component::Sizable as _;
use serde_json::{json, Value};

const ROW_H: f32 = 28.0;

enum Line {
    Heading(&'static str),
    Branch(Branch, bool),
}

impl SidePanel {
    fn branch_lines(&self, cx: &Context<Self>) -> Vec<Line> {
        let Some(refs) = self.data().and_then(|d| d.refs.as_ref()?.as_ref()) else {
            return Vec::new();
        };
        let filter = self.branch_filter.read(cx).value().to_lowercase();
        let kept = |b: &&Branch| b.name.to_lowercase().contains(&filter);
        let current = |b: &&Branch| Some(&b.name) == refs.current.as_ref();
        let mut lines = Vec::new();
        let mut group = |heading, branches: Vec<&Branch>, remote| {
            if !branches.is_empty() {
                lines.push(Line::Heading(heading));
                lines.extend(
                    branches
                        .into_iter()
                        .map(|b| Line::Branch(b.clone(), remote)),
                );
            }
        };
        group(
            "sidebar.current",
            refs.local.iter().filter(kept).filter(current).collect(),
            false,
        );
        group(
            "sidebar.local",
            refs.local
                .iter()
                .filter(kept)
                .filter(|b| !current(b))
                .collect(),
            false,
        );
        group(
            "sidebar.remote",
            refs.remote.iter().filter(kept).collect(),
            true,
        );
        lines
    }

    /// Switches through git (no command is typed into the terminal); changes are carried only after asking.
    fn switch_to(
        &mut self,
        name: String,
        remote: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.tab.as_ref().map(|t| t.id.clone()) else {
            return;
        };
        let payload = json!({ "sessionId": id, "name": name, "remote": remote });
        self.when_clean_or_agreed(window, cx, move |this, window, cx| {
            this.run_git("switch", "git:switch", payload, window, cx, |_, _, _| {});
        });
    }

    pub(super) fn create_branch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.branch_name.read(cx).value().trim().to_string();
        let Some(id) = self.tab.as_ref().map(|t| t.id.clone()) else {
            return;
        };
        if !valid_new_branch(&name) {
            return;
        }
        let payload: Value = json!({ "sessionId": id, "name": name });
        self.when_clean_or_agreed(window, cx, move |this, window, cx| {
            this.run_git(
                "create",
                "git:createBranch",
                payload,
                window,
                cx,
                |this, _, _| this.creating_branch = false,
            );
        });
    }

    fn when_clean_or_agreed(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        #[derive(serde::Deserialize)]
        struct Gate {
            ok: bool,
            dirty: bool,
            error: Option<String>,
        }
        let Some(id) = self.tab.as_ref().map(|t| t.id.clone()) else {
            return;
        };
        if self.busy.is_some() {
            return;
        }
        let backend = self.store.read(cx).backend.clone();
        cx.spawn_in(window, async move |this, cx| {
            let gate: Option<Gate> =
                git::ask(&backend, "git:branchPreflight", json!({ "sessionId": id })).await;
            let dirty = match gate {
                Some(g) if g.ok => g.dirty,
                other => {
                    let reason = other.and_then(|g| g.error).unwrap_or_else(|| "?".into());
                    let _ = this.update(cx, |this, cx| this.fail(&reason, cx));
                    return;
                }
            };
            if dirty {
                let answer = this.update_in(cx, |_, window, cx| {
                    window.prompt(
                        PromptLevel::Warning,
                        &t(cx, "sidebar.dirtySwitch"),
                        None,
                        &[
                            PromptButton::ok(t(cx, "sidebar.switch")),
                            PromptButton::cancel(t(cx, "common.cancel")),
                        ],
                        cx,
                    )
                });
                let Ok(answer) = answer else {
                    return;
                };
                if answer.await != Ok(0) {
                    return;
                }
            }
            let _ = this.update_in(cx, then);
        })
        .detach();
    }

    pub(super) fn branches_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        match self.data().and_then(|d| d.refs.as_ref()) {
            None => return widgets::message("…", cx).into_any_element(),
            Some(None) => return widgets::message(t(cx, "sidebar.notGit"), cx).into_any_element(),
            Some(Some(_)) => {}
        }
        let count = self.branch_lines(cx).len();
        let list = if count == 0 {
            widgets::message(t(cx, "sidebar.noBranches"), cx).into_any_element()
        } else {
            uniform_list(
                "branches",
                count,
                cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                    this.branch_lines(cx)
                        .into_iter()
                        .skip(range.start)
                        .take(range.len())
                        .map(|line| match line {
                            Line::Heading(key) => div()
                                .h(sz(ROW_H))
                                .w_full()
                                .px(sz(8.0))
                                .pb(sz(4.0))
                                .flex()
                                .items_end()
                                .text_size(sz(11.0))
                                .text_color(palette(cx).subtle)
                                .child(t(cx, key))
                                .into_any_element(),
                            Line::Branch(b, remote) => this.branch_row(b, remote, cx),
                        })
                        .collect()
                }),
            )
            .size_full()
            .px(sz(6.0))
            .into_any_element()
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(sz(4.0))
                    .px(sz(8.0))
                    .pb(sz(6.0))
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.branch_filter)
                                .small()
                                .prefix(icon("search", 13.0, p.subtle)),
                        ),
                    )
                    .child(
                        icon_button("new-branch", "plus", cx)
                            .tooltip(widgets::tip(t(cx, "sidebar.newBranch")))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.creating_branch = !this.creating_branch;
                                this.branch_name.update(cx, |input, cx| {
                                    input.set_value("", window, cx);
                                    input.focus(window, cx);
                                });
                                cx.notify();
                            })),
                    )
                    .child(
                        icon_button("refresh-branches", "refresh-cw", cx)
                            .tooltip(widgets::tip(t(cx, "sidebar.refresh")))
                            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                    ),
            )
            .children(self.creating_branch.then(|| self.new_branch_box(cx)))
            .children(
                self.sync_line(cx)
                    .map(|line| div().px(sz(14.0)).flex_none().child(line)),
            )
            .child(div().flex_1().min_h_0().pb(sz(6.0)).child(list))
            .into_any_element()
    }

    fn new_branch_box(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let name = self.branch_name.read(cx).value().trim().to_string();
        let valid = valid_new_branch(&name);
        let from = self
            .data()
            .and_then(|d| d.refs.as_ref()?.as_ref()?.current.clone())
            .unwrap_or_else(|| "HEAD".into());
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(sz(6.0))
            .mx(sz(8.0))
            .mb(sz(8.0))
            .p(sz(8.0))
            .rounded(sz(theme::RADIUS_MD))
            .border_1()
            .border_color(p.border_strong)
            .child(div().text_size(sz(11.0)).text_color(p.muted).child(tf(
                cx,
                "sidebar.createFrom",
                &[("name", &from)],
            )))
            .child(Input::new(&self.branch_name).small())
            .when(!name.is_empty() && !valid, |s| {
                s.child(
                    div()
                        .text_size(sz(11.0))
                        .text_color(p.danger)
                        .child(t(cx, "sidebar.invalidBranch")),
                )
            })
            .child(
                button(
                    "create-branch",
                    t(cx, "sidebar.createAndSwitch"),
                    Kind::Primary,
                    cx,
                )
                .when(!valid, |s| s.opacity(0.45))
                .on_click(cx.listener(|this, _, window, cx| this.create_branch(window, cx))),
            )
            .into_any_element()
    }

    fn branch_row(&mut self, b: Branch, remote: bool, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let refs = self.data().and_then(|d| d.refs.as_ref()?.as_ref());
        let current = !remote && refs.is_some_and(|r| r.current.as_ref() == Some(&b.name));
        let snap = self.data().and_then(|d| d.snap.as_ref());
        // the current branch's numbers come from the shared reading, which knows when the server was asked
        let (ahead, behind) = match snap.filter(|_| current) {
            Some(s) => (s.ahead, s.behind),
            None => (b.ahead, b.behind),
        };
        let status = snap.map(|s| s.status.clone()).unwrap_or_default();
        let count = |n: Option<u64>, mark, color| {
            n.filter(|n| *n > 0).map(|n| {
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .text_size(sz(10.5))
                    .text_color(color)
                    .child(icon(mark, 10.0, color))
                    .child(n.to_string())
            })
        };
        let small = |id: &'static str, label: SharedString| {
            div()
                .id(id)
                .flex_none()
                .px(sz(7.0))
                .rounded_full()
                .border_1()
                .border_color(p.border_strong)
                .text_size(sz(10.5))
                .hover(|s| s.bg(p.border))
                .child(label)
        };
        let push = current && (b.upstream.is_none() || ahead > Some(0)) && status != "diverged";
        let update = current && status == "behind";
        let name = b.name.clone();
        let title: SharedString = if current {
            t(cx, "sidebar.current")
        } else {
            tf(cx, "sidebar.switchTo", &[("name", &b.name)])
        };
        let key = format!("{}:{}", if remote { "r" } else { "l" }, b.name);
        div()
            .id(ElementId::Name(SharedString::from(key)))
            .h(sz(ROW_H))
            .w_full()
            .px(sz(8.0))
            .flex()
            .items_center()
            .gap(sz(8.0))
            .rounded(sz(theme::RADIUS_XS))
            .when(current, |s| s.bg(p.surface))
            .when(!current, |s| s.cursor_pointer().hover(|s| s.bg(p.hover)))
            .child(icon(
                if current { "check" } else { "git-branch" },
                12.0,
                if current { p.ok } else { p.subtle },
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(if current { p.fg } else { p.muted })
                    .when(current, |s| s.font_family(theme::FONT_MEDIUM))
                    .child(b.name.clone()),
            )
            .children(count(ahead, "arrow-up", p.ok))
            .children(count(behind, "arrow-down", p.warn))
            .when(update, |s| {
                s.child(
                    small("branch-update", t(cx, "sync.update")).on_click(
                        cx.listener(|this, _, window, cx| this.confirm_update(window, cx)),
                    ),
                )
            })
            .when(push, |s| {
                let label = if b.upstream.is_some() {
                    t(cx, "sidebar.push")
                } else {
                    t(cx, "sidebar.publish")
                };
                s.child(
                    small("branch-push", label).on_click(cx.listener(|this, _, window, cx| {
                        if let Some(id) = this.tab.as_ref().map(|t| t.id.clone()) {
                            let payload = json!({ "sessionId": id });
                            this.run_git("push", "git:push", payload, window, cx, |_, _, _| {});
                        }
                    })),
                )
            })
            .tooltip(widgets::tip(title))
            .when(!current, |s| {
                s.on_click(cx.listener(move |this, _, window, cx| {
                    this.switch_to(name.clone(), remote, window, cx)
                }))
            })
            .into_any_element()
    }
}
