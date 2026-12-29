//! For measuring and photographing a build where the screen cannot be driven (feature `bench`, never in a release
//! that is handed out).
//!
//! * `ARCTRI_BENCH_JS` runs that script in the page after `ARCTRI_BENCH_JS_MS`.
//! * `ARCTRI_BENCH_SHOT` writes a picture of the webview there after `ARCTRI_BENCH_SHOT_MS`.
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
    if let Ok(path) = std::env::var("ARCTRI_BENCH_SHOT") {
        later(window, number("ARCTRI_BENCH_SHOT_MS", 5000), move |w| {
            shot(w, path)
        });
    }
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
