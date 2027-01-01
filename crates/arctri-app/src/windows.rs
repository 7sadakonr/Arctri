//! The windows of the app. Each has a [`Store`] of its own: the main one, and those a tab was moved to. This keeps the
//! list, hands what the core says to the right one, and moves a terminal between them without restarting it.
use crate::backend::Incoming;
use crate::layout::{session_key, OpenFile, TabRef};
use crate::store::{Prefs, Store, Tab};
use arctri_core::types::{SessionKind, SessionState, ShellPhase};
use futures::channel::mpsc::UnboundedReceiver;
use futures::StreamExt;
use gpui::{
    point, px, size, AnyWindowHandle, App, AppContext, BorrowAppContext, Bounds, Context, Entity,
    Global, Pixels, Point, PromptButton, PromptLevel, TitlebarOptions, Window, WindowBounds,
    WindowId, WindowOptions,
};
use serde_json::json;
use std::collections::HashMap;

#[derive(Default)]
struct Windows {
    /// The main window first.
    list: Vec<(AnyWindowHandle, Entity<Store>)>,
    /// Output of a session no window has yet.
    early: HashMap<String, String>,
}

impl Global for Windows {}

/// How much output of a session without a tab is kept.
const EARLY_LIMIT: usize = 1_000_000;

pub fn init(mut incoming: UnboundedReceiver<Incoming>, cx: &mut App) {
    cx.set_global(Windows::default());
    cx.spawn(async move |cx| {
        while let Some(message) = incoming.next().await {
            cx.update(|cx| deliver(message, cx));
        }
    })
    .detach();
}

pub fn owner(session: &str, cx: &App) -> Option<Entity<Store>> {
    cx.global::<Windows>()
        .list
        .iter()
        .map(|(_, store)| store)
        .find(|store| store.read(cx).tabs.iter().any(|t| t.info.id == session))
        .cloned()
}

pub(crate) fn deliver(message: Incoming, cx: &mut App) {
    match message {
        Incoming::Data { id, chunk } => match owner(&id, cx) {
            Some(store) => store.update(cx, |s, cx| s.on(Incoming::Data { id, chunk }, cx)),
            None => cx.update_global::<Windows, _>(|w, _| {
                let kept = w.early.entry(id).or_default();
                if kept.len() < EARLY_LIMIT {
                    kept.push_str(&chunk);
                }
            }),
        },
        Incoming::Event { channel, payload } => {
            let closed = payload.as_str().filter(|_| channel == "session:closed");
            if let Some(id) = closed.map(str::to_string) {
                cx.update_global::<Windows, _>(|w, _| w.early.remove(&id));
                // the core ends sessions of its own accord (a worktree merged or deleted): their tabs go too
                for (window, store) in cx.global::<Windows>().list.clone() {
                    if !store.read(cx).tabs.iter().any(|t| t.info.id == id) {
                        continue;
                    }
                    let _ = window.update(cx, |_, window, cx| {
                        store.update(cx, |s, cx| s.forget_tab(&id, window, cx));
                    });
                }
            }
            for store in stores(cx) {
                let message = Incoming::Event {
                    channel: channel.clone(),
                    payload: payload.clone(),
                };
                store.update(cx, |s, cx| s.on(message, cx));
            }
        }
    }
}

pub fn register(window: AnyWindowHandle, store: Entity<Store>, cx: &mut App) {
    cx.update_global::<Windows, _>(|w, _| w.list.push((window, store)));
}

/// The stores of all windows, the main one first.
pub fn stores(cx: &App) -> Vec<Entity<Store>> {
    cx.global::<Windows>()
        .list
        .iter()
        .map(|(_, store)| store.clone())
        .collect()
}

pub fn is_main(window: WindowId, cx: &App) -> bool {
    cx.global::<Windows>()
        .list
        .first()
        .is_some_and(|(handle, _)| handle.window_id() == window)
}

pub fn take_early(session: &str, cx: &mut App) -> Option<String> {
    cx.update_global::<Windows, _>(|w, _| w.early.remove(session))
}

/// Preferences saved in one window hold in the others too.
pub fn share_prefs(prefs: &Prefs, cx: &mut Context<Store>) {
    let (from, prefs) = (cx.entity(), prefs.clone());
    cx.defer(move |cx| {
        for store in stores(cx) {
            if store != from {
                store.update(cx, |s, cx| {
                    s.prefs = prefs.clone();
                    cx.notify();
                });
            }
        }
    });
}

