//! Writes a picture of the webview to `ARCTRI_BENCH_SHOT` after `ARCTRI_BENCH_SHOT_MS`, so that rendering can be
//! checked where the screen cannot be captured. The app photographs only itself.

use tauri::WebviewWindow;

#[cfg(target_os = "macos")]
pub fn from_env(window: &WebviewWindow) {
    let Ok(path) = std::env::var("ARCTRI_BENCH_SHOT") else {
        return;
    };
    let delay = crate::env_number("ARCTRI_BENCH_SHOT_MS", 3000);
    let window = window.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(delay.into()));
        let _ = window.with_webview(move |webview| {
            let done = block2::RcBlock::new(
                move |image: *mut objc2_app_kit::NSImage, _: *mut objc2_foundation::NSError| {
                    // SAFETY: WebKit hands the block a valid image or null
                    let png = unsafe { image.as_ref() }.and_then(encode);
                    match png.map(|bytes| std::fs::write(&path, bytes)) {
                        Some(Ok(())) => println!("ARCTRI_INFO screenshot written"),
                        _ => println!("ARCTRI_INFO screenshot failed"),
                    }
                },
            );
            // SAFETY: `inner` is the WKWebView of this window, and this runs on the main thread
            unsafe {
                let view = &*webview.inner().cast::<objc2_web_kit::WKWebView>();
                view.takeSnapshotWithConfiguration_completionHandler(None, &done);
            }
        });
    });
}

#[cfg(target_os = "macos")]
fn encode(image: &objc2_app_kit::NSImage) -> Option<Vec<u8>> {
    use objc2::AllocAnyThread;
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
pub fn from_env(_: &WebviewWindow) {}
