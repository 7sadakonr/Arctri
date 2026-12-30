//! Source control: tick files, write a message and commit, then publish, push or update.
use super::super::components::{button, file_image, icon, Kind};
use super::super::git::{
    self, base_name, dir_name, tick_of, Branch, ChangedFile, Mark, Remote, Snapshot, Tick,
};
use super::super::theme::{self, palette, sz};
use super::{widgets, SidePanel};
use crate::i18n::{t, tf};
use crate::layout::FileMode;
use gpui::{
    div, prelude::*, uniform_list, AnyElement, Context, ElementId, PromptButton, PromptLevel,
    SharedString, Window,
};
use gpui_component::input::Textarea;
use gpui_component::menu::{ContextMenuExt, PopupMenuItem};
use serde_json::{json, Value};

const ROW_H: f32 = 42.0;

impl SidePanel {
    /// The tick a file shows: what was just clicked, else what git says.
    fn shown_tick(&self, file: &ChangedFile) -> Tick {
        match self.data().and_then(|d| d.optimistic.get(&file.path)) {
            Some(true) => Tick::On,
            Some(false) => Tick::Off,
            None => tick_of(&file.status),
        }
    }

    fn staged_count(&self) -> usize {
        self.changes().map_or(0, |c| {
            c.files
                .iter()
                .filter(|f| self.shown_tick(f) != Tick::Off)
                .count()
        })
    }

    pub(super) fn current_branch(&self) -> Option<&Branch> {
        let refs = self.data()?.refs.as_ref()?.as_ref()?;
        refs.local
            .iter()
            .find(|b| Some(&b.name) == refs.current.as_ref())
    }

