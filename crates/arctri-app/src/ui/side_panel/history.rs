//! The latest commits of the current branch. Opening one lists the files it changed.
use super::super::components::{file_image, icon};
use super::super::git::{self, base_name, dir_name, Commit, CommitFile};
use super::super::theme::{self, palette, sz};
use super::{widgets, SidePanel};
use crate::i18n::t;
use crate::layout::FileMode;
use gpui::{div, prelude::*, uniform_list, AnyElement, Context, ElementId, SharedString};
use serde_json::json;

const ROW_H: f32 = 42.0;

enum Line {
    Commit(Commit, bool),
    File(CommitFile),
    /// Under an open commit with no files to list: reading, unreadable or empty.
    Note(&'static str),
}

impl SidePanel {
    fn history_lines(&self) -> Vec<Line> {
        let Some(data) = self.data() else {
            return Vec::new();
        };
        let Some(Some(log)) = &data.log else {
            return Vec::new();
        };
        let mut lines = Vec::new();
        for c in log {
            let open = data.open_commit.as_ref() == Some(&c.hash);
            lines.push(Line::Commit(c.clone(), open));
            if !open {
                continue;
            }
            match data.commit_files.get(&c.hash) {
                None => lines.push(Line::Note("")),
                Some(None) => lines.push(Line::Note("viewer.failed")),
                Some(Some(files)) if files.is_empty() => lines.push(Line::Note("sidebar.noFiles")),
                Some(Some(files)) => lines.extend(files.iter().cloned().map(Line::File)),
            }
        }
        lines
    }

    fn toggle_commit(&mut self, hash: String, cx: &mut Context<Self>) {
        let Some(id) = self.tab.as_ref().map(|t| t.id.clone()) else {
            return;
        };
        let Some(data) = self.data_mut() else {
            return;
        };
        let open = data.open_commit.as_ref() != Some(&hash);
        data.open_commit = open.then(|| hash.clone());
        if open && !data.commit_files.contains_key(&hash) {
            self.fetch::<Vec<CommitFile>>(
                "git:commitFiles",
                json!({ "sessionId": id, "hash": hash }),
                cx,
                move |this, files, _| {
                    if let Some(data) = this.data.get_mut(&id) {
                        data.commit_files.insert(hash, files);
                    }
                },
            );
        }
        cx.notify();
    }

    pub(super) fn history_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        match self.data().and_then(|d| d.log.as_ref()) {
            None => return widgets::message("…", cx).into_any_element(),
            Some(None) => return widgets::message(t(cx, "sidebar.notGit"), cx).into_any_element(),
            Some(Some(log)) if log.is_empty() => {
                return widgets::message(t(cx, "sidebar.noCommits"), cx).into_any_element()
            }
            Some(Some(_)) => {}
        }
        let count = self.history_lines().len();
        uniform_list(
            "history",
            count,
            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                this.history_lines()
                    .into_iter()
                    .enumerate()
                    .skip(range.start)
                    .take(range.len())
                    .map(|(i, line)| match line {
                        Line::Commit(c, open) => this.commit_row(c, open, cx),
                        Line::File(f) => this.commit_file_row(i, f, cx),
                        Line::Note(key) => {
                            let text = if key.is_empty() {
                                "…".into()
                            } else {
                                t(cx, key)
                            };
                            div()
                                .h(sz(ROW_H))
                                .pl(sz(22.0))
                                .child(widgets::message(text, cx))
                                .into_any_element()
                        }
                    })
                    .collect()
            }),
        )
        .size_full()
        .px(sz(6.0))
        .pb(sz(6.0))
        .into_any_element()
    }

    fn commit_row(&mut self, c: Commit, open: bool, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let hash = c.hash.clone();
        let title: SharedString = format!("{} · {}\n{}", c.short, c.author, c.subject).into();
        div()
            .id(ElementId::Name(SharedString::from(c.hash.clone())))
            .h(sz(ROW_H))
            .w_full()
            .px(sz(6.0))
            .flex()
            .items_center()
            .gap(sz(6.0))
            .rounded(sz(theme::RADIUS_SM))
            .cursor_pointer()
            .when(open, |s| s.bg(p.surface))
            .hover(|s| s.bg(p.hover))
            .child(icon(
                if open {
                    "chevron-down"
                } else {
                    "chevron-right"
                },
                11.0,
                p.subtle,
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
                            .child(c.subject.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(sz(6.0))
                            .overflow_hidden()
                            .line_height(sz(15.0))
                            .text_size(sz(10.5))
                            .text_color(p.subtle)
                            .child(div().min_w_0().truncate().child(c.author.clone()))
                            .child(div().flex_none().child(git::relative_time(cx, c.time)))
                            .children(c.refs.iter().take(2).map(|r| {
                                div()
                                    .flex_none()
                                    .px(sz(5.0))
                                    .rounded_full()
                                    .bg(p.border)
                                    .text_color(p.fg)
                                    .child(r.clone())
                            })),
                    ),
            )
            .tooltip(widgets::tip(title))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_commit(hash.clone(), cx)))
            .into_any_element()
    }

    fn commit_file_row(&mut self, i: usize, f: CommitFile, cx: &mut Context<Self>) -> AnyElement {
        let hash = self.data().and_then(|d| d.open_commit.clone());
        let opened = f.path.clone();
        let p = palette(cx);
        let color = match f.status.as_str() {
            "A" => p.ok,
            "D" => p.danger,
            _ => p.warn,
        };
        let dir = dir_name(&f.path);
        let title: SharedString = f.path.clone().into();
        div()
            .id(("commit-file", i))
            .h(sz(ROW_H))
            .w_full()
            .pl(sz(28.0))
            .pr(sz(8.0))
            .flex()
            .items_center()
            .gap(sz(8.0))
            .child(file_image(base_name(&f.path), false, false, 14.0))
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
                            .child(base_name(&f.path).to_string()),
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
            .child(widgets::line_counts(f.added, f.deleted, cx))
            .child(
                div()
                    .w(sz(10.0))
                    .flex_none()
                    .font_family(theme::FONT_MONO_MEDIUM)
                    .text_size(sz(10.5))
                    .text_color(color)
                    .child(f.status.clone()),
            )
            .tooltip(widgets::tip(title))
            .cursor_pointer()
            .hover(|s| s.bg(p.hover))
            .rounded(sz(theme::RADIUS_SM))
            .on_click(cx.listener(move |this, _, window, cx| {
                if let Some(hash) = hash.clone() {
                    let path = opened.clone();
                    this.open_tab(path, FileMode::Diff, Some(hash), false, window, cx);
                }
            }))
            .into_any_element()
    }
}
