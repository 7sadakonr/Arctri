//! Clicks in a whole window, headless: the clipboard is the test platform's own, never the computer's.
use crate::backend::Backend;
use crate::store::{Prefs, Store};
use crate::terminal::blocks::{Block, Snapshot, Status, StyledLine};
use crate::terminal::session::GridSize;
use arctri_core::types::SessionInfo;
use gpui::{AppContext, Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext};
use serde_json::json;

/// The app's window over a core with an empty profile folder, with no terminals yet.
pub(super) fn window(cx: &mut TestAppContext) -> (Entity<Store>, &mut VisualTestContext) {
    let data = std::env::temp_dir().join(format!(
        "arctri-click-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::create_dir_all(&data).unwrap();
    let (backend, incoming) = Backend::new(arctri_core::Paths {
        user_data: data,
        resources: crate::paths::resources(),
    });
    // the core answers on threads of its own, which the test's clock does not drive
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_component::init(cx);
        crate::i18n::set_language("en", cx);
        crate::ui::theme::apply("dark", gpui::WindowAppearance::Dark, cx);
        crate::windows::init(incoming, cx);
    });
    let mut made = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let store = cx.new(|cx| Store::new(backend, Prefs::default(), window, cx));
        let view = cx.new(|cx| crate::ui::root::AppView::new(store.clone(), window, cx));
        crate::windows::register(window.window_handle(), store.clone(), cx);
        made = Some(store);
        gpui_component::Root::new(view, window, cx)
    });
    (made.unwrap(), cx)
}

/// A shell tab that has nothing behind it.
pub(super) fn tab(store: &Entity<Store>, id: &str, cx: &mut VisualTestContext) {
    let info: SessionInfo = serde_json::from_value(json!({
        "id": id, "title": id, "titleSource": "user", "profileId": "zsh", "env": { "kind": "local" },
        "shell": "zsh", "kind": "shell", "presentation": "blocks", "integration": "active", "phase": "editing",
        "pid": 1, "state": "running", "nonce": "n", "createdAt": 0
    }))
    .unwrap();
    let size = GridSize { cols: 80, rows: 24 };
    store.update_in(cx, |s, window, cx| s.add_tab(info, size, 100, window, cx));
    cx.run_until_parked();
}

fn ids(store: &Entity<Store>, cx: &mut VisualTestContext) -> Vec<String> {
    store.read_with(cx, |s, _| {
        s.tabs.iter().map(|t| t.info.id.clone()).collect()
    })
}

pub(super) fn click(selector: &'static str, button: MouseButton, cx: &mut VisualTestContext) {
    let at = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is not on screen"))
        .center();
    cx.simulate_mouse_down(at, button, Modifiers::default());
    cx.simulate_mouse_up(at, button, Modifiers::default());
    cx.run_until_parked();
}

#[gpui::test]
fn a_middle_click_closes_a_tab_but_not_a_pinned_one(cx: &mut TestAppContext) {
    let (store, cx) = window(cx);
    for id in ["one", "two", "three"] {
        tab(&store, id, cx);
    }
    store.update(cx, |s, cx| {
        s.pinned.insert("one".into());
        cx.notify();
    });
    cx.run_until_parked();
    click("tab-s:one", MouseButton::Middle, cx);
    assert_eq!(ids(&store, cx), ["one", "two", "three"]);
    click("tab-s:two", MouseButton::Middle, cx);
    assert_eq!(ids(&store, cx), ["one", "three"]);
}

#[gpui::test]
fn the_buttons_of_a_block_copy_its_command_and_its_output(cx: &mut TestAppContext) {
    let (store, cx) = window(cx);
    tab(&store, "one", cx);
    let view = store.read_with(cx, |s, _| s.tabs[0].view.clone());
    let line = |text: &str| StyledLine {
        runs: vec![(text.into(), Default::default())],
    };
    view.update(cx, |view, cx| {
        let tracker = view.session.tracker.as_mut().expect("a shell with blocks");
        tracker.restore(vec![Block {
            id: 1,
            command: "printf สวัสดี".into(),
            cwd: None,
            status: Status::Success,
            exit_code: Some(0),
            started_at: 0,
            ended_at: Some(1),
            used_alt_screen: false,
            output: Snapshot {
                lines: vec![line("สวัสดี"), line("second")],
                truncated: false,
            },
            collapsed: true,
        }]);
        view.selected = Some(1);
        cx.notify();
    });
    cx.run_until_parked();
    let clipboard = |cx: &mut VisualTestContext| cx.read_from_clipboard().and_then(|i| i.text());
    click("copy-command-1", MouseButton::Left, cx);
    assert_eq!(clipboard(cx).as_deref(), Some("printf สวัสดี"));
    click("copy-output-1", MouseButton::Left, cx);
    assert_eq!(clipboard(cx).as_deref(), Some("สวัสดี\nsecond"));
    assert!(
        view.read_with(cx, |v, _| v.blocks()[0].collapsed),
        "copying does not unfold"
    );
}

