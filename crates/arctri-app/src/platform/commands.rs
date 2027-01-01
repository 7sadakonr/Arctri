//! One command, three ways in: the menu bar, the keyboard and the command palette. They all read this list, so a
//! title or an enabled state is written once; the shortcut shown is the one that is really bound.
use super::{recent, request, Request, REPO};
use crate::i18n::{t, tf};
use crate::layout::Edge;
use crate::store::{Launch, Overlay, Store};
use crate::ui::actions::*;
use crate::ui::status::{self, TabStatus};
use crate::windows;
use arctri_core::types::SessionInfo;
use gpui::{
    actions, Action, App, ClipboardItem, Entity, InteractiveElement, KeyBinding, Modifiers,
    SharedString, Window,
};
use serde_json::{json, Value};

actions!(
    arctri,
    [
        CloneRepository,
        FindSession,
        ZoomIn,
        ZoomOut,
        ZoomReset,
        ThemeDark,
        ThemeLight,
        ThemeSystem,
        ClearTerminal,
        RestartTerminal,
        RevealFolder,
        CopyFolderPath,
        ClearRecent,
        AgentSettings,
        ShowDocs,
        ReportIssue,
        ReleaseNotes,
        About,
        ShowShortcuts,
        CopyDiagnostics,
        CopyLog,
        StopAllAndQuit,
        NewWorkspace,
        ReopenWorkspace,
        RenameWorkspace,
        NextWorkspace,
        PreviousWorkspace,
        OpenChanges,
        SwitchBranch,
        CheckUpdates,
        Hide,
        HideOthers,
        ShowAll,
        Minimize,
    ]
);

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = arctri, no_json)]
pub struct NewTerminalWith {
    pub profile: String,
}

#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = arctri, no_json)]
pub struct OpenRecent {
    pub index: usize,
}

/// Mod+1…9: the recent project of that number while no tab is open, else the tab of that number.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = arctri, no_json)]
pub struct Number {
    pub n: usize,
}

const PRIMARY: &str = if cfg!(target_os = "macos") {
    "cmd"
} else {
    "ctrl"
};

/// The keys these commands add to the ones in `ui/actions.rs`.
pub fn bind_keys(cx: &mut App) {
    let plain = |key: &str| -> &'static str { format!("{PRIMARY}-{key}").leak() };
    let mut keys = vec![
        KeyBinding::new(plain("="), ZoomIn, None),
        KeyBinding::new(plain("+"), ZoomIn, None),
        KeyBinding::new(plain("-"), ZoomOut, None),
        KeyBinding::new(plain("0"), ZoomReset, None),
        KeyBinding::new("escape", Dismiss, Some("Dialog")),
    ];
    for n in 1..=9 {
        keys.push(KeyBinding::new(plain(&n.to_string()), Number { n }, None));
    }
    if cfg!(target_os = "macos") {
        keys.push(KeyBinding::new("cmd-h", Hide, None));
        keys.push(KeyBinding::new("cmd-alt-h", HideOthers, None));
        keys.push(KeyBinding::new("cmd-m", Minimize, None));
    }
    cx.bind_keys(keys);
}

/// The keys bound to a command, one label per key, as the platform writes them.
pub fn shortcut(action: &dyn Action, cx: &App) -> Vec<String> {
    let keymap = cx.key_bindings();
    let keymap = keymap.borrow();
    let Some(binding) = keymap.bindings_for_action(action).next() else {
        return Vec::new();
    };
    binding
        .keystrokes()
        .iter()
        .map(|k| label(&k.inner().modifiers, &k.inner().key))
        .collect()
}

fn label(m: &Modifiers, key: &str) -> String {
    let mac = cfg!(target_os = "macos");
    let key = match key {
        "tab" => "Tab".to_string(),
        "escape" => "Esc".to_string(),
        "up" => "↑".to_string(),
        "down" => "↓".to_string(),
        k => k.to_uppercase(),
    };
    let held = [
        (m.control, "⌃", "Ctrl"),
        (m.alt, "⌥", "Alt"),
        (m.shift, "⇧", "Shift"),
        (m.platform, "⌘", "Win"),
    ];
    let mut out: Vec<&str> = held
        .iter()
        .filter(|h| h.0)
        .map(|h| if mac { h.1 } else { h.2 })
        .collect();
    out.push(&key);
    out.join(if mac { "" } else { " " })
}

