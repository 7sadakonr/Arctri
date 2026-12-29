//! For measuring and photographing a build where the screen cannot be driven (feature `bench`, never in a release
//! that is handed out).
//!
//! * `ARCTRI_BENCH_JS` runs that script in the page after `ARCTRI_BENCH_JS_MS`.
//! * `ARCTRI_BENCH_SHOT` writes a picture of the webview there after `ARCTRI_BENCH_SHOT_MS`.
//! * `ARCTRI_BENCH_MENU` after `ARCTRI_BENCH_MENU_MS` prints the menu bar and then does the `;`-separated steps, one a
//!   second, inside the app and without the screen: `Menu>Item` chooses that entry, `key:q` presses Cmd+Q on the menus,
//!   `drag:<path>` puts a file on the drag pasteboard, `wait` does nothing, `crash` kills this window's own web content
//!   process, `after` runs `ARCTRI_BENCH_JS_AFTER` in the page.
//! * `ARCTRI_READY <ms since process start>` is printed when the first output of a terminal has been drawn.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tauri::WebviewWindow;

fn number(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn later(window: &WebviewWindow, ms: u64, run: impl FnOnce(&WebviewWindow) + Send + 'static) {
    let window = window.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(ms));
        run(&window);
    });
}

pub fn from_env(window: &WebviewWindow) {
    if let Ok(script) = std::env::var("ARCTRI_BENCH_JS") {
        later(window, number("ARCTRI_BENCH_JS_MS", 3000), move |w| {
            let _ = w.eval(script);
        });
    }
    #[cfg(target_os = "macos")]
    if let Ok(steps) = std::env::var("ARCTRI_BENCH_MENU") {
        later(window, number("ARCTRI_BENCH_MENU_MS", 8000), move |w| {
            let steps = std::iter::once("print").chain(steps.split(';'));
            for step in steps.map(str::to_owned) {
                match step.as_str() {
                    "wait" => {}
                    "crash" => crash(w),
                    "after" => {
                        let _ = w.eval(std::env::var("ARCTRI_BENCH_JS_AFTER").unwrap_or_default());
                    }
                    _ => {
                        let _ = w.run_on_main_thread(move || menu_step(&step));
                    }
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        });
    }
    if let Ok(path) = std::env::var("ARCTRI_BENCH_SHOT") {
        later(window, number("ARCTRI_BENCH_SHOT_MS", 5000), move |w| {
            shot(w, path)
        });
    }
}

/// What a crash or Force Quit does to the page: the process that draws this window, and no other, is killed.
#[cfg(target_os = "macos")]
fn crash(window: &WebviewWindow) {
    let _ = window.with_webview(|webview| {
        // SAFETY: `inner` is the WKWebView of this window, on the main thread; WebKit answers with the process id
        let pid: i32 = unsafe {
            let view = &*webview.inner().cast::<objc2::runtime::AnyObject>();
            objc2::msg_send![view, _webProcessIdentifier]
        };
        if pid > 0 {
            let done = std::process::Command::new("/bin/kill")
                .args(["-9", &pid.to_string()])
                .status();
            eprintln!("ARCTRI_INFO killed web process {pid}: {done:?}");
        }
    });
}

#[cfg(target_os = "macos")]
fn menu_step(step: &str) {
    use objc2_app_kit::{
        NSApplication, NSEvent, NSEventModifierFlags, NSEventType, NSPasteboard,
        NSPasteboardNameDrag,
    };
    use objc2_foundation::{NSArray, NSPoint, NSString, NSURL};

    let Some(mtm) = objc2::MainThreadMarker::new() else {
        return;
    };
    if let Some(path) = step.strip_prefix("drag:") {
        // SAFETY: AppKit's constant name of the drag pasteboard
        let board = NSPasteboard::pasteboardWithName(unsafe { NSPasteboardNameDrag });
        board.clearContents();
        let url = NSURL::fileURLWithPath(&NSString::from_str(path));
        let written = board.writeObjects(&NSArray::from_retained_slice(&[
            objc2::runtime::ProtocolObject::from_retained(url),
        ]));
        eprintln!("ARCTRI_INFO drag pasteboard written: {written}");
        return;
    }
    let Some(menu) = NSApplication::sharedApplication(mtm).mainMenu() else {
        return eprintln!("ARCTRI_INFO no menu bar");
    };
    if step == "print" {
        for top in menu.itemArray() {
            let entries = top.submenu().map(|m| {
                let items = m.itemArray();
                let text = items
                    .iter()
                    .filter(|i| !i.isSeparatorItem())
                    .map(|i| format!("{}[{}]", i.title(), i.keyEquivalent()));
                text.collect::<Vec<_>>().join(", ")
            });
            let title = top.submenu().map_or_else(|| top.title(), |m| m.title());
            eprintln!("ARCTRI_INFO menu {title}: {}", entries.unwrap_or_default());
        }
        return;
    }
    if let Some(key) = step.strip_prefix("key:") {
        let text = NSString::from_str(key);
        let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            NSEventType::KeyDown,
            NSPoint::new(0.0, 0.0),
            NSEventModifierFlags::Command,
            0.0,
            0,
            None,
            &text,
            &text,
            false,
            0,
        );
        let taken = event.is_some_and(|e| menu.performKeyEquivalent(&e));
        eprintln!("ARCTRI_INFO Cmd+{key} taken by a menu: {taken}");
        return;
    }
    let Some((name, entry)) = step.split_once('>') else {
        return;
    };
    let chosen = menu.itemArray().iter().find_map(|top| {
        let sub = top.submenu()?;
        if sub.title().to_string() != name {
            return None;
        }
        let at = sub
            .itemArray()
            .iter()
            .position(|i| i.title().to_string() == entry)?;
        sub.performActionForItemAtIndex(at as isize);
        Some(())
    });
    eprintln!("ARCTRI_INFO chose {step}: {}", chosen.is_some());
}

#[cfg(target_os = "macos")]
fn shot(window: &WebviewWindow, path: String) {
    let _ = window.with_webview(move |webview| {
        let done = block2::RcBlock::new(
            move |image: *mut objc2_app_kit::NSImage, _: *mut objc2_foundation::NSError| {
                // SAFETY: WebKit hands the block a valid image or null
                let png = unsafe { image.as_ref() }.and_then(encode);
                match png.map(|bytes| std::fs::write(&path, bytes)) {
                    Some(Ok(())) => eprintln!("ARCTRI_INFO screenshot written"),
                    _ => eprintln!("ARCTRI_INFO screenshot failed"),
                }
            },
        );
        // SAFETY: `inner` is the WKWebView of this window, and this runs on the main thread
        unsafe {
            let view = &*webview.inner().cast::<objc2_web_kit::WKWebView>();
            view.takeSnapshotWithConfiguration_completionHandler(None, &done);
        }
    });
}

#[cfg(target_os = "macos")]
fn encode(image: &objc2_app_kit::NSImage) -> Option<Vec<u8>> {
    use objc2::AnyThread;
    use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep};
    let tiff = image.TIFFRepresentation()?;
    let rep = NSBitmapImageRep::initWithData(NSBitmapImageRep::alloc(), &tiff)?;
    // SAFETY: an empty property dictionary is valid for PNG
    let png = unsafe {
        rep.representationUsingType_properties(
            NSBitmapImageFileType::PNG,
            &objc2_foundation::NSDictionary::new(),
        )
    }?;
    Some(png.to_vec())
}

