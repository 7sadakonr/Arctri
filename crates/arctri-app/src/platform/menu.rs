//! The menus, written once: macOS shows them in its menu bar, Windows and Linux in the title bar.
use super::commands::*;
use super::recent::project_name;
use crate::i18n::t;
use crate::store::Store;
use crate::ui::actions::*;
use gpui::{Action, App, Entity, Menu, MenuItem, OsAction, SharedString, Window};
use gpui_component::input;

pub enum Item {
    Separator,
    Command {
        title: SharedString,
        action: Box<dyn Action>,
        checked: bool,
        /// Copy, paste and select all, which the system knows.
        os: Option<OsAction>,
    },
    Sub {
        title: SharedString,
        items: Vec<Item>,
    },
}

fn item(cx: &App, key: &str, action: impl Action) -> Item {
    check(cx, key, action, false)
}

fn check(cx: &App, key: &str, action: impl Action, checked: bool) -> Item {
    Item::Command {
        title: t(cx, key),
        action: Box::new(action),
        checked,
        os: None,
    }
}

fn named(title: impl Into<SharedString>, action: impl Action) -> Item {
    Item::Command {
        title: title.into(),
        action: Box::new(action),
        checked: false,
        os: None,
    }
}

fn edit(cx: &App, key: &str, action: impl Action, os: OsAction) -> Item {
    Item::Command {
        title: t(cx, key),
        action: Box::new(action),
        checked: false,
        os: Some(os),
    }
}

/// File, Edit, View, Terminal, Help.
pub fn model(store: &Store, cx: &App) -> Vec<(SharedString, Vec<Item>)> {
    let prefs = &store.prefs;
    let mut recent: Vec<Item> = prefs
        .recent_projects
        .iter()
        .take(10)
        .enumerate()
        .map(|(index, r)| {
            named(
                format!("{} — {}", project_name(&r.path), r.path),
                OpenRecent { index },
            )
        })
        .collect();
    if recent.is_empty() {
        recent.push(item(cx, "menu.noRecent", NoRecent));
    } else {
        recent.push(Item::Separator);
        recent.push(item(cx, "menu.clearRecent", ClearRecent));
    }
    let mut file = vec![
        item(cx, "menu.openFolder", OpenFolder),
        Item::Sub {
            title: t(cx, "menu.openRecent"),
            items: recent,
        },
        item(cx, "menu.clone", CloneRepository),
        Item::Separator,
        item(cx, "menu.settings", OpenSettings),
        Item::Separator,
        item(cx, "menu.closeTab", CloseTab),
    ];
    if !cfg!(target_os = "macos") {
        file.push(item(cx, "menu.exit", Quit));
    }
    let edit_items = vec![
        edit(cx, "menu.copy", input::Copy, OsAction::Copy),
        edit(cx, "menu.paste", input::Paste, OsAction::Paste),
        edit(cx, "menu.selectAll", input::SelectAll, OsAction::SelectAll),
    ];
    let view = vec![
        check(cx, "menu.filesPanel", ToggleSidePanel, prefs.sidebar_open),
        check(
            cx,
            "cmd.space.toggleRail",
            ToggleRail,
            prefs.spaces_rail_open,
        ),
        item(cx, "cmd.palette", OpenPalette),
        Item::Separator,
        item(cx, "cmd.space.new", NewWorkspace),
        item(cx, "cmd.space.reopenClosed", ReopenWorkspace),
        item(cx, "cmd.openChanges", OpenChanges),
        item(cx, "cmd.switchBranch", SwitchBranch),
        Item::Separator,
        item(cx, "cmd.splitRight", SplitRight),
        item(cx, "cmd.splitDown", SplitDown),
        item(cx, "cmd.focusNextPane", FocusNextPane),
        item(cx, "cmd.focusPrevPane", FocusPreviousPane),
        item(cx, "cmd.zoomPane", ZoomPane),
        Item::Separator,
        item(cx, "menu.zoomIn", ZoomIn),
        item(cx, "menu.zoomOut", ZoomOut),
        item(cx, "menu.zoomReset", ZoomReset),
        Item::Separator,
        Item::Sub {
            title: t(cx, "menu.theme"),
            items: vec![
                check(cx, "settings.theme.dark", ThemeDark, prefs.theme == "dark"),
                check(
                    cx,
                    "settings.theme.light",
                    ThemeLight,
                    prefs.theme == "light",
                ),
                check(
                    cx,
                    "settings.language.auto",
                    ThemeSystem,
                    prefs.theme == "auto",
                ),
            ],
        },
    ];
    let default = store.default_profile().map(|p| p.id.clone());
    let terminal = vec![
        item(cx, "menu.newTerminal", NewTab),
        Item::Sub {
            title: t(cx, "menu.newWithProfile"),
            items: store
                .profiles
                .iter()
                .map(|p| Item::Command {
                    title: p.label.clone().into(),
                    action: Box::new(NewTerminalWith {
                        profile: p.id.clone(),
                    }),
                    checked: Some(&p.id) == default.as_ref(),
                    os: None,
                })
                .collect(),
        },
        Item::Separator,
        item(cx, "menu.renameTab", RenameTab),
        item(cx, "cmd.pinTab", PinTab),
        item(cx, "tab.moveToNewWindow", MoveToNewWindow),
        item(cx, "cmd.findSession", FindSession),
        item(cx, "menu.restart", RestartTerminal),
        item(cx, "menu.clearTerminal", ClearTerminal),
        item(
            cx,
            if cfg!(target_os = "macos") {
                "menu.showFolderMac"
            } else {
                "menu.showFolder"
            },
            RevealFolder,
        ),
        Item::Separator,
        item(cx, "menu.nextTab", NextTab),
        item(cx, "menu.prevTab", PreviousTab),
    ];
    let help = vec![
        item(cx, "menu.shortcuts", ShowShortcuts),
        item(cx, "env.docs", ShowDocs),
        item(cx, "env.support", ReportIssue),
        item(cx, "system.releaseNotes", ReleaseNotes),
        item(cx, "settings.diagnostics", CopyDiagnostics),
        Item::Separator,
        item(cx, "menu.checkUpdates", CheckUpdates),
        item(cx, "menu.about", About),
    ];
    vec![
        (t(cx, "menu.file"), file),
        (t(cx, "menu.edit"), edit_items),
        (t(cx, "menu.view"), view),
        (t(cx, "menu.terminal"), terminal),
        (t(cx, "menu.help"), help),
    ]
}