fn block(id: u64, status: Status, text: &str) -> Block {
    Block {
        id,
        command: "npm run dev".into(),
        cwd: None,
        status,
        exit_code: None,
        started_at: crate::terminal::session::now_ms(),
        ended_at: (status != Status::Running).then(crate::terminal::session::now_ms),
        used_alt_screen: false,
        output: Snapshot {
            lines: vec![StyledLine {
                runs: vec![(text.into(), Default::default())],
            }],
            truncated: false,
        },
        collapsed: false,
    }
}

/// A window with one shell tab holding these blocks.
fn blocks(
    made: Vec<Block>,
    cx: &mut TestAppContext,
) -> (
    Entity<crate::terminal::view::TerminalView>,
    &mut VisualTestContext,
) {
    let (store, cx) = window(cx);
    tab(&store, "one", cx);
    let view = store.read_with(cx, |s, _| s.tabs[0].view.clone());
    view.update(cx, |view, cx| {
        let tracker = view.session.tracker.as_mut().expect("a shell with blocks");
        tracker.restore(made);
        cx.notify();
    });
    cx.run_until_parked();
    (view, cx)
}

#[gpui::test]
fn blocks_that_do_not_fill_the_pane_rest_on_its_bottom(cx: &mut TestAppContext) {
    let (_, cx) = blocks(vec![block(1, Status::Success, "done")], cx);
    let card = cx.debug_bounds("card-1").expect("the block is drawn");
    let window = cx.update(|window, _| window.viewport_size());
    assert!(
        card.top() > window.height / 2.0,
        "the only block is at {:?} of {:?}",
        card.top(),
        window.height
    );
}

#[gpui::test]
fn a_running_block_shows_how_long_it_has_run(cx: &mut TestAppContext) {
    let (view, cx) = blocks(vec![block(1, Status::Running, "ready")], cx);
    assert!(cx.debug_bounds("elapsed-1").is_some(), "no clock");
    assert!(cx.debug_bounds("stop-1").is_some(), "no stop button");
    view.update(cx, |view, _| view.visible = true);
    let redraws = std::rc::Rc::new(std::cell::Cell::new(0));
    let count = redraws.clone();
    let _watch = cx.update(|_, cx| cx.observe(&view, move |_, _| count.set(count.get() + 1)));
    // past the caret's blinking, which would redraw on its own
    let pass = |cx: &mut VisualTestContext| {
        for _ in 0..40 {
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(530));
            cx.run_until_parked();
        }
        redraws.replace(0)
    };
    pass(cx);
    assert!(
        pass(cx) >= 15,
        "the clock of a running command stands still"
    );
}

#[gpui::test]
fn ctrl_or_cmd_click_on_an_address_in_a_block_opens_it(cx: &mut TestAppContext) {
    let (view, cx) = blocks(
        vec![block(1, Status::Success, "http://localhost:3000/x")],
        cx,
    );
    let at = cx
        .debug_bounds("output-1")
        .expect("the output is drawn")
        .origin
        + gpui::point(gpui::px(40.0), gpui::px(4.0));
    // a plain right click opens nothing
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
    cx.run_until_parked();
    assert_eq!(cx.opened_url(), None);
    // Ctrl+click reaches the app as a right click while Ctrl is held
    crate::platform::hold_control_for_test(true);
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
    crate::platform::hold_control_for_test(false);
    cx.run_until_parked();
    assert_eq!(cx.opened_url().as_deref(), Some("http://localhost:3000/x"));

    // with the key held the pointer underlines the whole address, and letting go takes it away
    let held = Modifiers {
        platform: true,
        control: !cfg!(target_os = "macos"),
        ..Modifiers::default()
    };
    cx.simulate_mouse_move(at, None, held);
    cx.run_until_parked();
    let hover = view.read_with(cx, |v, _| v.link_hover).expect("underlined");
    assert_eq!((hover.from, hover.to), (0, "http://localhost:3000/x".len()));
    cx.simulate_modifiers_change(Modifiers::default());
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |v, _| v.link_hover), None);
}

