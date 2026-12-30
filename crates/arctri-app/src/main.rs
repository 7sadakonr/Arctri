//! Arctri, drawn with GPUI around `arctri-core`.
#![allow(dead_code)] // while the screens are being built; removed when the port is complete
mod backend;
mod fonts;
mod i18n;
mod icons;
mod layout;
mod paths;
mod platform;
#[cfg(feature = "screenshot")]
mod shot;
mod store;
mod terminal;
mod ui;

use arctri_core::Paths;
use backend::Backend;
use gpui::{
    point, px, size, App, AppContext, Bounds, TitlebarOptions, WindowAppearance, WindowBounds,
    WindowOptions,
};
use serde_json::Value;
use store::{Prefs, Store};

fn main() {
    // the copy of this program that holds the terminals while the app is closed: no window, nothing of the app
    #[cfg(unix)]
    if std::env::args().any(|a| a == arctri_core::daemon::DAEMON_FLAG) {
        std::process::exit(arctri_core::daemon::run());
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
            cx.on_window_closed(|cx, _| cx.quit()).detach();
            let quit = backend.clone();
            cx.on_app_quit(move |_| {
                quit.shutdown(false);
                async {}
            })
            .detach();
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1200.0), px(760.0)),
                    cx,
                ))),
                window_min_size: Some(size(px(640.0), px(400.0))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Arctri GPUI".into()),
                    appears_transparent: true,
                    traffic_light_position: Some(point(px(14.0), px(14.0))),
                }),
                ..Default::default()
            };
            let opened = cx.open_window(options, move |window, cx| {
                let store = cx.new(|cx| Store::new(backend, incoming, prefs, window, cx));
                let view = cx.new(|cx| ui::root::AppView::new(store.clone(), window, cx));
                ui::viewer::shell::guard(&store, window, cx);
                #[cfg(feature = "screenshot")]
                shot::schedule(store, window, cx);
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