gpui::actions!(arctri, [NoRecent]);

fn native(items: Vec<Item>) -> Vec<MenuItem> {
    items
        .into_iter()
        .map(|i| match i {
            Item::Separator => MenuItem::separator(),
            Item::Sub { title, items } => MenuItem::submenu(Menu {
                name: title,
                items: native(items),
                disabled: false,
            }),
            Item::Command {
                title,
                action,
                checked,
                os,
            } => MenuItem::Action {
                name: title,
                action,
                os_action: os,
                checked,
                disabled: false,
            },
        })
        .collect()
}

fn publish(store: &Entity<Store>, cx: &mut App) {
    if !cfg!(target_os = "macos") {
        return;
    }
    let app = Menu {
        name: "Arctri".into(),
        disabled: false,
        items: native(vec![
            item(cx, "menu.about", About),
            item(cx, "system.releaseNotes", ReleaseNotes),
            Item::Separator,
            item(cx, "menu.settings", OpenSettings),
            Item::Separator,
            item(cx, "system.hide", Hide),
            item(cx, "system.hideOthers", HideOthers),
            item(cx, "system.showAll", ShowAll),
            Item::Separator,
            item(cx, "system.quit", Quit),
        ]),
    };
    let window = Menu {
        name: t(cx, "system.window"),
        disabled: false,
        items: native(vec![item(cx, "system.minimize", Minimize)]),
    };
    let mut menus = vec![app];
    let model = model(store.read(cx), cx);
    menus.extend(model.into_iter().map(|(name, items)| Menu {
        name,
        items: native(items),
        disabled: false,
    }));
    // Window goes before Help, as on every Mac
    menus.insert(menus.len() - 1, window);
    cx.set_menus(menus);
}

/// What the menus show: when this changes they are built again.
fn signature(store: &Store, cx: &App) -> String {
    let p = &store.prefs;
    let recent: Vec<&str> = p.recent_projects.iter().map(|r| r.path.as_str()).collect();
    format!(
        "{} {} {} {} {recent:?} {} {:?}",
        t(cx, "menu.file"),
        p.theme,
        p.sidebar_open,
        p.spaces_rail_open,
        store.profiles.len(),
        p.default_profile,
    )
}

/// Keeps the macOS menu bar in step with the language, the settings and the recent folders.
pub fn follow(store: &Entity<Store>, _: &mut Window, cx: &mut App) {
    let shown = std::rc::Rc::new(std::cell::RefCell::new(signature(store.read(cx), cx)));
    publish(store, cx);
    cx.observe(store, move |store, cx| {
        // deferred: the window applies a changed language after this observer has run
        let shown = shown.clone();
        cx.defer(move |cx| {
            let next = signature(store.read(cx), cx);
            if *shown.borrow() != next {
                *shown.borrow_mut() = next;
                publish(&store, cx);
            }
        });
    })
    .detach();
}