pub struct Command {
    pub title: SharedString,
    /// Extra words the palette also searches.
    pub keywords: String,
    pub icon: &'static str,
    pub action: Box<dyn Action>,
    /// Listed above the sessions while nothing is typed; the others follow them.
    pub common: bool,
}

/// Every command that can run right now.
pub fn all(store: &Store, cx: &App) -> Vec<Command> {
    let has_tab = store.active_tab().is_some();
    let has_folder = store.active_tab().is_some_and(|t| t.info.cwd.is_some());
    let mut out: Vec<Command> = Vec::new();
    let mut add =
        |title: SharedString, keywords: &str, icon: &'static str, action: Box<dyn Action>| {
            out.push(Command {
                keywords: keywords.to_string(),
                icon,
                common: [
                    "menu.newTerminal",
                    "menu.openFolder",
                    "menu.clone",
                    "menu.filesPanel",
                    "menu.clearTerminal",
                    "menu.settings",
                ]
                .iter()
                .any(|key| title == t(cx, key)),
                title,
                action,
            })
        };
    add(
        t(cx, "menu.newTerminal"),
        "create shell tab เปิด เทอร์มินัล แท็บใหม่",
        "plus",
        Box::new(NewTab),
    );
    add(
        t(cx, "menu.openFolder"),
        "project โปรเจกต์ โฟลเดอร์",
        "folder-open",
        Box::new(OpenFolder),
    );
    add(
        t(cx, "menu.clone"),
        "git repository โคลน",
        "git-fork",
        Box::new(CloneRepository),
    );
    if has_tab {
        add(t(cx, "menu.closeTab"), "ปิดแท็บ", "x", Box::new(CloseTab));
        add(
            t(cx, "cmd.findSession"),
            "switch tab search agent สลับแท็บ",
            "search",
            Box::new(FindSession),
        );
        if store.tabs.len() > 1 {
            add(t(cx, "menu.nextTab"), "", "arrow-right", Box::new(NextTab));
            add(
                t(cx, "menu.prevTab"),
                "",
                "arrow-left",
                Box::new(PreviousTab),
            );
        }
        add(
            t(cx, "menu.renameTab"),
            "rename title เปลี่ยนชื่อ",
            "pencil",
            Box::new(RenameTab),
        );
        add(
            t(cx, "cmd.pinTab"),
            "unpin keep ปักหมุด",
            "pin",
            Box::new(PinTab),
        );
        add(
            t(cx, "cmd.splitRight"),
            "pane group split side แบ่ง",
            "panel-right",
            Box::new(SplitRight),
        );
        add(
            t(cx, "cmd.splitDown"),
            "pane group split below แบ่ง",
            "panel-bottom",
            Box::new(SplitDown),
        );
        if store.layout.groups.len() > 1 {
            add(
                t(cx, "cmd.focusNextPane"),
                "pane group ช่อง",
                "arrow-right",
                Box::new(FocusNextPane),
            );
            add(
                t(cx, "cmd.focusPrevPane"),
                "pane group ช่อง",
                "arrow-left",
                Box::new(FocusPreviousPane),
            );
        }
        add(
            t(cx, "cmd.zoomPane"),
            "pane group maximize fullscreen ขยาย",
            "maximize-2",
            Box::new(ZoomPane),
        );
        let (key, action): (&str, Box<dyn Action>) = if store.aux {
            ("tab.moveToMain", Box::new(MoveToMainWindow))
        } else {
            ("tab.moveToNewWindow", Box::new(MoveToNewWindow))
        };
        add(t(cx, key), "window detach หน้าต่าง", "external-link", action);
        add(
            t(cx, "menu.clearTerminal"),
            "cls ล้างจอ",
            "square-terminal",
            Box::new(ClearTerminal),
        );
        add(
            t(cx, "menu.restart"),
            "เริ่มใหม่",
            "rotate-cw",
            Box::new(RestartTerminal),
        );
    }
    if has_folder {
        let reveal = if cfg!(target_os = "macos") {
            "menu.showFolderMac"
        } else {
            "menu.showFolder"
        };
        add(
            t(cx, reveal),
            "explorer finder",
            "folder",
            Box::new(RevealFolder),
        );
        add(
            t(cx, "toolbar.copyPath"),
            "คัดลอกตำแหน่ง",
            "copy",
            Box::new(CopyFolderPath),
        );
    }
    add(
        t(cx, "cmd.space.new"),
        "worktree workspace folder เวิร์กสเปซ ใหม่",
        "plus",
        Box::new(NewWorkspace),
    );
    add(
        t(cx, "cmd.space.reopenClosed"),
        "restore undo close workspace กู้คืน",
        "clock",
        Box::new(ReopenWorkspace),
    );
    add(
        t(cx, "cmd.space.rename"),
        "workspace เปลี่ยนชื่อ",
        "pencil",
        Box::new(RenameWorkspace),
    );
    add(
        t(cx, "cmd.space.next"),
        "workspace ถัดไป",
        "arrow-down",
        Box::new(NextWorkspace),
    );
    add(
        t(cx, "cmd.space.prev"),
        "workspace ก่อนหน้า",
        "arrow-up",
        Box::new(PreviousWorkspace),
    );
    if has_folder {
        add(
            t(cx, "cmd.openChanges"),
            "git diff modified การเปลี่ยนแปลง",
            "diff",
            Box::new(OpenChanges),
        );
        add(
            t(cx, "cmd.switchBranch"),
            "git checkout สาขา",
            "git-branch",
            Box::new(SwitchBranch),
        );
    }
    add(
        t(cx, "menu.checkUpdates"),
        "update version อัปเดต",
        "download",
        Box::new(CheckUpdates),
    );
    add(
        t(cx, "menu.filesPanel"),
        "files sidebar panel แผงข้าง",
        "panel-right",
        Box::new(ToggleSidePanel),
    );
    add(
        t(cx, "cmd.space.toggleRail"),
        "workspaces agents",
        "panel-left",
        Box::new(ToggleRail),
    );
    for profile in &store.profiles {
        add(
            tf(cx, "system.newWith", &[("name", &profile.label)]),
            "shell profile เชลล์",
            "terminal",
            Box::new(NewTerminalWith {
                profile: profile.id.clone(),
            }),
        );
    }
    add(
        t(cx, "menu.zoomIn"),
        "ขยาย ตัวอักษรใหญ่",
        "plus",
        Box::new(ZoomIn),
    );
    add(t(cx, "menu.zoomOut"), "ย่อ", "minus", Box::new(ZoomOut));
    add(
        t(cx, "menu.zoomReset"),
        "100%",
        "rotate-ccw",
        Box::new(ZoomReset),
    );
    add(
        t(cx, "system.themeDark"),
        "theme ธีม มืด",
        "moon",
        Box::new(ThemeDark),
    );
    add(
        t(cx, "system.themeLight"),
        "theme ธีม สว่าง",
        "sun",
        Box::new(ThemeLight),
    );
    add(
        t(cx, "system.themeSystem"),
        "theme ธีม ตามระบบ",
        "monitor",
        Box::new(ThemeSystem),
    );
    add(
        t(cx, "menu.settings"),
        "preferences options ตั้งค่า",
        "settings",
        Box::new(OpenSettings),
    );
    add(
        t(cx, "system.agentSettings"),
        "claude codex antigravity เอเจนต์",
        "sparkles",
        Box::new(AgentSettings),
    );
    add(
        t(cx, "settings.diagnostics"),
        "debug ปัญหา",
        "copy",
        Box::new(CopyDiagnostics),
    );
    add(
        t(cx, "settings.copyLog"),
        "debug บันทึก",
        "copy",
        Box::new(CopyLog),
    );
    add(
        t(cx, "env.docs"),
        "help คู่มือ ช่วยเหลือ",
        "info",
        Box::new(ShowDocs),
    );
    add(
        t(cx, "env.support"),
        "bug แจ้งปัญหา",
        "external-link",
        Box::new(ReportIssue),
    );
    add(
        t(cx, "system.releaseNotes"),
        "update version อัปเดต รุ่น",
        "download",
        Box::new(ReleaseNotes),
    );
    add(t(cx, "menu.about"), "version รุ่น", "info", Box::new(About));
    add(
        t(cx, "menu.shortcuts"),
        "keys help คีย์ลัด",
        "info",
        Box::new(ShowShortcuts),
    );
    if store.prefs.background_daemon {
        add(
            t(cx, "cmd.app.quitAll"),
            "exit stop ออก",
            "x",
            Box::new(StopAllAndQuit),
        );
    }
    out
}