/// A window has gone: its terminals end with it.
pub fn closed(window: WindowId, cx: &mut App) {
    let gone = cx.update_global::<Windows, _>(|w, _| {
        let at = w.list.iter().position(|(h, _)| h.window_id() == window)?;
        Some(w.list.remove(at).1)
    });
    if let Some(store) = gone {
        let store = store.read(cx);
        for tab in &store.tabs {
            store
                .backend
                .send("session:close", json!({ "id": tab.info.id }));
        }
    }
}

/// Whether closing this window would cut something off.
fn busy(store: &Store) -> bool {
    store.tabs.iter().any(|t| {
        let info = &t.info;
        let alive = !matches!(info.state, SessionState::Exited | SessionState::Failed);
        alive
            && (info.kind == SessionKind::Agent
                || info.running_agent.is_some()
                || info.phase == ShellPhase::Executing)
    })
}

/// Asked before a window with moved tabs closes.
fn may_close(store: &Entity<Store>, window: &mut Window, cx: &mut App) -> bool {
    let unsaved = store.read(cx).files.values().any(|f| f.read(cx).is_dirty());
    if !unsaved && !busy(store.read(cx)) {
        return true;
    }
    let key = if unsaved {
        "viewer.discard"
    } else {
        "windows.closeBusy"
    };
    let answer = window.prompt(
        PromptLevel::Warning,
        &crate::i18n::t(cx, key),
        None,
        &[
            PromptButton::ok(crate::i18n::t(cx, "common.ok")),
            PromptButton::cancel(crate::i18n::t(cx, "common.cancel")),
        ],
        cx,
    );
    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        if answer.await == Ok(0) {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
    })
    .detach();
    false
}

/// What a tab takes with it: its terminal and the files opened from it.
struct Parcel {
    tab: Tab,
    pinned: bool,
    files: Vec<OpenFile>,
}

fn take(
    store: &mut Store,
    id: &str,
    window: &mut Window,
    cx: &mut Context<Store>,
) -> Option<Parcel> {
    let at = store.tabs.iter().position(|t| t.info.id == id)?;
    let tab = store.tabs.remove(at);
    let files = store
        .lift(id)
        .iter()
        .filter_map(|tab| match tab {
            TabRef::File(f) => Some(OpenFile {
                session_id: f.session_id.clone(),
                rel: f.rel.clone(),
                mode: f.mode,
                path: f.path.clone(),
                rev: f.rev.clone(),
                preview: f.preview,
            }),
            _ => None,
        })
        .collect();
    let parcel = Parcel {
        tab,
        pinned: store.pinned.remove(id),
        files,
    };
    store.sync(window, cx);
    Some(parcel)
}

fn put(store: &mut Store, parcel: Parcel, window: &mut Window, cx: &mut Context<Store>) {
    let id = parcel.tab.info.id.clone();
    // the command bar belongs to a window, so it is made again in this one
    let (view, info) = (parcel.tab.view.clone(), parcel.tab.info.clone());
    let backend = store.backend.clone();
    view.update(cx, |view, cx| view.attach(info, backend, window, cx));
    if parcel.pinned {
        store.pinned.insert(id.clone());
    }
    let mut tab = parcel.tab;
    tab.follow = Some(store.follow_terminal(&tab.view, &id, window, cx));
    store.tabs.push(tab);
    store.arrange(
        |l| l.insert_tab(TabRef::session(&id), None, None, true),
        window,
        cx,
    );
    for file in parcel.files {
        store.open_file(file, window, cx);
    }
    store.arrange(|l| l.reveal(&session_key(&id)), window, cx);
}

fn options(origin: Option<Point<Pixels>>, cx: &App) -> WindowOptions {
    let extent = size(px(900.0), px(600.0));
    let bounds = match origin {
        Some(origin) => Bounds::new(origin, extent),
        None => Bounds::centered(None, extent, cx),
    };
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(640.0), px(400.0))),
        titlebar: Some(TitlebarOptions {
            title: Some("Arctri GPUI".into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(14.0), px(14.0))),
        }),
        // the tabs are in the title bar: dragging one must not drag the window
        is_movable: false,
        ..Default::default()
    }
}

/// The options of the main window.
pub fn main_options(cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(1200.0), px(760.0)),
            cx,
        ))),
        ..options(None, cx)
    }
}

