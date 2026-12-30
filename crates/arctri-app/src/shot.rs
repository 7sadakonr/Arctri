//! Debug aid: the app draws its own window into a PNG, so looking at it needs no system permission.
use crate::store::{Overlay, Store};
use gpui::{App, Entity, Window};
use std::time::Duration;

/// `ARCTRI_SHOT=<path>` saves one image after `ARCTRI_SHOT_MS` (default 3000). `ARCTRI_SHOT_DO` is a space
/// separated list of steps done first: `terminal`, `settings`, `palette`, `split-right`,
/// `split-down`, `open:<file>`, `size:640x400`, `click:<x>,<y>` or `dblclick:<x>,<y>` (window points), `drag:<x>,<y>,<x>,<y>`,
/// or a keystroke in GPUI's notation.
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
            for step in steps.split_whitespace() {
                let _ = cx.update(|window, cx| {
                    let overlay = match step {
                        "settings" => Some(Overlay::Settings),
                        "palette" => Some(Overlay::Palette),
                        _ => None,
                    };
                    let size = step.strip_prefix("size:").and_then(|s| s.split_once('x'));
                    if let Some((kind, at)) = step.split_once(':') {
                        let n: Vec<f32> = at.split(',').filter_map(|v| v.parse().ok()).collect();
                        match (kind, n.as_slice()) {
                            ("click", &[x, y]) => return click(window, cx, x, y, 1),
                            ("dblclick", &[x, y]) => {
                                click(window, cx, x, y, 1);
                                return click(window, cx, x, y, 2);
                            }
                            ("drag", &[x, y, to_x, to_y]) => {
                                return drag(window, cx, (x, y), (to_x, to_y))
                            }
                            _ => {}
                        }
                    }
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
                    } else if let Ok(key) = gpui::Keystroke::parse(step) {
                        window.dispatch_keystroke(key.clone(), cx);
                        // buttons click when the key comes up
                        let up = gpui::KeyUpEvent { keystroke: key };
                        window.dispatch_event(gpui::PlatformInput::KeyUp(up), cx);
                    }
                });
                timer(700).await;
            }
            timer(wait).await;
            let _ = cx.update(|window, _| {
                match window.render_to_image().map(|image| image.save(&path)) {
                    Ok(Ok(())) => println!("saved {path}"),
                    Ok(Err(e)) => eprintln!("could not save the screenshot: {e}"),
                    Err(e) => eprintln!("could not render the screenshot: {e}"),
                }
            });
        })
        .detach();
}

fn at(x: f32, y: f32) -> gpui::Point<gpui::Pixels> {
    gpui::point(gpui::px(x), gpui::px(y))
}

fn down(window: &mut Window, cx: &mut App, x: f32, y: f32, click_count: usize) {
    let moved = gpui::MouseMoveEvent {
        position: at(x, y),
        pressed_button: None,
        modifiers: Default::default(),
    };
    window.dispatch_event(gpui::PlatformInput::MouseMove(moved), cx);
    let pressed = gpui::MouseDownEvent {
        button: gpui::MouseButton::Left,
        position: at(x, y),
        modifiers: Default::default(),
        click_count,
        first_mouse: false,
    };
    window.dispatch_event(gpui::PlatformInput::MouseDown(pressed), cx);
}

fn up(window: &mut Window, cx: &mut App, x: f32, y: f32, click_count: usize) {
    let released = gpui::MouseUpEvent {
        button: gpui::MouseButton::Left,
        position: at(x, y),
        modifiers: Default::default(),
        click_count,
    };
    window.dispatch_event(gpui::PlatformInput::MouseUp(released), cx);
}

fn click(window: &mut Window, cx: &mut App, x: f32, y: f32, count: usize) {
    down(window, cx, x, y, count);
    up(window, cx, x, y, count);
}

fn drag(window: &mut Window, cx: &mut App, from: (f32, f32), to: (f32, f32)) {
    down(window, cx, from.0, from.1, 1);
    let moved = gpui::MouseMoveEvent {
        position: at(to.0, to.1),
        pressed_button: Some(gpui::MouseButton::Left),
        modifiers: Default::default(),
    };
    window.dispatch_event(gpui::PlatformInput::MouseMove(moved), cx);
    up(window, cx, to.0, to.1, 1);
}