fn cwd_path(store: &Store) -> Option<String> {
    Some(store.active_tab()?.info.cwd.as_ref()?.path().to_string())
}

/// Shows settings at one of its categories.
pub fn open_settings(
    store: &Entity<Store>,
    category: &'static str,
    window: &mut Window,
    cx: &mut App,
) {
    request(Request::Settings(category), cx);
    store.update(cx, |s, cx| s.show(Some(Overlay::Settings), window, cx));
}

fn open_palette(store: &Entity<Store>, mode: Request, window: &mut Window, cx: &mut App) {
    request(mode, cx);
    store.update(cx, |s, cx| s.show(Some(Overlay::Palette), window, cx));
}

pub fn open_recent(store: &Entity<Store>, index: usize, window: &mut Window, cx: &mut App) {
    store.update(cx, |s, cx| {
        let Some(project) = s.prefs.recent_projects.get(index).cloned() else {
            return;
        };
        let launch = Launch {
            cwd: serde_json::to_value(&project).ok(),
            ..Launch::default()
        };
        s.open(launch, window, cx);
    });
}

pub fn forget_recent(store: &Entity<Store>, index: usize, cx: &mut App) {
    store.update(cx, |s, cx| {
        if let Some(project) = s.prefs.recent_projects.get(index) {
            let next = recent::without(&s.prefs.recent_projects, project);
            s.set_prefs(json!({ "recentProjects": next }), cx);
        }
    });
}

