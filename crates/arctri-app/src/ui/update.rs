//! The "Update" button of the title bar and what it opens (`features/update`).
use super::components::{button, Kind};
use super::theme::{palette, sz};
use crate::i18n::{t, tf};
use crate::platform::update::{self, Phase, Updates};
use crate::platform::VERSION;
use crate::store::Store;
use gpui::{div, prelude::*, App, Entity, Window};
use gpui_component::WindowExt;

/// Shown only while there is something to get.
pub fn pill(cx: &App) -> Option<impl IntoElement> {
    let Phase::Available(version) = &cx.try_global::<Updates>()?.phase else {
        return None;
    };
    let version = version.clone();
    Some(
        button("update", t(cx, "update.button"), Kind::Primary, cx)
            .h(sz(26.0))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, window, cx| dialog(version.clone(), window, cx)),
    )
}

fn dialog(version: String, window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, move |dialog, _, cx| {
        let p = palette(cx);
        let line = |label: &str, value: String| {
            div()
                .flex()
                .justify_between()
                .child(div().text_color(p.muted).child(t(cx, label)))
                .child(value)
        };
        let page = update::release_page(&version);
        dialog
            .title(t(cx, "update.title"))
            .w(gpui::px(440.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(sz(8.0))
                    .text_size(sz(13.0))
                    .child(line("update.current", VERSION.to_string()))
                    .child(line("update.latest", version.clone()))
                    .child(
                        div()
                            .text_size(sz(12.0))
                            .text_color(p.muted)
                            .child(t(cx, "update.manualOnly")),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(sz(8.0))
                            .child(
                                button("update-later", t(cx, "update.later"), Kind::Ghost, cx)
                                    .on_click(|_, window, cx| window.close_dialog(cx)),
                            )
                            .child(
                                button(
                                    "update-get",
                                    t(cx, "update.downloadFromGitHub"),
                                    Kind::Primary,
                                    cx,
                                )
                                .on_click(move |_, window, cx| {
                                    cx.open_url(&page);
                                    window.close_dialog(cx);
                                }),
                            ),
                    ),
            )
    });
}

/// "Check for updates" of the settings: the answer comes as a toast, or as the dialog when there is a new version.
pub fn check_now(store: &Entity<Store>, window: &mut Window, cx: &mut App) {
    let checking = update::check(store, cx);
    super::notify::toast(t(cx, "update.checking"), None, window, cx);
    window
        .spawn(cx, async move |cx| {
            checking.await;
            let _ = cx.update(|window, cx| {
                let text = match cx.default_global::<Updates>().phase.clone() {
                    Phase::Available(version) => return dialog(version, window, cx),
                    Phase::UpToDate => t(cx, "update.upToDate"),
                    Phase::Failed(key) => tf(cx, key, &[("message", "")]),
                    Phase::Idle | Phase::Checking => return,
                };
                super::notify::toast(text, None, window, cx);
            });
        })
        .detach();
}