/// Opens a window without tabs; it is in the list once it is up.
fn open_window(
    source: &Entity<Store>,
    origin: Option<Point<Pixels>>,
    cx: &mut App,
) -> gpui::Task<anyhow::Result<gpui::WindowHandle<gpui_component::Root>>> {
    let (backend, prefs, profiles) = {
        let s = source.read(cx);
        (s.backend.clone(), s.prefs.clone(), s.profiles.clone())
    };
    cx.open_window(options(origin, cx), |window, cx| {
        let store = cx.new(|cx| {
            let mut store = Store::new(backend, prefs, window, cx);
            store.aux = true;
            store.profiles = profiles;
            store
        });
        let view = cx.new(|cx| crate::ui::root::AppView::new(store.clone(), window, cx));
        let asked = store.clone();
        window.on_window_should_close(cx, move |window, cx| may_close(&asked, window, cx));
        register(window.window_handle(), store, cx);
        cx.new(|cx| gpui_component::Root::new(view, window, cx))
    })
}

/// Where a moved tab goes.
pub enum To {
    /// A window of its own, at this place on the screen.
    New(Option<Point<Pixels>>),
    Main,
    Window(AnyWindowHandle),
}

/// Moves a session's tab (and its files) to another window. Deferred: call it from anywhere. `front` is the key of
/// the file tab that asked, shown there in place of the terminal: a file is read through its terminal, so the two
/// cannot be in different windows.
pub fn move_session(from: Entity<Store>, id: String, front: Option<String>, to: To, cx: &mut App) {
    cx.defer(move |cx| {
        let unsaved = {
            let s = from.read(cx);
            s.keys_of(&id)
                .iter()
                .any(|k| s.files.get(k).is_some_and(|f| f.read(cx).is_dirty()))
        };
        // a file view is made again in the other window, which would lose what was typed
        if unsaved {
            from.update(cx, |s, cx| {
                s.error = Some(crate::i18n::t(cx, "windows.unsaved").to_string());
                cx.notify();
            });
            return;
        }
        let list = cx.global::<Windows>().list.clone();
        match to {
            To::Main => {
                if let Some((handle, _)) = list.first() {
                    transfer(&from, &id, front, *handle, cx);
                }
            }
            To::Window(handle) => transfer(&from, &id, front, handle, cx),
            To::New(origin) => {
                let opened = open_window(&from, origin, cx);
                cx.spawn(async move |cx| match opened.await {
                    Ok(handle) => cx.update(|cx| transfer(&from, &id, front, handle.into(), cx)),
                    Err(e) => eprintln!("could not open the window: {e}"),
                })
                .detach();
            }
        }
    });
}

fn transfer(
    from: &Entity<Store>,
    id: &str,
    front: Option<String>,
    to: AnyWindowHandle,
    cx: &mut App,
) {
    let list = cx.global::<Windows>().list.clone();
    let (Some((source, _)), Some((handle, dest))) = (
        list.iter().find(|(_, s)| s == from),
        list.iter().find(|(h, _)| *h == to),
    ) else {
        return;
    };
    if dest == from {
        return;
    }
    let parcel = source
        .update(cx, |_, window, cx| {
            from.update(cx, |s, cx| take(s, id, window, cx))
        })
        .ok()
        .flatten();
    let Some(parcel) = parcel else {
        return;
    };
    let _ = handle.update(cx, |_, window, cx| {
        dest.update(cx, |s, cx| {
            put(s, parcel, window, cx);
            if let Some(key) = front {
                s.arrange(|l| l.reveal(&key), window, cx);
            }
        });
        window.activate_window();
    });
    if from.read(cx).aux && from.read(cx).tabs.is_empty() {
        let _ = source.update(cx, |_, window, _| window.remove_window());
    }
}

/// The other window of the app under a place on the screen.
pub fn window_at(place: Point<Pixels>, but: WindowId, cx: &mut App) -> Option<AnyWindowHandle> {
    let others: Vec<AnyWindowHandle> = cx
        .global::<Windows>()
        .list
        .iter()
        .map(|(h, _)| *h)
        .filter(|h| h.window_id() != but)
        .collect();
    others.into_iter().find(|h| {
        h.update(cx, |_, window, _| window.bounds().contains(&place))
            .unwrap_or(false)
    })
}
