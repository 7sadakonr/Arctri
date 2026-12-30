//! Arctri, drawn with GPUI around `arctri-core`.
#![allow(dead_code)] // while the screens are being built; removed when the port is complete
mod backend;
mod fonts;
mod i18n;
mod icons;
mod layout;
mod paths;
mod persist;
mod platform;
#[cfg(feature = "screenshot")]
mod shot;
mod store;
mod terminal;
mod ui;
mod windows;

use arctri_core::Paths;
use backend::Backend;
use gpui::{App, AppContext, WindowAppearance};
use serde_json::Value;
use store::{Prefs, Store};

fn main() {
    // the copy of this program that holds the terminals while the app is closed: no window, nothing of the app
    #[cfg(unix)]
    if std::env::args().any(|a| a == arctri_core::daemon::DAEMON_FLAG) {
        std::process::exit(arctri_core::daemon::run());
    }
    // the installer asks for this after copying; without an answer it would open a window and wait
    if std::env::args().any(|a| a == "--install-agent-skills") {
        return;
    }
    let user_data = paths::user_data();
    if let Err(e) = std::fs::create_dir_all(&user_data) {
        eprintln!("could not create {}: {e}", user_data.display());
        std::process::exit(1);
    }
    let (backend, incoming) = Backend::new(Paths {
        user_data,
        resources: paths::resources(),
    });
    // read before the window exists, so the first frame already has the right theme and language
    let prefs: Prefs = futures::executor::block_on(backend.call("prefs:get", Value::Null))
        .ok()
        .and_then(Result::ok)
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    gpui_platform::application()
        .with_assets(icons::Assets)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);
            fonts::load(cx);
            i18n::set_language(&prefs.language, cx);
            ui::theme::apply(&prefs.theme, WindowAppearance::Dark, cx);
            ui::actions::bind_keys(cx);
            ui::viewer::bind_keys(cx);
            platform::commands::bind_keys(cx);
            cx.on_action(|_: &ui::actions::Quit, cx| {
                ui::viewer::shell::unless_unsaved(cx, |cx| cx.quit())
            });
            windows::init(incoming, cx);
            // closing the main window quits; another window only takes its own terminals along
            cx.on_window_closed(|cx, window| {
                if windows::is_main(window, cx) {
                    cx.quit();
                } else {
                    windows::closed(window, cx);
                }
            })
            .detach();
            let quit = backend.clone();
            cx.on_app_quit(move |cx| {
                persist::save_now(cx);
                quit.shutdown(false);
                async {}
            })
            .detach();
            let options = windows::main_options(cx);
            let opened = cx.open_window(options, |window, cx| {
                let store = cx.new(|cx| Store::new(backend, prefs, window, cx));
                let view = cx.new(|cx| ui::root::AppView::new(store.clone(), window, cx));
                ui::viewer::shell::guard(&store, window, cx);
                #[cfg(feature = "screenshot")]
                shot::schedule(store.clone(), window, cx);
                windows::register(window.window_handle(), store.clone(), cx);
                persist::start(store, window.window_handle(), cx);
                cx.new(|cx| gpui_component::Root::new(view, window, cx))
            });
            cx.spawn(async move |cx| {
                if let Err(e) = opened.await {
                    eprintln!("could not open the window: {e}");
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
            cx.activate(true);
        });
}
