//! The window: the three columns with the top row over them, the status bar, and the overlay on top. A window a tab
//! was moved to has no workspaces column and closes with its last tab.
use super::actions::*;
use super::main_area::MainArea;
use super::palette::Palette as CommandPalette;
use super::rail::Rail;
use super::settings::Settings;
use super::side_panel::SidePanel;
use super::statusbar::StatusBar;
use super::theme::{self, palette, sz};
use super::titlebar::{self, drag_area, TitleBar};
use crate::i18n;
use crate::platform::commands::{NewWorkspace, NextWorkspace, PreviousWorkspace, RenameWorkspace};
use crate::store::{Overlay, Store};
use gpui::{black, div, prelude::*, px, Context, Entity, FocusHandle, MouseButton, Window};
use serde_json::json;

pub struct AppView {
    store: Entity<Store>,
    titlebar: Entity<TitleBar>,
    statusbar: Entity<StatusBar>,
    /// Not in a window a tab was moved to.
    rail: Option<Entity<Rail>>,
    main: Entity<MainArea>,
    side: Entity<SidePanel>,
    command_palette: Entity<CommandPalette>,
    settings: Entity<Settings>,
    /// Holds the keyboard when no terminal does, so that shortcuts still arrive.
    focus: FocusHandle,
    applied: (String, String),
    had_tabs: bool,
}

impl AppView {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let aux = store.read(cx).aux;
        // the menus, the agents found and their states are the app's, set up once
        if !aux {
            crate::platform::init(&store, window, cx);
        }
        cx.observe_in(&store, window, |view, store, window, cx| {
            view.follow_prefs(window, cx);
            let store = store.read(cx);
            let empty = store.tabs.is_empty();
            let done = store.aux && view.had_tabs && empty && store.layout.root.is_none();
            // with no terminal to hold the keyboard, the window does
            if store.overlay.is_none() && store.layout.root.is_none() {
                window.focus(&view.focus, cx);
            }
            if done {
                window.remove_window();
            }
            view.had_tabs |= !empty;
            cx.notify();
        })
        .detach();
        cx.observe_window_appearance(window, |view, window, cx| {
            view.applied = Default::default();
            view.follow_prefs(window, cx);
        })
        .detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut view = Self {
            titlebar: cx.new(|cx| TitleBar::new(store.clone(), window, cx)),
            statusbar: cx.new(|cx| StatusBar::new(store.clone(), window, cx)),
            rail: (!aux).then(|| cx.new(|cx| Rail::new(store.clone(), window, cx))),
            main: cx.new(|cx| MainArea::new(store.clone(), window, cx)),
            side: cx.new(|cx| SidePanel::new(store.clone(), window, cx)),
            command_palette: cx.new(|cx| CommandPalette::new(store.clone(), window, cx)),
            settings: cx.new(|cx| Settings::new(store.clone(), window, cx)),
            store,
            focus,
            applied: Default::default(),
            had_tabs: false,
        };
        view.follow_prefs(window, cx);
        view
    }

    /// Theme, language and interface size take effect as soon as they are saved.
    fn follow_prefs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prefs = &self.store.read(cx).prefs;
        let (theme_pref, language, scale) =
            (prefs.theme.clone(), prefs.language.clone(), prefs.ui_scale);
        window.set_rem_size(px(16.0 * scale));
        if self.applied != (theme_pref.clone(), language.clone()) {
            self.applied = (theme_pref.clone(), language.clone());
            i18n::set_language(&language, cx);
            theme::apply(&theme_pref, window.appearance(), cx);
        }
    }

    fn show(&mut self, overlay: Option<Overlay>, window: &mut Window, cx: &mut Context<Self>) {
        self.store.update(cx, |s, cx| s.show(overlay, window, cx));
        if overlay.is_some() {
            window.focus(&self.focus, cx);
        }
    }

    fn toggle_pref(&mut self, key: &str, on: bool, cx: &mut Context<Self>) {
        self.store
            .update(cx, |s, cx| s.set_prefs(json!({ key: !on }), cx));
    }

    fn open_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        let store = self.store.clone();
        cx.spawn_in(window, async move |_, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let Some(path) = paths.first().map(|p| p.to_string_lossy().into_owned()) else {
                return;
            };
            let _ = store.update_in(cx, |s, window, cx| s.open_terminal(Some(path), window, cx));
        })
        .detach();
    }
}

impl AppView {
    /// Runs a command of the workspaces column, which is opened if it is hidden.
    fn with_rail(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut Rail, &mut Window, &mut Context<Rail>),
    ) {
        let Some(rail) = self.rail.clone() else {
            return;
        };
        if !self.store.read(cx).prefs.spaces_rail_open {
            self.toggle_pref("spacesRailOpen", false, cx);
        }
        rail.update(cx, |rail, cx| act(rail, window, cx));
    }
}