    /// `paths` empty: every file.
    fn stage(&mut self, paths: Vec<String>, on: bool, cx: &mut Context<Self>) {
        let Some(id) = self.tab.as_ref().map(|t| t.id.clone()) else {
            return;
        };
        let touched: Vec<String> = if paths.is_empty() {
            self.changes().map_or_else(Vec::new, |c| {
                c.files.iter().map(|f| f.path.clone()).collect()
            })
        } else {
            paths.clone()
        };
        if let Some(data) = self.data_mut() {
            data.optimistic.extend(touched.into_iter().map(|p| (p, on)));
        }
        let payload = json!({ "sessionId": id,
            "paths": if paths.is_empty() { json!("all") } else { json!(paths) } });
        let channel = if on { "git:stage" } else { "git:unstage" };
        let backend = self.store.read(cx).backend.clone();
        cx.spawn(async move |this, cx| {
            let done = git::act(&backend, channel, payload).await;
            let _ = this.update(cx, |this, cx| {
                if let Err(refused) = done {
                    this.refused(refused, cx);
                }
                this.load_changes_of(id, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The known refusals of the sync have their own words; the rest are git's.
    fn refused(&mut self, outcome: git::Outcome, cx: &mut Context<Self>) {
        let reason = outcome.error.unwrap_or_else(|| "?".into());
        match outcome.code {
            Some(code) => {
                let key = format!("sync.err.{code}");
                self.notice = Some(tf(cx, &key, &[("reason", &reason)]));
                cx.notify();
            }
            None => self.fail(&reason, cx),
        }
    }

    /// Runs one git action; what it did is said in a toast, a refusal at the top of the panel.
    pub(super) fn run_git(
        &mut self,
        kind: &'static str,
        channel: &'static str,
        payload: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(kind);
        self.notice = None;
        let backend = self.store.read(cx).backend.clone();
        cx.spawn_in(window, async move |this, cx| {
            let done = git::act(&backend, channel, payload).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = None;
                match done {
                    Ok(done) => {
                        if let Some(key) = done_key(kind, done.message.as_deref()) {
                            crate::ui::notify::toast(t(cx, key), None, window, cx);
                        }
                        then(this, window, cx)
                    }
                    Err(refused) => this.refused(refused, cx),
                }
                this.refresh(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let message = self.message.read(cx).value().to_string();
        let Some(id) = self.tab.as_ref().map(|t| t.id.clone()) else {
            return;
        };
        if message.trim().is_empty() || self.staged_count() == 0 {
            return;
        }
        let payload = json!({ "sessionId": id, "message": message });
        self.run_git(
            "commit",
            "git:commit",
            payload,
            window,
            cx,
            |this, window, cx| {
                this.message.update(cx, |i, cx| i.set_value("", window, cx));
                if let Some(data) = this.data_mut() {
                    data.draft.clear();
                }
            },
        );
    }

    fn remote(&mut self, action: Remote, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.tab.as_ref().map(|t| t.id.clone()) else {
            return;
        };
        let payload = json!({ "sessionId": id });
        match action {
            Remote::Fetch => self.run_git("fetch", "git:fetch", payload, window, cx, |_, _, _| {}),
            Remote::Push(_) | Remote::Publish => {
                self.run_git("push", "git:push", payload, window, cx, |_, _, _| {})
            }
            Remote::Update(_) => self.confirm_update(window, cx),
            Remote::Resolve => {}
        }
    }

    /// Asks before bringing the new commits in. Fast-forward only; the core checks again before it acts.
    pub(super) fn confirm_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(id), Some(snap)) = (
            self.tab.as_ref().map(|t| t.id.clone()),
            self.data().and_then(|d| d.snap.clone()),
        ) else {
            return;
        };
        let body = tf(
            cx,
            "sync.updateBody",
            &[
                ("branch", snap.branch.as_deref().unwrap_or("HEAD")),
                ("upstream", snap.upstream.as_deref().unwrap_or("?")),
                ("n", &snap.behind.unwrap_or(0).to_string()),
            ],
        );
        let blockers = blockers(&snap);
        let mut detail = body.to_string();
        for key in &blockers {
            detail.push_str(&format!("\n• {}", t(cx, key)));
        }
        let mut buttons = vec![PromptButton::cancel(t(cx, "common.cancel"))];
        if blockers.is_empty() {
            buttons.push(PromptButton::ok(t(cx, "sync.updateConfirm")));
        }
        let title = t(cx, "sync.updateTitle");
        let answer = window.prompt(PromptLevel::Info, &title, Some(&detail), &buttons, cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(1) {
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                let payload = json!({ "sessionId": id, "expectHead": snap.head_sha,
                                      "expectUpstream": snap.upstream });
                this.run_git("pull", "git:updateSafe", payload, window, cx, |_, _, _| {});
            });
        })
        .detach();
    }

    /// Where the branch stands, and when the server was last asked.
    pub(super) fn sync_line(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = palette(cx);
        let snap = self.data()?.snap.as_ref()?;
        let n = |v: Option<u64>| v.unwrap_or(0).to_string();
        let (text, color, mark): (SharedString, _, _) = match snap.status.as_str() {
            "fetching" => (t(cx, "sync.fetching"), p.muted, "loader-circle"),
            "up-to-date" => (t(cx, "sync.upToDate"), p.ok, "check"),
            "behind" => (
                tf(cx, "sync.behind", &[("n", &n(snap.behind))]),
                p.warn,
                "arrow-down",
            ),
            "ahead" => (
                tf(cx, "sync.ahead", &[("n", &n(snap.ahead))]),
                p.ok,
                "arrow-up",
            ),
            "diverged" => (
                tf(
                    cx,
                    "sync.diverged",
                    &[("ahead", &n(snap.ahead)), ("behind", &n(snap.behind))],
                ),
                p.danger,
                "triangle-alert",
            ),
            "no-upstream" => (t(cx, "sync.noUpstream"), p.muted, "git-branch"),
            "detached" => (t(cx, "sync.detached"), p.muted, "git-branch"),
            "offline" => {
                let sign_in = snap
                    .remote_error
                    .as_ref()
                    .is_some_and(|e| e.code == "AUTH_REQUIRED");
                let key = if sign_in {
                    "sync.authRequired"
                } else {
                    "sync.offline"
                };
                (t(cx, key), p.warn, "triangle-alert")
            }
            _ => (t(cx, "sync.unknown"), p.muted, "git-branch"),
        };
        let checked = match snap.fetched_at {
            Some(ms) => {
                let when = git::relative_time(cx, (ms / 1000).max(0) as u64);
                tf(cx, "sync.checked", &[("when", &when)])
            }
            None => t(cx, "sync.never"),
        };
        let retry = matches!(snap.status.as_str(), "offline" | "unknown").then(|| {
            div()
                .id("sync-retry")
                .flex_none()
                .px(sz(7.0))
                .rounded_full()
                .border_1()
                .border_color(p.border_strong)
                .cursor_pointer()
                .hover(|s| s.bg(p.border))
                .child(t(cx, "sync.retry"))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.remote(Remote::Fetch, window, cx)
                }))
        });
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(sz(6.0))
                .text_size(sz(11.0))
                .child(icon(mark, 11.0, color))
                .child(div().flex_none().text_color(color).child(text))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(p.subtle)
                        .child(format!("· {checked}")),
                )
                .children(retry)
                .into_any_element(),
        )
    }

