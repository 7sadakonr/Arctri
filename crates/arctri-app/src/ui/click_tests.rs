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
