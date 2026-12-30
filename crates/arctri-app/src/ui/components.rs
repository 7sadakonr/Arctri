//! The few shapes the whole interface is made of. Screens build on these so that corners, sizes and hover states
//! stay the same everywhere.
use super::theme::{self, palette, sz};
use gpui::{
    div, prelude::*, svg, App, Context, DismissEvent, ElementId, Global, Hsla, SharedString,
    Stateful, Svg, WeakEntity, Window,
};
use gpui_component::menu::PopupMenu;

/// A lucide icon by its file name, e.g. `git-branch`.
pub fn icon(name: &str, size: f32, color: Hsla) -> Svg {
    svg()
        .path(SharedString::from(format!("icons/{name}.svg")))
        .size(sz(size))
        .flex_none()
        .text_color(color)
}

/// The logo of an agent CLI, by its id (`claude-code`, `codex`, `antigravity`).
pub fn agent_logo(agent: &str, size: f32, cx: &App) -> Svg {
    let (file, color) = match agent {
        "codex" => ("codex", palette(cx).fg),
        "antigravity" => ("antigravity", gpui::rgb(0x4285f4).into()),
        _ => ("claude-code", gpui::rgb(0xd97757).into()),
    };
    svg()
        .path(SharedString::from(format!("agents/{file}.svg")))
        .size(sz(size))
        .flex_none()
        .text_color(color)
}

/// The icon of a file or folder, in the colours of its type.
pub fn file_image(name: &str, is_dir: bool, open: bool, size: f32) -> gpui::Img {
    gpui::img(crate::icons::file_icon(name, is_dir, open))
        .size(sz(size))
        .flex_none()
}

/// A rounded, bordered card: the panels of the window and the command blocks.
pub fn panel(cx: &App) -> gpui::Div {
    let p = palette(cx);
    div()
        .bg(p.panel)
        .border_1()
        .border_color(p.border)
        .rounded(sz(theme::RADIUS_LG))
}

/// A square button with one icon. Add `.on_click` to it.
pub fn icon_button(id: impl Into<ElementId>, name: &str, cx: &App) -> Stateful<gpui::Div> {
    let p = palette(cx);
    div()
        .id(id)
        .size(sz(28.0))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(sz(theme::RADIUS_SM))
        .cursor_pointer()
        .hover(|s| s.bg(p.hover))
        .child(icon(name, 15.0, p.muted))
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    /// The one thing to do: filled with the accent.
    Primary,
    /// Bordered.
    Secondary,
    /// No frame until the pointer is over it.
    Ghost,
}

/// A text button. Add `.on_click` to it.
pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    kind: Kind,
    cx: &App,
) -> Stateful<gpui::Div> {
    let p = palette(cx);
    let base = div()
        .id(id)
        .h(sz(30.0))
        .px(sz(12.0))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(sz(6.0))
        .rounded(sz(theme::RADIUS_SM))
        .text_size(sz(12.5))
        .cursor_pointer()
        .child(label.into());
    match kind {
        Kind::Primary => base
            .bg(p.accent)
            .text_color(p.accent_fg)
            .hover(|s| s.opacity(0.88)),
        Kind::Secondary => base
            .border_1()
            .border_color(p.border_strong)
            .text_color(p.fg)
            .hover(|s| s.bg(p.hover)),
        Kind::Ghost => base.text_color(p.fg).hover(|s| s.bg(p.hover)),
    }
}

/// An on/off switch. Add `.on_click` to it.
pub fn switch(id: impl Into<ElementId>, on: bool, cx: &App) -> Stateful<gpui::Div> {
    let p = palette(cx);
    div()
        .id(id)
        .w(sz(34.0))
        .h(sz(20.0))
        .flex_none()
        .flex()
        .items_center()
        .p(sz(2.0))
        .rounded_full()
        .cursor_pointer()
        .bg(if on { p.accent } else { p.border_strong })
        .when(on, |s| s.justify_end())
        .child(
            div()
                .size(sz(16.0))
                .rounded_full()
                .bg(if on { p.accent_fg } else { p.panel }),
        )
}

/// A small pill: a branch name, a key, an exit code.
pub fn chip(label: impl Into<SharedString>, cx: &App) -> gpui::Div {
    let p = palette(cx);
    div()
        .px(sz(8.0))
        .py(sz(2.0))
        .rounded_full()
        .bg(p.surface)
        .text_size(sz(11.0))
        .text_color(p.muted)
        .child(label.into())
}

/// The context menu that is open. A tooltip of what it was opened from would lie on top of it.
struct OpenMenu(Option<WeakEntity<PopupMenu>>);

impl Global for OpenMenu {}

/// Called by the builder of a context menu whose trigger has a tooltip.
pub fn menu_opened(window: &mut Window, cx: &mut Context<PopupMenu>) {
    let menu = cx.entity();
    cx.set_global(OpenMenu(Some(menu.downgrade())));
    window
        .subscribe(&menu, cx, |_, _: &DismissEvent, window, cx| {
            cx.set_global(OpenMenu(None));
            window.refresh();
        })
        .detach();
    window.refresh();
}

pub fn menu_is_open(cx: &App) -> bool {
    cx.try_global::<OpenMenu>()
        .and_then(|m| m.0.as_ref())
        .is_some_and(|m| m.upgrade().is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    #[gpui::test]
    fn a_context_menu_is_open_until_it_is_dismissed(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let cx = cx.add_empty_window();
        let menu = cx.update(|window, cx| {
            assert!(!menu_is_open(cx));
            PopupMenu::build(window, cx, |menu, window, cx| {
                menu_opened(window, cx);
                menu
            })
        });
        cx.update(|_, cx| assert!(menu_is_open(cx)));
        cx.update(|_, cx| menu.update(cx, |_, cx| cx.emit(DismissEvent)));
        cx.update(|_, cx| assert!(!menu_is_open(cx)));
    }
}