    pub(super) fn changes_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let read = self.data().and_then(|d| d.changes.as_ref());
        let data = match read {
            None => return widgets::message("…", cx).into_any_element(),
            Some(None) => return widgets::message(t(cx, "sidebar.notGit"), cx).into_any_element(),
            Some(Some(data)) => data,
        };
        let (total, added, deleted) = (data.files.len(), data.added, data.deleted);
        let ticks: Vec<Tick> = data.files.iter().map(|f| self.shown_tick(f)).collect();
        let all = total > 0 && ticks.iter().all(|x| *x == Tick::On);
        let some = !all && ticks.iter().any(|x| *x != Tick::Off);

        let head = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(sz(8.0))
            .px(sz(14.0))
            .py(sz(6.0))
            .child(
                widgets::checkbox("tick-all", all, some, cx)
                    .tooltip(widgets::tip(t(
                        cx,
                        if all {
                            "sidebar.unstageAll"
                        } else {
                            "sidebar.stageAll"
                        },
                    )))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if total > 0 {
                            this.stage(Vec::new(), !all, cx);
                        }
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(theme::FONT_MEDIUM)
                    .child(if total == 1 {
                        t(cx, "panels.oneChanged")
                    } else {
                        tf(cx, "sidebar.changesSummary", &[("n", &total.to_string())])
                    }),
            )
            .child(widgets::line_counts(added, deleted, cx));

        let list = if total == 0 {
            widgets::message(t(cx, "sidebar.upToDate"), cx).into_any_element()
        } else {
            uniform_list(
                "changes",
                total,
                cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                    let files: Vec<ChangedFile> = this
                        .changes()
                        .map(|c| {
                            c.files
                                .iter()
                                .skip(range.start)
                                .take(range.len())
                                .cloned()
                                .collect()
                        })
                        .unwrap_or_default();
                    files.into_iter().map(|f| this.change_row(f, cx)).collect()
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
            .child(head)
            .child(div().flex_1().min_h_0().child(list))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap(sz(8.0))
                    .p(sz(10.0))
                    .border_t_1()
                    .border_color(p.border)
                    .children(self.sync_line(cx))
                    .child(self.commit_help(total, cx))
                    .child(Textarea::new(&self.message).h(sz(66.0)))
                    .child(self.commit_buttons(cx)),
            )
            .into_any_element()
    }

    /// What the next commit would hold, in words.
    fn commit_help(&self, total: usize, cx: &mut Context<Self>) -> gpui::Div {
        let staged = self.staged_count();
        let text = if total == 0 {
            t(cx, "sidebar.commitNothing")
        } else if staged > 0 {
            tf(cx, "sidebar.commitStaged", &[("n", &staged.to_string())])
        } else {
            t(cx, "sidebar.commitSelect")
        };
        div()
            .text_size(sz(11.0))
            .text_color(palette(cx).muted)
            .child(text)
    }

