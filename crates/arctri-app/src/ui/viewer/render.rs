//! The toolbar of a file tab and what is under it.
use super::super::components::{button, icon, icon_button, Kind};
use super::super::theme::{self, palette, sz};
use super::{images, kind, tip, FileView, MdMode, Save, Shape, ToggleMdMode};
use crate::i18n::t;
use crate::layout::FileMode;
use gpui::{div, prelude::*, AnyElement, Context, Window};
use gpui_component::diff::Diff;
use gpui_component::input::Editor;
use gpui_component::resizable::{h_resizable, resizable_panel};

/// The square icon buttons of the toolbar; the chosen one is filled.
fn tool(
    id: &'static str,
    name: &str,
    label: &str,
    on: bool,
    cx: &mut Context<FileView>,
) -> gpui::Stateful<gpui::Div> {
    let p = palette(cx);
    icon_button(id, name, cx)
        .size(sz(24.0))
        .when(on, |s| s.bg(p.hover))
        .tooltip(tip(t(cx, label)))
}

impl FileView {
    fn toolbar(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let p = palette(cx);
        let shape = self.shape();
        let path = self.tab.file_path().to_string();
        let rev = self.tab.rev.clone();
        let markdown = self.is_markdown() && self.text.is_some();
        let previewing = markdown && self.md_mode == MdMode::Preview;
        let editing = shape == Shape::Text && self.text.is_some() && !previewing;
        let changed = self.changes.filter(|_| rev.is_none());

        let name = div()
            .flex_1()
            .min_w(sz(80.0))
            .flex()
            .items_center()
            .gap(sz(6.0))
            .overflow_hidden()
            .font_family(theme::FONT_MONO)
            .text_size(sz(11.5))
            .child(div().min_w_0().truncate().child(path.clone()))
            .children(rev.as_ref().map(|r| {
                div()
                    .flex_none()
                    .text_color(p.muted)
                    .child(format!("@{}", r.get(..7).unwrap_or(r)))
            }))
            .when(self.dirty, |s| {
                s.child(div().flex_none().text_color(p.warn).child("●"))
            });

        let mut bar = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(sz(4.0))
            .min_h(sz(32.0))
            .px(sz(8.0))
            .py(sz(2.0))
            .border_b_1()
            .border_color(p.border)
            .text_size(sz(12.0))
            .child(name);

        if shape == Shape::Diff && rev.is_none() {
            bar =
                bar.child(
                    button("open-file", t(cx, "viewer.openFile"), Kind::Ghost, cx)
                        .h(sz(24.0))
                        .child(icon("file-text", 12.0, p.fg))
                        .tooltip(tip(t(cx, "viewer.openFileHint")))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.set_mode(FileMode::File, window, cx)
                        })),
                );
        }
        if let Some((added, deleted)) = changed.filter(|_| shape == Shape::Text) {
            bar =
                bar.child(
                    button("view-changes", t(cx, "viewer.viewChanges"), Kind::Ghost, cx)
                        .h(sz(24.0))
                        .text_color(p.warn)
                        .child(icon("file-diff", 12.0, p.warn))
                        .when(added > 0, |s| {
                            s.child(div().text_color(p.ok).child(format!("+{added}")))
                        })
                        .when(deleted > 0, |s| {
                            s.child(div().text_color(p.danger).child(format!("−{deleted}")))
                        })
                        .tooltip(tip(t(cx, "viewer.viewChangesHint")))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.set_mode(FileMode::Diff, window, cx)
                        })),
                );
        }
        if markdown {
            for (id, name, label, mode) in [
                ("md-preview", "eye", "viewer.mdPreview", MdMode::Preview),
                ("md-split", "columns-2", "viewer.mdSplit", MdMode::Split),
                ("md-source", "code-xml", "viewer.mdSource", MdMode::Source),
            ] {
                bar = bar.child(tool(id, name, label, self.md_mode == mode, cx).on_click(
                    cx.listener(move |this, _, window, cx| this.set_md_mode(mode, window, cx)),
                ));
            }
            let headings = self.preview.as_ref().map_or(0, |p| p.headings.len());
            if self.md_mode != MdMode::Source && headings >= 2 {
                bar = bar.child(
                    tool("md-outline", "list", "viewer.mdOutline", self.outline, cx).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.outline = !this.outline;
                            cx.notify();
                        }),
                    ),
                );
            }
        }
        if shape == Shape::Diff {
            bar = bar
                .child(
                    tool(
                        "diff-inline",
                        "rows-2",
                        "viewer.inline",
                        !self.side_by_side,
                        cx,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.set_side_by_side(false, cx))),
                )
                .child(
                    tool(
                        "diff-split",
                        "columns-2",
                        "viewer.sideBySide",
                        self.side_by_side,
                        cx,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.set_side_by_side(true, cx))),
                );
        }
        bar = bar.child(
            tool("insert-path", "at-sign", "viewer.insertPath", false, cx).on_click(cx.listener(
                |this, _, window, cx| {
                    let (session, path) = (
                        this.tab.session_id.clone(),
                        this.tab.file_path().to_string(),
                    );
                    this.store
                        .update(cx, |s, cx| s.insert_path(&session, &path, window, cx));
                },
            )),
        );
        let writable = self.text.as_ref().is_some_and(|x| !x.read_only);
        if shape == Shape::Text && writable && (!previewing || self.dirty) {
            bar = bar.child(
                tool("save", "save", "viewer.save", false, cx)
                    .when(!self.dirty, |s| s.opacity(0.4).cursor_default())
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            );
        }
        if editing {
            bar = bar.child(
                tool("wrap", "text-wrap", "viewer.wrap", self.wrap, cx)
                    .on_click(cx.listener(|this, _, window, cx| this.set_wrap(window, cx))),
            );
        }
        bar
    }

    /// The lines under the toolbar that say what is unusual about what is shown.
    fn banners(&mut self, cx: &mut Context<Self>) -> Vec<gpui::Div> {
        let p = palette(cx);
        let mut keys: Vec<(&'static str, bool)> = Vec::new();
        if self.stale {
            keys.push(("viewer.changed", true));
        }
        if let Some(key) = self.notice {
            keys.push((key, false));
        }
        if self.shape() == Shape::Diff && self.diff.as_ref().is_some_and(|d| d.added) {
            keys.push(("viewer.noHead", false));
        }
        if self.shape() == Shape::Text && self.text.as_ref().is_some_and(|x| x.read_only) {
            keys.push(("viewer.notUtf8", false));
        }
        keys.into_iter()
            .map(|(key, reload)| {
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(sz(8.0))
                    .px(sz(12.0))
                    .py(sz(3.0))
                    .border_b_1()
                    .border_color(p.border)
                    .text_size(sz(11.5))
                    .text_color(p.warn)
                    .child(div().flex_1().min_w_0().child(t(cx, key)))
                    .when(reload, |s| {
                        s.child(
                            button("reload", t(cx, "viewer.reload"), Kind::Secondary, cx)
                                .h(sz(22.0))
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.reload(window, cx)),
                                ),
                        )
                    })
            })
            .collect()
    }

    fn message(&mut self, key: &'static str, external: bool, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(sz(12.0))
            .p(sz(24.0))
            .text_color(p.muted)
            .text_size(sz(12.5))
            .child(t(cx, key))
            .when(external, |s| {
                s.child(
                    button(
                        "open-external",
                        t(cx, "viewer.openExternal"),
                        Kind::Secondary,
                        cx,
                    )
                    .child(icon("external-link", 12.0, p.fg))
                    .on_click(cx.listener(|this, _, _, cx| this.open_external(cx))),
                )
            })
            .into_any_element()
    }

    fn editor(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let text = self.text.as_ref()?;
        let _ = cx;
        Some(
            div()
                .size_full()
                .font_family(theme::FONT_MONO)
                .text_size(sz(12.5))
                .child(
                    Editor::new(&text.state)
                        .appearance(false)
                        .bordered(false)
                        .readonly(text.read_only)
                        .h(gpui::relative(1.0)),
                ),
        )
    }

    fn preview_element(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let view = cx.entity().downgrade();
        self.preview.as_ref().map(|p| p.element(view, cx))
    }

    fn content(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let loading =
            |this: &mut Self, cx: &mut Context<Self>| this.message("viewer.loading", false, cx);
        if let Some(key) = self.problem {
            return self.message(key, key != "viewer.notFound", cx);
        }
        match self.shape() {
            Shape::Text => {
                let markdown = self.is_markdown();
                let preview = self.md_mode == MdMode::Preview;
                let element = match (markdown, self.md_mode) {
                    (true, MdMode::Split) => match (self.editor(cx), self.preview_element(cx)) {
                        (Some(editor), Some(rendered)) => Some(
                            h_resizable("md-halves")
                                .child(resizable_panel().child(editor))
                                .child(resizable_panel().child(rendered))
                                .into_any_element(),
                        ),
                        _ => None,
                    },
                    (true, _) if preview => {
                        self.preview_element(cx).map(IntoElement::into_any_element)
                    }
                    _ => self.editor(cx).map(IntoElement::into_any_element),
                };
                match element {
                    Some(element) => element,
                    None => loading(self, cx),
                }
            }
            Shape::Diff => match &self.diff {
                Some(d) if d.unchanged => self.message("viewer.noChanges", false, cx),
                Some(d) => Diff::new(&d.state)
                    .header_visible(false)
                    .soft_wrap(self.wrap)
                    .size_full()
                    .into_any_element(),
                None => loading(self, cx),
            },
            Shape::Image => match &self.picture {
                Some(picture) => images::view(
                    &picture.clone(),
                    self.actual_size,
                    |this: &mut Self, actual, cx| {
                        this.actual_size = actual;
                        cx.notify();
                    },
                    cx,
                )
                .into_any_element(),
                None => loading(self, cx),
            },
            Shape::Pdf => match &self.pdf {
                Some(pdf) => pdf.clone().into_any_element(),
                None => loading(self, cx),
            },
        }
    }

    fn outline_menu(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = palette(cx);
        let preview = self
            .preview
            .as_ref()
            .filter(|_| self.outline && self.is_markdown() && self.md_mode != MdMode::Source)?;
        let rows: Vec<_> = preview
            .headings
            .iter()
            .enumerate()
            .map(|(i, h)| {
                let id = h.id.clone();
                div()
                    .id(("heading", i))
                    .flex_none()
                    .py(sz(4.0))
                    .pr(sz(10.0))
                    .pl(sz(10.0 + (h.level as f32 - 1.0) * 12.0))
                    .rounded(sz(theme::RADIUS_XS))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.hover))
                    .child(div().truncate().child(h.text.clone()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.outline = false;
                        if let Some(preview) = &this.preview {
                            preview.jump(&id, cx);
                        }
                        cx.notify();
                    }))
            })
            .collect();
        Some(
            div()
                .id("outline")
                .occlude()
                .absolute()
                .top(sz(4.0))
                .right(sz(8.0))
                .w(sz(260.0))
                .max_h(gpui::relative(0.8))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .p(sz(4.0))
                .rounded(sz(theme::RADIUS_SM))
                .border_1()
                .border_color(p.border_strong)
                .bg(p.panel)
                .shadow_md()
                .text_size(sz(12.0))
                .children(rows)
                .into_any_element(),
        )
    }
}

