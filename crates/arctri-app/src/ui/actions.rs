//! What keys, menus and the command palette can ask for.
use crate::platform::commands::{NewWorkspace, NextWorkspace, PreviousWorkspace, RenameWorkspace};
use gpui::{actions, App, KeyBinding};

actions!(
    arctri,
    [
        NewTab,
        CloseTab,
        NextTab,
        PreviousTab,
        ToggleRail,
        ToggleSidePanel,
        OpenPalette,
        OpenSettings,
        OpenFolder,
        Dismiss,
        Quit,
        SplitRight,
        SplitDown,
        FocusNextPane,
        FocusPreviousPane,
        ZoomPane,
        PinTab,
        RenameTab,
        MoveToNewWindow,
        MoveToMainWindow
    ]
);

pub fn bind_keys(cx: &mut App) {
    let m = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl-shift"
    };
    // bindings want a 'static string; they are made once
    let chord = |key: &str| -> &'static str { format!("{m}-{key}").leak() };
    let primary = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    let plain = |key: &str| -> &'static str { format!("{primary}-{key}").leak() };
    cx.bind_keys([
        KeyBinding::new(chord("t"), NewTab, None),
        KeyBinding::new(chord("w"), CloseTab, None),
        // Tab belongs to the program in a terminal, not to the focus ring
        KeyBinding::new("tab", gpui::NoAction, Some("ArctriTerminal")),
        KeyBinding::new("shift-tab", gpui::NoAction, Some("ArctriTerminal")),
        KeyBinding::new("ctrl-tab", NextTab, None),
        KeyBinding::new("ctrl-shift-tab", PreviousTab, None),
        // Cmd+B as Mac apps have it (first, so that it is the one shown), then the old app's keys
        KeyBinding::new(chord("b"), ToggleSidePanel, None),
        KeyBinding::new(plain("shift-e"), ToggleSidePanel, None),
        KeyBinding::new(plain("shift-b"), ToggleRail, None),
        KeyBinding::new(chord("k"), OpenPalette, None),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-shift-p"
            } else {
                "ctrl-shift-p"
            },
            OpenPalette,
            None,
        ),
        KeyBinding::new("f2", RenameTab, None),
        // in the file tree it renames the file
        KeyBinding::new("f2", gpui::NoAction, Some("ArctriTree")),
        // and copy takes the picked files, not the terminal's selection
        KeyBinding::new(plain("c"), gpui::NoAction, Some("ArctriTree")),
        KeyBinding::new("shift-f2", RenameWorkspace, None),
        KeyBinding::new(plain("shift-n"), NewWorkspace, None),
        KeyBinding::new("ctrl-alt-down", NextWorkspace, None),
        KeyBinding::new("ctrl-alt-up", PreviousWorkspace, None),
        KeyBinding::new(plain(","), OpenSettings, None),
        KeyBinding::new(plain("o"), OpenFolder, None),
        KeyBinding::new(plain("q"), Quit, None),
    ]);
    if cfg!(target_os = "macos") {
        cx.bind_keys([KeyBinding::new("cmd-b", ToggleSidePanel, None)]);
    }
}