    fn commit_buttons(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let staged = self.staged_count();
        let written = !self.message.read(cx).value().trim().is_empty();
        let ready = written && staged > 0 && self.busy.is_none();
        let hint = if staged == 0 {
            Some(t(cx, "sidebar.commitNeedsFiles"))
        } else if !written {
            Some(t(cx, "sidebar.commitNeedsMessage"))
        } else {
            None
        };
        let label = if self.busy == Some("commit") {
            "…".into()
        } else if staged > 0 {
            tf(cx, "sidebar.commitN", &[("n", &staged.to_string())])
        } else {
            t(cx, "sidebar.commit")
        };
        let commit = button("commit", "", Kind::Primary, cx)
            .flex_1()
            .min_w(sz(112.0))
            .when(!ready, |s| s.opacity(0.45).cursor_default())
            .child(icon("check", 13.0, p.accent_fg))
            .child(div().truncate().child(label))
            .when_some(hint, |s, hint| s.tooltip(widgets::tip(hint)))
            .on_click(cx.listener(|this, _, window, cx| this.commit(window, cx)));

        let snap = self.data().and_then(|d| d.snap.clone());
        let action = git::remote_action(snap.as_ref(), self.current_branch());
        let (label, mark, count) = match action {
            Remote::Fetch => (t(cx, "sidebar.fetch"), "refresh-cw", None),
            Remote::Update(n) => (t(cx, "sync.update"), "arrow-down", Some(n)),
            Remote::Push(n) => (t(cx, "sidebar.push"), "arrow-up", Some(n)),
            Remote::Publish => (t(cx, "sidebar.publish"), "arrow-up", None),
            Remote::Resolve => (t(cx, "sync.resolve"), "triangle-alert", None),
        };
        let remote_tip = match action {
            Remote::Fetch => t(cx, "sidebar.fetchHint"),
            Remote::Update(_) => t(cx, "sync.updateHint"),
            Remote::Resolve => t(cx, "sync.resolveHint"),
            Remote::Push(_) | Remote::Publish => {
                let branch = self.current_branch();
                let name = branch
                    .and_then(|b| b.upstream.clone().or_else(|| Some(b.name.clone())))
                    .unwrap_or_default();
                let key = if action == Remote::Publish {
                    "sidebar.publishHint"
                } else {
                    "sidebar.pushHint"
                };
                tf(cx, key, &[("name", &name)])
            }
        };
        let panel = cx.entity().downgrade();
        let busy = matches!(self.busy, Some("push" | "fetch" | "pull"));
        let remote = button("remote", "", Kind::Secondary, cx)
            .flex_grow(1.)
            .when(busy, |s| s.opacity(0.45))
            .child(if busy { "…".into() } else { label })
            .child(icon(mark, 12.0, p.fg))
            .children(count.filter(|n| *n > 0).map(|n| {
                div()
                    .text_size(sz(11.0))
                    .text_color(p.muted)
                    .child(n.to_string())
            }))
            .tooltip(widgets::tip(remote_tip))
            .on_click(cx.listener(move |this, _, window, cx| this.remote(action, window, cx)))
            // the other two are a right click away
            .context_menu(move |menu, _, cx| {
                let entry = |label, action: Remote| {
                    let panel = panel.clone();
                    PopupMenuItem::new(t(cx, label)).on_click(move |_, window, cx| {
                        let _ = panel.update(cx, |this, cx| this.remote(action, window, cx));
                    })
                };
                menu.item(entry("sidebar.fetch", Remote::Fetch))
                    .item(entry("sync.update", Remote::Update(0)))
                    .item(entry("sidebar.push", Remote::Push(0)))
            });
        // a narrow panel puts the second button on its own line
        div()
            .flex()
            .flex_wrap()
            .gap(sz(8.0))
            .child(commit)
            .child(remote)
    }

