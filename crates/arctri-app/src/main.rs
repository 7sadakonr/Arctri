//! Arctri, drawn with GPUI around `arctri-core`.
#![allow(dead_code)] // while the screens are being built; removed when the port is complete
mod backend;
mod fonts;
mod grids;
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
    // run by the installer right after it copies the app: no window, nothing else of the app
    if std::env::args().any(|a| a == "--install-agent-skills") {
        std::process::exit(install_skills());
    }
    let user_data = paths::user_data();
    if let Err(e) = std::fs::create_dir_all(&user_data) {
        eprintln!("could not create {}: {e}", user_data.display());
        std::process::exit(1);
    }
    // a profile of its own (tests, a second setup) may run beside the app
    let later = if std::env::var_os("ARCTRI_USER_DATA").is_some() {
        None
    } else {
        match platform::single::claim(&user_data) {
            Some(later) => Some(later),
            None => return,
        }
    };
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
            terminal::view::rest_carets(cx);
            fonts::load(cx);
            i18n::set_language(&prefs.language, cx);
            ui::theme::apply(&prefs.theme, WindowAppearance::Dark, cx);
            ui::actions::bind_keys(cx);
            ui::viewer::bind_keys(cx);
            platform::commands::bind_keys(cx);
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
            #[allow(unused_mut)]
            let mut options = windows::main_options(cx);
            #[cfg(feature = "screenshot")]
            if shot::hidden() {
                (options.show, options.focus) = (false, false);
            }
            let opened = cx.open_window(options, |window, cx| {
                let store = cx.new(|cx| Store::new(backend, prefs, window, cx));
                let view = cx.new(|cx| ui::root::AppView::new(store.clone(), window, cx));
                system(store.clone(), later, window, cx);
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
            #[cfg(feature = "screenshot")]
            if shot::hidden() {
                return;
            }
            cx.activate(true);
        });
}

/// What ties the window to the system: notifications, the question before quitting, updates, later starts.
fn system(
    store: gpui::Entity<Store>,
    later: Option<futures::channel::mpsc::UnboundedReceiver<()>>,
    window: &mut gpui::Window,
    cx: &mut App,
) {
    platform::folder::prepare(cx);
    ui::notify::follow(store.clone(), window, cx);
    platform::quit::install(store.clone(), window, cx);
    platform::update::follow(store.clone(), cx);
    let backend = store.read(cx).backend.clone();
    // the core resends what a new window has to know and installs the agents' commands, as the old shell did
    backend.send("shell:pageLoaded", Value::Null);
    if let Some(mut later) = later {
        let handle = window.window_handle();
        cx.spawn(async move |cx| {
            use futures::StreamExt;
            while later.next().await.is_some() {
                let _ = handle.update(cx, |_, window, cx| {
                    cx.activate(true);
                    window.activate_window();
                });
            }
        })
        .detach();
    }
}

/// `--install-agent-skills`: puts Arctri's commands in the agents found on this computer and prints how each ended.
fn install_skills() -> i32 {
    let paths = Paths {
        user_data: paths::user_data(),
        resources: paths::resources(),
    };
    let done = arctri_core::install_agent_skills(&paths, &arctri_core::core::Machine::default());
    match done.map(|status| serde_json::to_string(&status)) {
        Some(Ok(json)) => {
            println!("{json}");
            0
        }
        other => {
            eprintln!("installing agent skills failed: {other:?}");
            1
        }
    }
}
