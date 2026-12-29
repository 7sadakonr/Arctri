//! Arctri's GPUI experiment: tabs and split panes of terminals drawn natively.
mod bench;
mod boxdraw;
mod fonts;
mod keys;
mod session;
#[cfg(feature = "screenshot")]
mod shot;
mod theme;
mod view;
mod workspace;

use gpui::{px, size, App, AppContext, Bounds, TitlebarOptions, WindowBounds, WindowOptions};
use workspace::Workspace;

fn main() {
    let bench = bench::Bench::from_env();
    gpui_platform::application().run(move |cx: &mut App| {
        fonts::load(cx);
        workspace::bind_keys(cx);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1200.0), px(800.0)),
                cx,
            ))),
            titlebar: Some(TitlebarOptions {
                title: Some("Arctri GPUI".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let window = cx.open_window(options, move |window, cx| {
            cx.new(|cx| Workspace::new(bench, window, cx))
        });
        cx.spawn(async move |cx| {
            if let Err(e) = window.await {
                eprintln!("could not open the window: {e}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.activate(true);
    });
}