#[cfg(not(target_os = "macos"))]
fn shot(_: &WebviewWindow, _: String) {}

pub fn first_output_drawn() {
    static DONE: AtomicBool = AtomicBool::new(false);
    if !DONE.swap(true, Ordering::Relaxed) {
        println!("ARCTRI_READY {}", since_process_start());
    }
}

/// Milliseconds since the kernel started this process, so loading the binary counts too.
#[cfg(target_os = "macos")]
fn since_process_start() -> u128 {
    use std::time::{SystemTime, UNIX_EPOCH};
    // SAFETY: proc_pidinfo writes at most `size` bytes into the zeroed struct of that size
    let started = unsafe {
        let mut info: libc::proc_bsdinfo = std::mem::zeroed();
        let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
        let got = libc::proc_pidinfo(
            libc::getpid(),
            libc::PROC_PIDTBSDINFO,
            0,
            (&mut info as *mut libc::proc_bsdinfo).cast(),
            size,
        );
        if got != size {
            return 0;
        }
        u128::from(info.pbi_start_tvsec) * 1000 + u128::from(info.pbi_start_tvusec) / 1000
    };
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|now| now.as_millis().saturating_sub(started))
        .unwrap_or(0)
}

#[cfg(not(target_os = "macos"))]
fn since_process_start() -> u128 {
    0
}