pub fn set_pref(store: &Entity<Store>, patch: Value, cx: &mut App) {
    store.update(cx, |s, cx| s.set_prefs(patch, cx));
}

/// Puts what a core channel answers on the clipboard, as text.
pub fn copy_answer(store: &Entity<Store>, channel: &'static str, cx: &mut App) {
    let answer = store.read(cx).backend.call(channel, Value::Null);
    cx.spawn(async move |cx| {
        let Ok(Ok(value)) = answer.await else {
            return;
        };
        let text = match value {
            Value::String(text) => text,
            Value::Array(lines) => lines
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join("\n"),
            other => serde_json::to_string_pretty(&other).unwrap_or_default(),
        };
        cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string(text)));
    })
    .detach();
}

const SCALES: [f32; 5] = [0.9, 1.0, 1.1, 1.25, 1.5];

/// The next interface size up or down from `now`.
pub fn step_scale(now: f32, step: i32) -> f32 {
    let found = match step {
        1.. => SCALES.iter().find(|s| **s > now + 0.001),
        _ => SCALES.iter().rfind(|s| **s < now - 0.001),
    };
    found.copied().unwrap_or(now)
}

fn zoom(store: &Entity<Store>, step: i32, cx: &mut App) {
    let next = match step {
        0 => 1.0,
        _ => step_scale(store.read(cx).prefs.ui_scale, step),
    };
    set_pref(store, json!({ "uiScale": next }), cx);
}