/// A side column, below the top row's height when the row is part of the columns.
fn column(merged: bool, content: impl IntoElement) -> gpui::Div {
    div()
        .flex_none()
        .h_full()
        .flex()
        .flex_col()
        .when(merged, |s| {
            s.child(drag_area(div()).h(sz(titlebar::HEIGHT)).flex_none())
        })
        .child(div().flex_1().min_h_0().child(content))
}

impl Render for AppView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let store = self.store.read(cx);
        let (rail_open, side_open, overlay) = (
            store.prefs.spaces_rail_open,
            store.prefs.sidebar_open,
            store.overlay,
        );
        let merged = titlebar::merged();
        crate::platform::commands::handlers(div(), &self.store)
            .key_context("Arctri")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(p.bg)
            .text_color(p.fg)
            .font_family(theme::FONT)
            .text_size(sz(13.0))
            .on_action(cx.listener(|view, _: &NewTab, window, cx| {
                view.store.update(cx, |s, cx| s.open_here(None, window, cx));
            }))
            .on_action(cx.listener(|view, _: &CloseTab, window, cx| {
                view.store.update(cx, |s, cx| s.close_front(window, cx));
            }))
            .on_action(cx.listener(|view, _: &NextTab, window, cx| {
                view.store.update(cx, |s, cx| s.step_tab(1, window, cx));
            }))
            .on_action(cx.listener(|view, _: &PreviousTab, window, cx| {
                view.store.update(cx, |s, cx| s.step_tab(-1, window, cx));
            }))
            .on_action(cx.listener(|view, _: &ToggleRail, _, cx| {
                let on = view.store.read(cx).prefs.spaces_rail_open;
                view.toggle_pref("spacesRailOpen", on, cx);
            }))
            .on_action(cx.listener(|view, _: &ToggleSidePanel, _, cx| {
                let on = view.store.read(cx).prefs.sidebar_open;
                view.toggle_pref("sidebarOpen", on, cx);
            }))
            .on_action(cx.listener(|view, _: &OpenPalette, window, cx| {
                view.show(Some(Overlay::Palette), window, cx);
            }))
            .on_action(cx.listener(|view, _: &OpenSettings, window, cx| {
                view.show(Some(Overlay::Settings), window, cx);
            }))
            .on_action(cx.listener(|view, _: &NewWorkspace, window, cx| {
                view.with_rail(window, cx, |rail, window, cx| {
                    rail.add_workspace(window, cx)
                });
            }))
            .on_action(cx.listener(|view, _: &RenameWorkspace, window, cx| {
                view.with_rail(window, cx, |rail, window, cx| rail.rename_front(window, cx));
            }))
            .on_action(cx.listener(|view, _: &NextWorkspace, window, cx| {
                view.with_rail(window, cx, |rail, window, cx| rail.step(1, window, cx));
            }))
            .on_action(cx.listener(|view, _: &PreviousWorkspace, window, cx| {
                view.with_rail(window, cx, |rail, window, cx| rail.step(-1, window, cx));
            }))
            .on_action(cx.listener(|view, _: &OpenFolder, window, cx| view.open_folder(window, cx)))
            .on_action(cx.listener(|view, _: &Dismiss, window, cx| view.show(None, window, cx)))
            .when(!merged, |root| root.child(self.titlebar.clone()))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .gap(sz(8.0))
                    .px(sz(8.0))
                    .children(
                        self.rail
                            .clone()
                            .filter(|_| rail_open)
                            .map(|rail| column(merged, rail)),
                    )
                    .child(div().flex_1().min_w_0().h_full().child(self.main.clone()))
                    .when(side_open, |row| {
                        row.child(column(merged, self.side.clone()))
                    }),
            )
            .child(self.statusbar.clone())
            // over the top of the columns, so after them
            .when(merged, |root| root.child(self.titlebar.clone()))
            .children(overlay.map(|which| {
                let dialog = match which {
                    Overlay::Palette => div().child(self.command_palette.clone()),
                    Overlay::Settings => div().child(self.settings.clone()),
                };
                div()
                    .id("overlay")
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    // the palette grows downwards from where it opens
                    .when(which == Overlay::Palette, |s| {
                        s.items_start().pt(gpui::relative(0.1))
                    })
                    .bg(black().opacity(0.5))
                    .occlude()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|view, _, window, cx| view.show(None, window, cx)),
                    )
                    .child(
                        dialog
                            .id("dialog")
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
                    )
            }))
    }
}