#[gpui::test]
fn stop_stays_on_screen_when_a_long_output_scrolls_the_header_away(cx: &mut TestAppContext) {
    let (view, cx) = blocks(Vec::new(), cx);
    // a real command through the marks the shell sends; `eA==` is "x"
    let mark = |kind: &str| format!("\x1b]133;{kind};aid=n\x07");
    view.update(cx, |view, cx| {
        view.session.output(&format!(
            "\x1b]6973;n;hello;zsh;5;1\x07{}{}$ x\r\n\x1b]6973;n;cmd;1;eA==\x07{}{}",
            mark("A"),
            mark("B"),
            mark("C"),
            "line\r\n".repeat(300),
        ));
        cx.notify();
    });
    cx.run_until_parked();
    let id = view.read_with(cx, |view, _| view.blocks().last().unwrap().id);
    let strip: &'static str = format!("sticky-{id}").leak();
    assert!(cx.debug_bounds(strip).is_some(), "no way to stop it");
    // scrolled back up to the header
    view.update(cx, |view, cx| {
        view.list.scroll_to(gpui::ListOffset {
            item_ix: 0,
            offset_in_item: gpui::px(0.0),
        });
        cx.notify();
    });
    cx.run_until_parked();
    assert!(
        cx.debug_bounds(strip).is_none(),
        "the header is in sight: one is enough"
    );
}

/// Runs a command that prints `output` and does not end, through the marks the shell sends.
fn running(
    view: &Entity<crate::terminal::view::TerminalView>,
    output: &str,
    cx: &mut VisualTestContext,
) -> &'static str {
    let mark = |kind: &str| format!("\x1b]133;{kind};aid=n\x07");
    view.update(cx, |view, cx| {
        // `eA==` is "x"
        view.session.output(&format!(
            "\x1b]6973;n;hello;zsh;5;1\x07{}{}$ x\r\n\x1b]6973;n;cmd;1;eA==\x07{}{output}",
            mark("A"),
            mark("B"),
            mark("C"),
        ));
        cx.notify();
    });
    cx.run_until_parked();
    let id = view.read_with(cx, |view, _| view.blocks().last().unwrap().id);
    format!("output-{id}").leak()
}

fn cmd_click(at: gpui::Point<gpui::Pixels>, cx: &mut VisualTestContext) {
    let held = Modifiers {
        platform: true,
        control: !cfg!(target_os = "macos"),
        ..Modifiers::default()
    };
    cx.simulate_mouse_down(at, MouseButton::Left, held);
    cx.simulate_mouse_up(at, MouseButton::Left, held);
    cx.run_until_parked();
}

#[gpui::test]
fn an_address_opens_while_its_command_is_still_running(cx: &mut TestAppContext) {
    let (view, cx) = blocks(Vec::new(), cx);
    let output = running(&view, "http://localhost:3000/live\r\n", cx);
    let at = cx.debug_bounds(output).expect("the output is drawn").origin
        + gpui::point(gpui::px(40.0), gpui::px(4.0));
    cmd_click(at, cx);
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("http://localhost:3000/live")
    );
}

#[gpui::test]
fn the_first_lines_of_a_long_running_command_stay(cx: &mut TestAppContext) {
    let (view, cx) = blocks(Vec::new(), cx);
    cx.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.set_look(14.0, "bar", 10_000, window, cx)
        })
    });
    let output = running(
        &view,
        &format!("http://localhost:3000/first\r\n{}", "line\r\n".repeat(2000)),
        cx,
    );
    view.update(cx, |view, cx| {
        view.list.scroll_to(gpui::ListOffset {
            item_ix: 0,
            offset_in_item: gpui::px(0.0),
        });
        cx.notify();
    });
    cx.run_until_parked();
    let at = cx.debug_bounds(output).expect("the output is drawn").origin
        + gpui::point(gpui::px(40.0), gpui::px(4.0));
    cmd_click(at, cx);
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("http://localhost:3000/first")
    );
}