/// Hangs the handler of every command here on the window's root element.
pub fn handlers<E: InteractiveElement>(root: E, store: &Entity<Store>) -> E {
    macro_rules! on {
        ($el:expr, $action:ty, |$store:ident, $a:ident, $window:ident, $cx:ident| $body:expr) => {{
            let $store = store.clone();
            $el.on_action(move |$a: &$action, $window: &mut Window, $cx: &mut App| {
                let _ = (&$a, &$window, &$cx);
                $body
            })
        }};
    }
    let el = on!(root, SplitRight, |s, _a, window, cx| s
        .update(cx, |s, cx| s.split(Edge::Right, window, cx)));
    let el = on!(el, SplitDown, |s, _a, window, cx| s
        .update(cx, |s, cx| s.split(Edge::Bottom, window, cx)));
    let el = on!(el, FocusNextPane, |s, _a, window, cx| s
        .update(cx, |s, cx| s.arrange(|l| l.focus_step(1), window, cx)));
    let el = on!(el, FocusPreviousPane, |s, _a, window, cx| s
        .update(cx, |s, cx| s.arrange(|l| l.focus_step(-1), window, cx)));
    let el = on!(el, ZoomPane, |s, _a, window, cx| s
        .update(cx, |s, cx| s.arrange(|l| l.toggle_zoom(None), window, cx)));
    let el = on!(el, PinTab, |s, _a, window, cx| s.update(cx, |s, cx| {
        if let Some(id) = s.active.clone() {
            s.toggle_pin(&id, window, cx);
        }
    }));
    let el = on!(el, RenameTab, |s, _a, window, cx| s.update(cx, |s, cx| {
        s.renaming = s.active.clone();
        cx.notify();
    }));
    let el = on!(el, MoveToNewWindow, |s, _a, window, cx| {
        if let Some(id) = s.read(cx).active.clone() {
            windows::move_session(s.clone(), id, None, windows::To::New(None), cx);
        }
    });
    let el = on!(el, MoveToMainWindow, |s, _a, window, cx| {
        if let Some(id) = s.read(cx).active.clone() {
            windows::move_session(s.clone(), id, None, windows::To::Main, cx);
        }
    });
    let el = on!(el, CloneRepository, |s, _a, window, cx| open_palette(
        &s,
        Request::Clone,
        window,
        cx
    ));
    let el = on!(el, FindSession, |s, _a, window, cx| open_palette(
        &s,
        Request::Sessions,
        window,
        cx
    ));
    let el = on!(el, ZoomIn, |s, _a, window, cx| zoom(&s, 1, cx));
    let el = on!(el, ZoomOut, |s, _a, window, cx| zoom(&s, -1, cx));
    let el = on!(el, ZoomReset, |s, _a, window, cx| zoom(&s, 0, cx));
    let el = on!(el, ThemeDark, |s, _a, window, cx| set_pref(
        &s,
        json!({ "theme": "dark" }),
        cx
    ));
    let el = on!(el, ThemeLight, |s, _a, window, cx| set_pref(
        &s,
        json!({ "theme": "light" }),
        cx
    ));
    let el = on!(el, ThemeSystem, |s, _a, window, cx| set_pref(
        &s,
        json!({ "theme": "auto" }),
        cx
    ));
    let el = on!(el, ClearTerminal, |s, _a, window, cx| {
        // Ctrl+L, which every shell takes as "clear the screen"
        if let Some(view) = s.read(cx).active_tab().map(|t| t.view.clone()) {
            view.update(cx, |v, _| v.session.write(b"\x0c"));
        }
    });
    let el = on!(el, RestartTerminal, |s, _a, window, cx| s.update(
        cx,
        |s, cx| {
            let Some(tab) = s.active_tab() else {
                return;
            };
            let id = tab.info.id.clone();
            let launch = Launch {
                profile: Some(tab.info.profile_id.clone()),
                cwd: tab
                    .info
                    .cwd
                    .as_ref()
                    .and_then(|c| serde_json::to_value(c).ok()),
                ..Launch::default()
            };
            s.close_tab(&id, window, cx);
            s.open(launch, window, cx);
        }
    ));
    let el = on!(el, RevealFolder, |s, _a, window, cx| {
        if let Some(path) = cwd_path(s.read(cx)) {
            cx.reveal_path(std::path::Path::new(&path));
        }
    });
    let el = on!(el, CopyFolderPath, |s, _a, window, cx| {
        if let Some(path) = cwd_path(s.read(cx)) {
            cx.write_to_clipboard(ClipboardItem::new_string(path));
        }
    });
    let el = on!(el, ClearRecent, |s, _a, window, cx| set_pref(
        &s,
        json!({ "recentProjects": [] }),
        cx
    ));
    let el = on!(el, AgentSettings, |s, _a, window, cx| open_settings(
        &s, "agents", window, cx
    ));
    let el = on!(el, About, |s, _a, window, cx| open_settings(
        &s, "updates", window, cx
    ));
    let el = on!(el, ShowShortcuts, |_s, _a, window, cx| {
        crate::ui::shortcuts::show(window, cx)
    });
    let el = on!(el, CheckUpdates, |s, _a, window, cx| {
        crate::ui::update::check_now(&s, window, cx)
    });
    let el = on!(el, ReopenWorkspace, |s, _a, window, cx| {
        crate::persist::reopen_closed(&s, window, cx)
    });
    let el = on!(el, OpenChanges, |s, _a, window, cx| s.update(
        cx,
        |s, cx| s.set_prefs(json!({ "sidebarView": "changes", "sidebarOpen": true }), cx)
    ));
    let el = on!(el, SwitchBranch, |s, _a, window, cx| s.update(
        cx,
        |s, cx| s.set_prefs(
            json!({ "sidebarView": "branches", "sidebarOpen": true }),
            cx
        )
    ));
    let el = on!(el, ShowDocs, |_s, _a, window, cx| cx
        .open_url(&format!("{REPO}#readme")));
    let el = on!(el, ReportIssue, |_s, _a, window, cx| cx
        .open_url(&format!("{REPO}/issues/new/choose")));
    let el = on!(el, ReleaseNotes, |_s, _a, window, cx| cx
        .open_url(&format!("{REPO}/releases")));
    let el = on!(el, CopyDiagnostics, |s, _a, window, cx| copy_answer(
        &s,
        "app:diagnostics",
        cx
    ));
    let el = on!(el, CopyLog, |s, _a, window, cx| copy_answer(
        &s,
        "app:logTail",
        cx
    ));
    let el = on!(el, StopAllAndQuit, |_s, _a, window, cx| {
        crate::platform::quit::quit_stopping_all(cx)
    });
    let el = on!(el, NewTerminalWith, |s, a, window, cx| s.update(
        cx,
        |s, cx| {
            let launch = Launch {
                profile: Some(a.profile.clone()),
                ..Launch::default()
            };
            s.open(launch, window, cx);
        }
    ));
    let el = on!(el, OpenRecent, |s, a, window, cx| open_recent(
        &s, a.index, window, cx
    ));
    let el = on!(el, Number, |s, a, window, cx| {
        let shown = s.read(cx);
        if shown.tabs.is_empty() {
            open_recent(&s, a.n - 1, window, cx);
        } else if let Some(id) = shown.tabs.get(a.n - 1).map(|t| t.info.id.clone()) {
            s.update(cx, |s, cx| s.activate(&id, window, cx));
        }
    });
    let el = on!(el, Hide, |_s, _a, window, cx| cx.hide());
    let el = on!(el, HideOthers, |_s, _a, window, cx| cx.hide_other_apps());
    let el = on!(el, ShowAll, |_s, _a, window, cx| cx.unhide_other_apps());
    let el = on!(el, Minimize, |_s, _a, window, cx| window.minimize_window());
    // Copy and Paste of the menu bar: a text field takes them itself, else they are the terminal's
    let el = on!(el, gpui_component::input::Copy, |s, _a, window, cx| {
        let view = s.read(cx).active_tab().map(|t| t.view.clone());
        if let Some(text) = view.and_then(|v| v.read(cx).selection_text()) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    });
    on!(el, gpui_component::input::Paste, |s, _a, window, cx| {
        let view = s.read(cx).active_tab().map(|t| t.view.clone());
        let text = cx.read_from_clipboard().and_then(|c| c.text());
        if let (Some(view), Some(text)) = (view, text) {
            view.update(cx, |v, cx| v.paste(&text, cx));
        }
    })
}

