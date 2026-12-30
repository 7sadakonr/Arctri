//! Help > Keyboard Shortcuts. The keys of commands are read from the keymap, so the list cannot say something else
//! than what is bound; the rest are keys the terminal and the command bar take themselves.
use super::actions::*;
use super::theme::{self, palette, sz};
use crate::i18n::t;
use crate::platform::commands::{self, NewWorkspace, NextWorkspace, ZoomIn, ZoomOut, ZoomReset};
use gpui::{div, prelude::*, Action, App, SharedString, Window};
use gpui_component::WindowExt;

fn rows(cx: &App) -> Vec<(&'static str, String)> {
    let mac = cfg!(target_os = "macos");
    let bound = |a: &dyn Action| commands::shortcut(a, cx).join(" ");
    let primary = |key: &str| {
        if mac {
            format!("⌘{key}")
        } else {
            format!("Ctrl {key}")
        }
    };
    let ctrl = |key: &str| {
        if mac {
            format!("⌃{key}")
        } else {
            format!("Ctrl {key}")
        }
    };
    vec![
        ("cmd.palette", bound(&OpenPalette)),
        ("menu.newTerminal", bound(&NewTab)),
        ("menu.openFolder", bound(&OpenFolder)),
        ("menu.closeTab", bound(&CloseTab)),
        (
            "menu.nextTab",
            format!("{} / {}", bound(&NextTab), bound(&PreviousTab)),
        ),
        ("menu.gotoTab", primary("1 … 9")),
        ("menu.renameTab", bound(&RenameTab)),
        ("menu.selectBlock", primary("↑ / ↓")),
        ("menu.clearTerminal", ctrl("L")),
        ("cmd.richInput", ctrl("G")),
        ("menu.filesPanel", bound(&ToggleSidePanel)),
        ("cmd.space.toggleRail", bound(&ToggleRail)),
        ("cmd.space.new", bound(&NewWorkspace)),
        ("cmd.space.next", bound(&NextWorkspace)),
        ("menu.zoomIn", bound(&ZoomIn)),
        ("menu.zoomOut", bound(&ZoomOut)),
        ("menu.zoomReset", bound(&ZoomReset)),
        ("menu.settings", bound(&OpenSettings)),
    ]
}

pub fn show(window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, move |dialog, _, cx| {
        let p = palette(cx);
        let list = rows(cx).into_iter().map(|(label, keys)| {
            div()
                .flex()
                .justify_between()
                .gap(sz(16.0))
                .py(sz(5.0))
                .border_b_1()
                .border_color(p.border)
                .child(t(cx, label))
                .child(
                    div()
                        .flex_none()
                        .font_family(theme::FONT_MONO)
                        .text_color(p.muted)
                        .child(SharedString::from(keys)),
                )
        });
        dialog
            .title(t(cx, "menu.shortcuts"))
            .w(gpui::px(440.0))
            .child(div().flex().flex_col().text_size(sz(12.5)).children(list))
    });
}
