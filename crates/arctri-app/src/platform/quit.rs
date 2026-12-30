//! Asking before running work is ended (`src-tauri/src/quit.rs`): Cmd+Q, the close button and Dock > Quit all come
//! through here.
use crate::i18n::{t, tf};
use crate::store::Store;
use crate::ui::actions::Quit;
use futures::channel::mpsc::{unbounded, UnboundedSender};
use futures::StreamExt;
use gpui::{AnyWindowHandle, App, Entity, PromptButton, PromptLevel, Window};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

static APPROVED: AtomicBool = AtomicBool::new(false);
static ASKING: AtomicBool = AtomicBool::new(false);
/// The background terminals are to be stopped too, once the answer is yes.
static STOP_ALL: AtomicBool = AtomicBool::new(false);
/// Where the system's own request to quit is passed on to.
static SYSTEM: OnceLock<UnboundedSender<()>> = OnceLock::new();

fn request(store: &Entity<Store>, window: AnyWindowHandle, cx: &mut App) {
    if ASKING.swap(true, Ordering::SeqCst) {
        return;
    }
    let asked = store
        .read(cx)
        .backend
        .call("shell:busyIds", json!({ "all": false }));
    let store = store.clone();
    cx.spawn(async move |cx| {
        let ids: Vec<String> = match asked.await {
            Ok(Ok(Value::Array(ids))) => ids
                .iter()
                .filter_map(|id| id.as_str().map(str::to_string))
                .collect(),
            _ => Vec::new(),
        };
        let unsaved = cx.update(|cx| {
            crate::windows::stores(cx)
                .iter()
                .any(|s| s.read(cx).has_unsaved(cx))
        });
        let answer = (!ids.is_empty() || unsaved).then(|| {
            window.update(cx, |_, window, cx| {
                let tabs = &store.read(cx).tabs;
                let names: Vec<String> = ids
                    .iter()
                    .filter_map(|id| tabs.iter().find(|t| &t.info.id == id))
                    .take(10)
                    .map(|t| format!("• {}", t.info.title))
                    .collect();
                let count = ids.len().to_string();
                let mut body = String::new();
                if !ids.is_empty() {
                    body = format!(
                        "{}\n{}",
                        tf(cx, "quit.body", &[("count", &count)]),
                        names.join("\n")
                    );
                }
                if unsaved {
                    let gap = if body.is_empty() { "" } else { "\n\n" };
                    body = format!("{body}{gap}{}", t(cx, "viewer.quitUnsaved"));
                }
                cx.activate(true);
                window.prompt(
                    PromptLevel::Warning,
                    &t(cx, "quit.title"),
                    Some(&body),
                    &[
                        PromptButton::ok(t(cx, "quit.confirm")),
                        PromptButton::cancel(t(cx, "quit.cancel")),
                    ],
                    cx,
                )
            })
        });
        let go = match answer {
            None => true,
            Some(Ok(answer)) => answer.await == Ok(0),
            Some(Err(_)) => true,
        };
        ASKING.store(false, Ordering::SeqCst);
        let stop_all = STOP_ALL.swap(false, Ordering::SeqCst);
        if go {
            if stop_all {
                cx.update(|cx| store.read(cx).backend.shutdown(true));
            }
            APPROVED.store(true, Ordering::SeqCst);
            cx.update(|cx| cx.quit());
        }
    })
    .detach();
}

/// Quit and stop the terminals the background process keeps: asked like any quit, stopped only after a yes.
pub fn quit_stopping_all(cx: &mut App) {
    STOP_ALL.store(true, Ordering::SeqCst);
    cx.defer(|cx| cx.dispatch_action(&Quit));
}

pub fn install(store: Entity<Store>, window: &mut Window, cx: &mut App) {
    let handle = window.window_handle();
    let (send, mut asked) = unbounded();
    let _ = SYSTEM.set(send);
    let target = store.clone();
    cx.on_action(move |_: &Quit, cx| request(&target, handle, cx));
    let target = store.clone();
    window.on_window_should_close(cx, move |_, cx| {
        if APPROVED.load(Ordering::SeqCst) {
            return true;
        }
        request(&target, handle, cx);
        false
    });
    cx.spawn(async move |cx| {
        while asked.next().await.is_some() {
            cx.update(|cx| request(&store, handle, cx));
        }
    })
    .detach();
    ask_on_system_quit();
}

/// Dock > Quit and logging out ask the app delegate, which would otherwise end running work without a word.
#[cfg(target_os = "macos")]
fn ask_on_system_quit() {
    use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
    use objc2::{sel, MainThreadMarker};
    use objc2_app_kit::NSApplication;

    unsafe extern "C-unwind" fn should_terminate(_: &AnyObject, _: Sel, _: &AnyObject) -> usize {
        const CANCEL: usize = 0;
        const NOW: usize = 1;
        if APPROVED.load(Ordering::SeqCst) {
            return NOW;
        }
        match SYSTEM.get().map(|send| send.unbounded_send(())) {
            Some(Ok(())) => CANCEL,
            _ => NOW,
        }
    }

    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let Some(delegate) = NSApplication::sharedApplication(mtm).delegate() else {
        return;
    };
    let delegate: &AnyObject = delegate.as_ref();
    let class: *const AnyClass = delegate.class();
    // SAFETY: the signature is `- (NSApplicationTerminateReply)applicationShouldTerminate:(NSApplication *)`, which
    // is what the type encoding says; the class is registered and stays
    unsafe {
        objc2::ffi::class_replaceMethod(
            class.cast_mut(),
            sel!(applicationShouldTerminate:),
            std::mem::transmute::<*const (), Imp>(should_terminate as *const ()),
            c"Q@:@".as_ptr(),
        );
    }
}

#[cfg(not(target_os = "macos"))]
fn ask_on_system_quit() {}