    fn change_row(&mut self, file: ChangedFile, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let tick = self.shown_tick(&file);
        let selected = self
            .data()
            .is_some_and(|d| d.selected.as_ref() == Some(&file.path));
        let mark = Mark::of(&file.status);
        let color = match mark {
            Mark::Added => p.ok,
            Mark::Deleted | Mark::Conflicted => p.danger,
            _ => p.warn,
        };
        let dir = dir_name(&file.path);
        let on = tick == Tick::On;
        let deleted = mark == Mark::Deleted;
        let (ticked_path, clicked) = (file.path.clone(), file.path.clone());
        let lines = tf(
            cx,
            "sidebar.linesChanged",
            &[
                ("added", &file.added.to_string()),
                ("deleted", &file.deleted.to_string()),
            ],
        );
        let title: SharedString = format!("{} · {}\n{lines}", file.path, t(cx, mark.key())).into();
        div()
            .id(ElementId::Name(SharedString::from(file.path.clone())))
            .h(sz(ROW_H))
            .w_full()
            .px(sz(8.0))
            .flex()
            .items_center()
            .gap(sz(8.0))
            .rounded(sz(theme::RADIUS_SM))
            .cursor_pointer()
            .when(selected, |s| s.bg(p.surface))
            .hover(|s| s.bg(p.hover))
            .child(
                widgets::checkbox("tick", on, tick == Tick::Mixed, cx)
                    .tooltip(widgets::tip(t(
                        cx,
                        if on {
                            "sidebar.unstageTip"
                        } else {
                            "sidebar.stageTip"
                        },
                    )))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.stage(vec![ticked_path.clone()], !on, cx);
                    })),
            )
            .child(file_image(
                base_name(&file.path),
                // git lists a new folder as one entry, with a slash at the end
                file.path.ends_with('/'),
                false,
                14.0,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .truncate()
                            .line_height(sz(16.0))
                            .child(base_name(&file.path).to_string()),
                    )
                    .when(!dir.is_empty(), |s| {
                        s.child(
                            div()
                                .truncate()
                                .line_height(sz(14.0))
                                .text_size(sz(10.5))
                                .text_color(p.subtle)
                                .child(dir),
                        )
                    }),
            )
            .child(widgets::line_counts(file.added, file.deleted, cx))
            .child(
                div()
                    .flex_none()
                    .max_w(sz(76.0))
                    .truncate()
                    .px(sz(5.0))
                    .rounded(sz(4.0))
                    .border_1()
                    .border_color(color.opacity(0.35))
                    .text_size(sz(10.0))
                    .text_color(color)
                    .child(t(cx, mark.key())),
            )
            .tooltip(widgets::tip(title))
            .on_click(
                cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                    if let Some(data) = this.data_mut() {
                        data.selected = Some(clicked.clone());
                    }
                    // one click shows the change in the preview tab, two keep the tab
                    let mode = if deleted {
                        FileMode::File
                    } else {
                        FileMode::Diff
                    };
                    let preview = event.click_count() == 1;
                    this.open_tab(clicked.clone(), mode, None, preview, window, cx);
                    cx.notify();
                }),
            )
            .into_any_element()
    }
}

/// What to say once an action went through. A new or switched branch shows itself.
fn done_key(kind: &str, message: Option<&str>) -> Option<&'static str> {
    Some(match (kind, message) {
        ("commit", _) => "sidebar.committed",
        ("push", _) => "sidebar.pushed",
        ("fetch", _) => "sidebar.fetched",
        ("pull", Some("updated")) => "sync.updated",
        ("pull", Some("ahead")) => "sync.aheadOnly",
        ("pull", _) => "sync.alreadyUpToDate",
        _ => return None,
    })
}

/// Why the update cannot go ahead now.
fn blockers(snap: &Snapshot) -> Vec<&'static str> {
    let mut out = Vec::new();
    if snap.active_agent {
        out.push("sync.blockedAgent");
    }
    if !snap.unsaved_in_arctri.is_empty() {
        out.push("sync.blockedUnsaved");
    }
    if snap.dirty_on_disk {
        out.push("sync.blockedDirty");
    }
    out
}
