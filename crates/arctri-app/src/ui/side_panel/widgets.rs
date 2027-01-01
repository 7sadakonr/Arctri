//! Small pieces the views of the panel share.
use super::super::components::icon;
use super::super::theme::{self, palette, sz};
use gpui::{div, prelude::*, AnyView, App, ElementId, Hsla, SharedString, Stateful, Window};
use gpui_component::tooltip::Tooltip;

pub fn tip(text: SharedString) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
}

/// A line where a list would be: empty, loading, not a repository.
pub fn message(text: impl Into<SharedString>, cx: &App) -> gpui::Div {
    div()
        .px(sz(12.0))
        .py(sz(8.0))
        .text_size(sz(12.0))
        .text_color(palette(cx).muted)
        .child(text.into())
}

/// The square tick of a changed file: filled when in the commit, a dash when only partly.
pub fn checkbox(id: impl Into<ElementId>, on: bool, mixed: bool, cx: &App) -> Stateful<gpui::Div> {
    let p = palette(cx);
    let filled = on || mixed;
    div()
        .id(id)
        .size(sz(15.0))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(sz(5.0))
        .border_1()
        .border_color(if filled { p.accent } else { p.subtle })
        .when(filled, |s| s.bg(p.accent))
        .cursor_pointer()
        .when(filled, |s| {
            s.child(icon(if on { "check" } else { "minus" }, 11.0, p.accent_fg))
        })
}

/// `+18 -14`, as git counted them.
pub fn line_counts(added: u64, deleted: u64, cx: &App) -> gpui::Div {
    let p = palette(cx);
    let figure = |text: String, color: Hsla| div().text_color(color).child(text);
    div()
        .flex()
        .flex_none()
        .gap(sz(6.0))
        .font_family(theme::FONT_MONO)
        .text_size(sz(10.5))
        .when(added > 0, |s| s.child(figure(format!("+{added}"), p.ok)))
        .when(deleted > 0, |s| {
            s.child(figure(format!("-{deleted}"), p.danger))
        })
}

/// The invisible strip a column is resized by. Place it with `.left_0()` or `.right_0()`.
pub fn resize_handle(id: &'static str) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .absolute()
        .top_0()
        .bottom_0()
        .w(sz(5.0))
        .cursor_col_resize()
}