/// An agent tab that has something to tell the person.
pub struct Attention<'a> {
    pub info: &'a SessionInfo,
    pub status: TabStatus,
    pub unread: bool,
    pub since: i64,
}

/// What the bell lists: open requests first, then news.
pub fn attention<'a>(store: &'a Store, cx: &App) -> Vec<Attention<'a>> {
    let mut all: Vec<Attention> = store
        .tabs
        .iter()
        .filter(|tab| tab.info.agent_in_tab().is_some())
        .filter_map(|tab| {
            let (status, unread) = status::of(&tab.info, false, cx);
            status.attention_rank()?;
            let since = status::agent_state(&tab.info.id, cx).map_or(0, |a| a.since);
            Some(Attention {
                info: &tab.info,
                status,
                unread,
                since: if since > 0 {
                    since
                } else {
                    tab.info.created_at
                },
            })
        })
        .collect();
    all.sort_by_key(|a| (a.status.attention_rank(), std::cmp::Reverse(a.since)));
    all
}

/// The number on the bell and the Dock icon: open requests, seen or not, and other news until it is seen.
pub fn attention_count(list: &[Attention]) -> usize {
    list.iter()
        .filter(|a| a.status.unresolved() || a.unread)
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_the_interface_size_within_its_list() {
        assert_eq!(step_scale(1.1, 1), 1.25);
        assert_eq!(step_scale(1.1, -1), 1.0);
        assert_eq!(step_scale(1.5, 1), 1.5);
        assert_eq!(step_scale(0.9, -1), 0.9);
    }
}
