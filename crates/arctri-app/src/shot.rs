//! Debug aid: the app draws its own window into a PNG, so looking at it needs no system permission.
use crate::store::{Overlay, Store};
use gpui::{App, Entity, Window};
use std::time::Duration;

/// `ARCTRI_SHOT=<path>` saves one image after `ARCTRI_SHOT_MS` (default 3000). The first step runs after
/// `ARCTRI_SHOT_AT_MS` (default 800). `ARCTRI_SHOT_DO` is a space
/// separated list of steps done first: `terminal`, `settings`, `palette`, `split-right`,
/// `split-down`, `open:<file>`, `size:640x400`, the mouse at a point of the window (`click:x,y`, `click2:x,y`,
/// `rclick:x,y`, `mclick:x,y`, and `down:x,y` `move:x,y` `up:x,y` to drag), or a keystroke in GPUI's notation. Other windows are
/// saved beside the image as `<path>.2.png` and so on; `window:2` sends the steps after it to that one.
/// Also `badge:<n>` (sets the Dock badge and prints what it says), `type:<text>` (`_` is a space), `wait`, `drag:x,y,x2,y2` and `cwd:<folder>`. `hold:alt` (or `cmd`,
/// `shift`, `none`) is the modifier held in the mouse steps after it. `state` prints how many tabs there are.
pub fn schedule(store: Entity<Store>, window: &mut Window, cx: &mut App) {
    let Ok(path) = std::env::var("ARCTRI_SHOT") else {
        return;
    };
    let wait = std::env::var("ARCTRI_SHOT_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3000);
    // 0 does the steps while the saved tabs are still coming back
    let first = std::env::var("ARCTRI_SHOT_AT_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(800);
    // the system's alerts are not part of the window's image: draw them inside it, to see and click them
    cx.set_prompt_builder(gpui::fallback_prompt_renderer);
    // `Keystroke::parse` wants a 'static string
    let steps: &'static str = std::env::var("ARCTRI_SHOT_DO").unwrap_or_default().leak();
    window
        .spawn(cx, async move |cx| {
            let executor = cx.background_executor().clone();
            let timer = |ms| executor.timer(Duration::from_millis(ms));
            timer(first).await;
            let mut held = false;
            let mut mods = gpui::Modifiers::default();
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
                if let Some(key) = step.strip_prefix("hold:") {
                    mods = gpui::Modifiers {
                        alt: key == "alt",
                        platform: key == "cmd",
                        shift: key == "shift",
                        ..Default::default()
                    };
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
                    } else if let Some(at) = step.strip_prefix("drag:") {
                        let n: Vec<&str> = at.split(',').collect();
                        if let [x, y, to_x, to_y] = n[..] {
                            mouse("down", &format!("{x},{y}"), &mut held, mods, window, cx);
                            window.draw(cx).clear(cx);
                            mouse("move", &format!("{to_x},{to_y}"), &mut held, mods, window, cx);
                            mouse("up", &format!("{to_x},{to_y}"), &mut held, mods, window, cx);
                        }
                    } else if let Some(id) = step.strip_prefix("agent:") {
                        let id = id.to_string();
                        store.update(cx, |s, cx| s.start_agent(id, None, None, window, cx));
                    } else if let Some(id) = step.strip_prefix("agent-here:") {
                        // as the new-tab menu does: in the folder of the tab in front
                        let id = id.to_string();
                        store.update(cx, |s, cx| {
                            let cwd = s.active_tab().and_then(|t| t.info.cwd.clone());
                            s.start_agent(id, None, cwd, window, cx)
                        });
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
                    } else if step == "state" {
                        print_state(&store, cx);
                    } else if let Some(n) = step.strip_prefix("badge:") {
                        // the Dock is not in the window's picture: ask AppKit what the icon says
                        crate::platform::dock::badge(n.parse().unwrap_or(0));
                        #[cfg(target_os = "macos")]
                        println!("badge {:?}", crate::platform::dock::label());
                    } else if step == "wait" {
                    } else if overlay.is_some() {
                        store.update(cx, |s, cx| s.show(overlay, window, cx));
                    } else if let Some((kind, at)) =
                        step.split_once(':').filter(|(k, _)| MOUSE.contains(k))
                    {
                        mouse(kind, at, &mut held, mods, window, cx);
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
                    let _ = other.update(cx, |_, window, cx| save(window, &path, cx));
                }
                save(window, &path, cx);
            });
        })
        .detach();
}

/// What the window holds, for a test that opens and closes the app many times.
fn print_state(store: &Entity<Store>, cx: &App) {
    let s = store.read(cx);
    let mut grids: Vec<usize> = s.shelf.values().map(|g| g.tabs.len()).collect();
    grids.sort_unstable();
    let blocks: Vec<usize> = s
        .tabs
        .iter()
        .map(|t| t.view.read(cx).blocks().len())
        .collect();
    println!(
        "state tabs={} front={} shelf={grids:?} blocks={blocks:?} welcome={} restoring={}",
        s.tabs.len(),
        s.layout.tabs.len(),
        s.layout.root.is_none(),
        s.restoring
    );
}

/// Whether the app runs for a test only, and must stay off the person's screen (`ARCTRI_SHOT_HIDDEN`).
pub fn hidden() -> bool {
    std::env::var_os("ARCTRI_SHOT_HIDDEN").is_some()
}

const MOUSE: [&str; 7] = ["click", "click2", "rclick", "mclick", "down", "move", "up"];

fn save(window: &mut Window, path: &str, cx: &mut App) {
    // a hidden window is not repainted by itself: its picture would be an old one
    window.refresh();
    window.draw(cx).clear(cx);
    match window.render_to_image().map(|image| image.save(path)) {
        Ok(Ok(())) => println!("saved {path}"),
        Ok(Err(e)) => eprintln!("could not save the screenshot: {e}"),
        Err(e) => eprintln!("could not render the screenshot: {e}"),
    }
}

/// Events made in the app itself: the pointer of the computer is not moved.
fn mouse(
    kind: &str,
    at: &str,
    held: &mut bool,
    modifiers: gpui::Modifiers,
    window: &mut Window,
    cx: &mut App,
) {
    let Some((Ok(x), Ok(y))) = at.split_once(',').map(|(x, y)| (x.parse(), y.parse())) else {
        return;
    };
    let position = gpui::point(gpui::px(x), gpui::px(y));
    let button = match kind {
        "rclick" => gpui::MouseButton::Right,
        "mclick" => gpui::MouseButton::Middle,
        _ => gpui::MouseButton::Left,
    };
    let click_count = if kind == "click2" { 2 } else { 1 };
    let moved = |held: bool| {
        gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
            position,
            pressed_button: held.then_some(gpui::MouseButton::Left),
            modifiers,
        })
    };
    let down = gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
        button,
        position,
        modifiers,
        click_count,
        first_mouse: false,
    });
    let up = gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
        button,
        position,
        modifiers,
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
