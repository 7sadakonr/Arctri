//! The dialog that picks a folder to work in. On a Mac it is one panel, made shortly after the app starts and
//! shown again each time: a new panel holds the main thread for half a second before it appears (about a quarter
//! after the first), the same one again for a few hundredths. GPUI's `prompt_for_paths` makes a new one each time.
use futures::channel::oneshot;
use gpui::{App, SharedString};
use std::path::PathBuf;

/// The chosen folder, or nothing when the person closed the dialog.
pub type Chosen = oneshot::Receiver<Option<PathBuf>>;

/// Asks for a folder. `prompt` is the text of the button that accepts; `start` is where the dialog opens,
/// otherwise where it was last.
#[cfg(all(target_os = "macos", not(test)))]
pub fn choose(prompt: Option<SharedString>, start: Option<PathBuf>, cx: &mut App) -> Chosen {
    mac::choose(prompt, start, cx)
}

#[cfg(any(not(target_os = "macos"), test))]
pub fn choose(prompt: Option<SharedString>, _: Option<PathBuf>, cx: &mut App) -> Chosen {
    let asked = cx.prompt_for_paths(gpui::PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt,
    });
    let (done, chosen) = oneshot::channel();
    cx.spawn(async move |_| {
        let paths = asked.await.ok().and_then(Result::ok).flatten();
        let _ = done.send(paths.and_then(|p| p.into_iter().next()));
    })
    .detach();
    chosen
}

/// Makes the dialog before it is first asked for.
pub fn prepare(cx: &mut App) {
    #[cfg(all(target_os = "macos", not(test)))]
    mac::prepare(cx);
    #[cfg(any(not(target_os = "macos"), test))]
    let _ = cx;
}

#[cfg(all(target_os = "macos", not(test)))]
mod mac {
    use super::*;
    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::{class, msg_send};
    use objc2_app_kit::{NSModalResponse, NSModalResponseOK, NSOpenPanel};
    use objc2_foundation::{NSString, NSURL};
    use std::cell::{Cell, RefCell};
    use std::time::Duration;

    thread_local!(static PANEL: RefCell<Option<Retained<NSOpenPanel>>> = const { RefCell::new(None) });

    /// The one panel; AppKit is only ever called on the main thread, where GPUI runs what calls this.
    fn panel() -> Option<Retained<NSOpenPanel>> {
        PANEL.with(|kept| {
            let mut kept = kept.borrow_mut();
            if kept.is_none() {
                // AppKit can answer nil although the binding says it cannot
                *kept = unsafe { msg_send![class!(NSOpenPanel), openPanel] };
            }
            kept.clone()
        })
    }

    pub fn prepare(cx: &mut App) {
        cx.spawn(async move |cx| {
            // after the first window is up and drawn
            cx.background_executor()
                .timer(Duration::from_millis(1200))
                .await;
            panel();
        })
        .detach();
    }

    pub fn choose(prompt: Option<SharedString>, start: Option<PathBuf>, cx: &mut App) -> Chosen {
        let (done, chosen) = oneshot::channel();
        // outside the update that asked: AppKit calls back into the app while it opens
        cx.foreground_executor()
            .spawn(async move { show(prompt, start, done) })
            .detach();
        chosen
    }

    fn show(
        prompt: Option<SharedString>,
        start: Option<PathBuf>,
        done: oneshot::Sender<Option<PathBuf>>,
    ) {
        let Some(panel) = panel() else {
            return;
        };
        // asked for again while it is up
        if panel.isVisible() {
            return panel.makeKeyAndOrderFront(None);
        }
        panel.setCanChooseDirectories(true);
        panel.setCanChooseFiles(false);
        panel.setAllowsMultipleSelection(false);
        panel.setCanCreateDirectories(true);
        panel.setResolvesAliases(false);
        panel.setPrompt(prompt.map(|p| NSString::from_str(&p)).as_deref());
        if let Some(url) = start.and_then(NSURL::from_directory_path) {
            panel.setDirectoryURL(Some(&url));
        }
        let done = Cell::new(Some(done));
        let shown = panel.clone();
        let answer = RcBlock::new(move |response: NSModalResponse| {
            let Some(done) = done.take() else {
                return;
            };
            let path = (response == NSModalResponseOK)
                .then(|| shown.URL().and_then(|url| url.to_file_path()))
                .flatten();
            let _ = done.send(path);
        });
        panel.beginWithCompletionHandler(&answer);
    }
}