impl Render for FileView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let markdown = self.shape() == Shape::Text && kind::is_markdown(self.tab.file_path());
        let toolbar = self.toolbar(cx);
        let banners = self.banners(cx);
        let content = self.content(cx);
        let outline = self.outline_menu(cx);
        div()
            .key_context("FileView")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .text_color(p.fg)
            .on_action(cx.listener(|this, _: &Save, window, cx| this.save(window, cx)))
            .on_action(cx.listener(move |this, _: &ToggleMdMode, window, cx| {
                if markdown {
                    let next = match this.md_mode {
                        MdMode::Preview => MdMode::Source,
                        _ => MdMode::Preview,
                    };
                    this.set_md_mode(next, window, cx);
                }
            }))
            // Esc closes the tab, once nothing inside it takes it (a search bar, a selection)
            .on_action(
                cx.listener(|this, _: &gpui_component::input::Escape, window, cx| {
                    if this.outline {
                        this.outline = false;
                        return cx.notify();
                    }
                    let key = this.tab.key.clone();
                    let store = this.store.clone();
                    window.defer(cx, move |window, cx| {
                        store.update(cx, |s, cx| s.close_key(&key, window, cx));
                    });
                }),
            )
            .child(toolbar)
            .children(banners)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .child(content)
                    .children(outline),
            )
    }
}
