//! The count on the Dock icon.

#[cfg(test)]
thread_local! {
    pub static SHOWN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub fn badge(count: usize) {
    SHOWN.set(count);
}

/// What the icon says now, as AppKit holds it: for the screenshot harness, which cannot see the Dock.
#[cfg(all(target_os = "macos", feature = "screenshot"))]
pub fn label() -> Option<String> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;
    let mtm = MainThreadMarker::new()?;
    let tile = NSApplication::sharedApplication(mtm).dockTile();
    tile.badgeLabel().map(|l| l.to_string())
}

/// Shows `count` on the icon; zero clears it. Main thread only, which is where GPUI calls from.
#[cfg(all(target_os = "macos", not(test)))]
pub fn badge(count: usize) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;
    use objc2_foundation::NSString;
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let label = (count > 0).then(|| NSString::from_str(&count.to_string()));
    NSApplication::sharedApplication(mtm)
        .dockTile()
        .setBadgeLabel(label.as_deref());
}

#[cfg(all(not(target_os = "macos"), not(test)))]
pub fn badge(_: usize) {}
