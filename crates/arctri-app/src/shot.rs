//! Debug aid: the app draws its own window into a PNG, so looking at it needs no system permission.
use crate::store::{Overlay, Store};
use gpui::{App, Entity, Window};
use std::time::Duration;

/// `ARCTRI_SHOT=<path>` saves one image after `ARCTRI_SHOT_MS` (default 3000). `ARCTRI_SHOT_DO` is a space
/// separated list of steps done first: `terminal`, `settings`, `palette`, `split-right`,
/// `split-down`, `open:<file>`, `size:640x400`, the mouse at a point of the window (`click:x,y`, `click2:x,y`,
/// `rclick:x,y`, and `down:x,y` `move:x,y` `up:x,y` to drag), or a keystroke in GPUI's notation. Other windows are
/// saved beside the image as `<path>.2.png` and so on; `window:2` sends the steps after it to that one.
pub fn schedule(store: Entity<Store>, window: &mut Window, cx: &mut App) {
    let Ok(path) = std::env::var("ARCTRI_SHOT") else {
        return;
    };
    let wait = std::env::var("ARCTRI_SHOT_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3000);
    // `Keystroke::parse` wants a 'static string
    let steps: &'static str = std::env::var("ARCTRI_SHOT_DO").unwrap_or_default().leak();
    window
        .spawn(cx, async move |cx| {
            let executor = cx.background_executor().clone();
            let timer = |ms| executor.timer(Duration::from_millis(ms));
            timer(800).await;
            let mut held = false;
            let mut target = None;
            for step in steps.split_whitespace() {
                if let Some(n) = step
                    .strip_prefix("window:")
                    .and_then(|n| n.parse::<usize>().ok())
                {
                    let _ = cx.update(|window, cx| {
                        let own = window.window_handle().window_id();
                        let mut others = cx.windows().into_iter().filter(|h| h.window_id() != own);
                        target = n.checked_sub(2).and_then(|i| others.nth(i));
                    });
                    continue;
                }
                let mut run = |window: &mut Window, cx: &mut App| {
                    let overlay = match step {
                        "settings" => Some(Overlay::Settings),
                        "palette" => Some(Overlay::Palette),
                        _ => None,
                    };
                    let size = step.strip_prefix("size:").and_then(|s| s.split_once('x'));
                    if let Some((Ok(w), Ok(h))) = size.map(|(w, h)| (w.parse(), h.parse())) {
                        window.resize(gpui::size(gpui::px(w), gpui::px(h)));
                    } else if step == "terminal" {
                        store.update(cx, |s, cx| s.open_terminal(None, window, cx));
                    } else if let Some(rel) = step.strip_prefix("open:") {
                        store.update(cx, |s, cx| s.open_path(rel, window, cx));
                    } else if step == "split-right" || step == "split-down" {
                        let edge = if step == "split-right" {
                            crate::layout::Edge::Right
                        } else {
                            crate::layout::Edge::Bottom
                        };
                        store.update(cx, |s, cx| s.split(edge, window, cx));
                    } else if overlay.is_some() {
                        store.update(cx, |s, cx| s.show(overlay, window, cx));
                    } else if let Some((kind, at)) =
                        step.split_once(':').filter(|(k, _)| MOUSE.contains(k))
                    {
                        mouse(kind, at, &mut held, window, cx);
                    } else if let Ok(key) = gpui::Keystroke::parse(step) {
                        window.dispatch_keystroke(key.clone(), cx);
                        // buttons click when the key comes up
                        let up = gpui::KeyUpEvent { keystroke: key };
                        window.dispatch_event(gpui::PlatformInput::KeyUp(up), cx);
                    }
                };
                let _ = match target {
                    Some(other) => cx.update(|_, cx| {
                        let _ = other.update(cx, |_, window, cx| run(window, cx));
                    }),
                    None => cx.update(&mut run),
                };
                timer(700).await;
            }
            timer(wait).await;
            let _ = cx.update(|window, cx| {
                let own = window.window_handle().window_id();
                let others = cx.windows().into_iter().filter(|h| h.window_id() != own);
                for (i, other) in others.enumerate() {
                    let path = format!("{path}.{}.png", i + 2);
                    let _ = other.update(cx, |_, window, _| save(window, &path));
                }
                save(window, &path);
            });
        })
        .detach();
}

const MOUSE: [&str; 6] = ["click", "click2", "rclick", "down", "move", "up"];

fn save(window: &Window, path: &str) {
    match window.render_to_image().map(|image| image.save(path)) {
        Ok(Ok(())) => println!("saved {path}"),
        Ok(Err(e)) => eprintln!("could not save the screenshot: {e}"),
        Err(e) => eprintln!("could not render the screenshot: {e}"),
    }
}

/// Events made in the app itself: the pointer of the computer is not moved.
fn mouse(kind: &str, at: &str, held: &mut bool, window: &mut Window, cx: &mut App) {
    let Some((Ok(x), Ok(y))) = at.split_once(',').map(|(x, y)| (x.parse(), y.parse())) else {
        return;
    };
    let position = gpui::point(gpui::px(x), gpui::px(y));
    let button = if kind == "rclick" {
        gpui::MouseButton::Right
    } else {
        gpui::MouseButton::Left
    };
    let click_count = if kind == "click2" { 2 } else { 1 };
    let moved = |held: bool| {
        gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
            position,
            pressed_button: held.then_some(gpui::MouseButton::Left),
            modifiers: Default::default(),
        })
    };
    let down = gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
        button,
        position,
        modifiers: Default::default(),
        click_count,
        first_mouse: false,
    });
    let up = gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
        button,
        position,
        modifiers: Default::default(),
        click_count,
    });
    match kind {
        "move" => {
            window.dispatch_event(moved(*held), cx);
        }
        "down" => {
            window.dispatch_event(moved(false), cx);
            window.dispatch_event(down, cx);
            *held = true;
        }
        "up" => {
            window.dispatch_event(up, cx);
            *held = false;
        }
        _ => {
            window.dispatch_event(moved(false), cx);
            window.draw(cx).clear(cx);
            window.dispatch_event(down, cx);
            window.draw(cx).clear(cx);
            window.dispatch_event(up, cx);
        }
    }
}
