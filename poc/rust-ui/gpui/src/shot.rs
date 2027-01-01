//! Debug aid: the app draws its own window into a PNG, so looking at it needs no system permission.
use gpui::{Context, Window};
use std::time::Duration;

/// `ARCTRI_SHOT=<path>` saves one image after `ARCTRI_SHOT_MS` (default 3000). `ARCTRI_SHOT_KEYS` is a space separated list of
/// keystrokes sent to the window first, in GPUI's notation.
pub fn schedule<T: 'static>(window: &mut Window, cx: &mut Context<T>) {
    let Ok(path) = std::env::var("ARCTRI_SHOT") else {
        return;
    };
    let wait = std::env::var("ARCTRI_SHOT_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3000);
    let keys: Vec<_> = std::env::var("ARCTRI_SHOT_KEYS")
        .unwrap_or_default()
        .leak() // `Keystroke::parse` wants a 'static string
        .split_whitespace()
        .filter_map(|k| gpui::Keystroke::parse(k).ok())
        .collect();
    cx.spawn_in(window, async move |_, cx| {
        let executor = cx.background_executor().clone();
        let timer = |ms| executor.timer(Duration::from_millis(ms));
        timer(wait).await;
        for key in keys {
            let _ = cx.update(|window, cx| window.dispatch_keystroke(key, cx));
            timer(300).await;
        }
        let _ =
            cx.update(
                |window, _| match window.render_to_image().map(|image| image.save(&path)) {
                    Ok(Ok(())) => println!("saved {path}"),
                    Ok(Err(e)) => eprintln!("could not save the screenshot: {e}"),
                    Err(e) => eprintln!("could not render the screenshot: {e}"),
                },
            );
    })
    .detach();
}
