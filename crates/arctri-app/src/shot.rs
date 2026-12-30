//! Debug aid: the app draws its own window into a PNG, so looking at it needs no system permission.
use crate::store::{Overlay, Store};
use gpui::{App, Entity, Window};
use std::time::Duration;

/// `ARCTRI_SHOT=<path>` saves one image after `ARCTRI_SHOT_MS` (default 3000). `ARCTRI_SHOT_DO` is a space
/// separated list of steps done first: `terminal`, `settings`, `palette`, `split-right`,
/// `split-down`, `open:<file>`, `size:640x400`, `type:<text>` (`_` is a space), `wait`, `drag:x,y,x2,y2`,
/// `click:x,y`, `rclick:x,y` (window points), `cwd:<folder>`, or a keystroke in GPUI's notation.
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
                    } else if let Some(text) = step.strip_prefix("type:") {
                        for c in text.chars() {
                            let c = if c == '_' { ' ' } else { c };
                            let key = gpui::Keystroke {
                                key: c.to_string(),
                                key_char: Some(c.to_string()),
                                ..Default::default()
                            };
                            window.dispatch_keystroke(key, cx);
                        }
                    } else if let Some(dir) = step.strip_prefix("cwd:") {
                        let dir = dir.to_string();
                        store.update(cx, |s, cx| s.open_terminal(Some(dir), window, cx));
                    } else if let Some(at) = step.strip_prefix("rclick:") {
                        mouse_with(gpui::MouseButton::Right, at, window, cx);
                    } else if let Some(at) = step.strip_prefix("drag:") {
                        mouse(at, window, cx);
                    } else if let Some(at) = step.strip_prefix("click:") {
                        mouse(at, window, cx);
                    } else if let Some(id) = step.strip_prefix("agent:") {
                        let id = id.to_string();
                        store.update(cx, |s, cx| s.start_agent(id, None, None, window, cx));
                    } else if let Some(path) = step.strip_prefix("attach:") {
                        let view = store.read(cx).active_tab().map(|t| t.view.clone());
                        if let Some(view) = view {
                            view.update(cx, |v, cx| v.attach_paths(vec![path.to_string()], cx));
                        }
                    } else if step == "team" {
                        // what a team's hooks would report, for the tab in front
                        store.update(cx, |s, cx| {
                            let Some(id) = s.active.clone() else {
                                return;
                            };
                            let member = serde_json::json!({ "id": "a1", "name": "reviewer", "kind": "general",
                                                             "state": "working", "activity": "Reading src" });
                            let task = serde_json::json!({ "id": "1", "subject": "Check it", "status": "completed" });
                            for (channel, payload) in [
                                ("agent:team", serde_json::json!({ "sessionId": id, "members": [member] })),
                                ("agent:tasks", serde_json::json!({ "sessionId": id, "tasks": [task] })),
                            ] {
                                cx.emit(crate::store::CoreEvent { channel: channel.into(), payload });
                            }
                            s.arrange(|l| l.open_transcript(&id, "a1", "reviewer"), window, cx);
                        });
                    } else if step == "update" {
                        // a release that does not exist, to see the button
                        cx.set_global(crate::platform::update::Updates {
                            phase: crate::platform::update::Phase::Available("99.0.0".into()),
                        });
                        store.update(cx, |_, cx| cx.notify());
                    } else if step == "notify" {
                        store.update(cx, |_, cx| {
                            let payload = serde_json::json!({ "sessionId": "x", "title": "Claude Code: tests pass",
                                                              "body": "proj" });
                            cx.emit(crate::store::CoreEvent { channel: "agent:notify".into(), payload });
                        });
                    } else if step == "wait" {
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

/// A press at the first point, a move to the last and a release there.
fn mouse(at: &str, window: &mut Window, cx: &mut App) {
    mouse_with(gpui::MouseButton::Left, at, window, cx)
}

fn mouse_with(button: gpui::MouseButton, at: &str, window: &mut Window, cx: &mut App) {
    use gpui::{px, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput};
    let n: Vec<f32> = at.split(',').filter_map(|v| v.parse().ok()).collect();
    let (Some(x), Some(y)) = (n.first(), n.get(1)) else {
        return;
    };
    let from = gpui::point(px(*x), px(*y));
    let to = match (n.get(2), n.get(3)) {
        (Some(x), Some(y)) => gpui::point(px(*x), px(*y)),
        _ => from,
    };
    let down = MouseDownEvent {
        button,
        position: from,
        click_count: 1,
        ..Default::default()
    };
    let moved = MouseMoveEvent {
        position: to,
        pressed_button: Some(button),
        ..Default::default()
    };
    let up = MouseUpEvent {
        button,
        position: to,
        click_count: 1,
        ..Default::default()
    };
    window.dispatch_event(
        PlatformInput::MouseMove(MouseMoveEvent {
            position: from,
            ..Default::default()
        }),
        cx,
    );
    window.dispatch_event(PlatformInput::MouseDown(down), cx);
    window.draw(cx).clear(cx);
    window.dispatch_event(PlatformInput::MouseMove(moved), cx);
    window.dispatch_event(PlatformInput::MouseUp(up), cx);
}
