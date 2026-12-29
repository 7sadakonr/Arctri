//! AppKit and WebKit calls Tauri has no API for.

use crate::state::App;
use block2::{DynBlock, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, ProtocolObject, Sel};
use objc2::{define_class, msg_send, sel, AnyThread, MainThreadMarker};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSApplication, NSPasteboard, NSPasteboardNameDrag, NSWindow,
    NSWindowButton, NSWindowStyleMask,
};
use objc2_foundation::{NSBundle, NSError, NSObject, NSObjectProtocol, NSString, NSURL};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotification,
    UNNotificationPresentationOptions, UNNotificationRequest, UNNotificationResponse,
    UNNotificationSound, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};
use objc2_web_kit::{WKFrameInfo, WKWebView};
use std::ffi::CString;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, OnceLock};
use std::time::Duration;
use tauri::{AppHandle, Manager, WebviewWindow};

static APP: OnceLock<AppHandle> = OnceLock::new();

/// Gives `class` the method, replacing the one it has.
///
/// # Safety
/// `imp` must be an `extern "C"` function whose arguments and result match `types`.
unsafe fn add_method(class: &AnyClass, name: Sel, imp: Imp, types: &str) {
    let types = CString::new(types).expect("a type encoding has no NUL");
    // SAFETY: the caller's promise; the class is registered and stays
    unsafe {
        objc2::ffi::class_replaceMethod(
            (class as *const AnyClass).cast_mut(),
            name,
            imp,
            types.as_ptr(),
        );
    }
}

/// Dock > Quit and logging out ask the app delegate, which would otherwise end running work without a word.
unsafe extern "C-unwind" fn should_terminate(_: &AnyObject, _: Sel, _: &AnyObject) -> usize {
    const CANCEL: usize = 0;
    const NOW: usize = 1;
    match APP.get() {
        Some(app) if !app.state::<App>().quit_approved.load(Ordering::SeqCst) => {
            crate::quit::request(app);
            CANCEL
        }
        _ => NOW,
    }
}

pub fn init(app: &AppHandle) {
    let _ = APP.set(app.clone());
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    if let Some(delegate) = NSApplication::sharedApplication(mtm).delegate() {
        let delegate: &AnyObject = delegate.as_ref();
        // SAFETY: the signature is `- (NSApplicationTerminateReply)applicationShouldTerminate:(NSApplication *)`
        unsafe {
            add_method(
                delegate.class(),
                sel!(applicationShouldTerminate:),
                std::mem::transmute::<*const (), Imp>(should_terminate as *const ()),
                "Q@:@",
            );
        }
    }
    if bundled() {
        set_notification_delegate(mtm);
    }
}

fn alert(message: &NSString, cancel: bool) -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str("Arctri"));
    alert.setInformativeText(message);
    alert.addButtonWithTitle(&NSString::from_str("OK"));
    if cancel {
        alert.addButtonWithTitle(&NSString::from_str("Cancel"));
    }
    alert.runModal() == NSAlertFirstButtonReturn
}

unsafe extern "C-unwind" fn confirm_panel(
    _: &AnyObject,
    _: Sel,
    _: &WKWebView,
    message: &NSString,
    _: &WKFrameInfo,
    done: &DynBlock<dyn Fn(Bool)>,
) {
    done.call((Bool::new(alert(message, true)),));
}

unsafe extern "C-unwind" fn alert_panel(
    _: &AnyObject,
    _: Sel,
    _: &WKWebView,
    message: &NSString,
    _: &WKFrameInfo,
    done: &DynBlock<dyn Fn()>,
) {
    alert(message, false);
    done.call(());
}

/// The web content process was killed or crashed; the terminals live in the app, so a reload picks them up again.
/// A page that keeps dying is left alone instead of reloading in a loop.
unsafe extern "C-unwind" fn content_terminated(_: &AnyObject, _: Sel, webview: &WKWebView) {
    static SINCE: AtomicU64 = AtomicU64::new(0);
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    if now.saturating_sub(SINCE.load(Ordering::SeqCst)) > 60 {
        SINCE.store(now, Ordering::SeqCst);
        COUNT.store(0, Ordering::SeqCst);
    }
    eprintln!("the web content process ended");
    if COUNT.fetch_add(1, Ordering::SeqCst) < 3 {
        // SAFETY: WebKit passes the webview it belongs to, on the main thread
        unsafe { webview.reload() };
    }
}

/// `window.confirm` answers false and `alert` shows nothing unless the app presents them.
pub fn prepare_window(window: &WebviewWindow) {
    let _ = window.with_webview(|webview| {
        // SAFETY: `inner` is the WKWebView of this window, and this runs on the main thread
        let view = unsafe { &*webview.inner().cast::<WKWebView>() };
        // SAFETY: reading and setting delegates of a live webview; each method has the signature WebKit declares
        unsafe {
            if let Some(ui) = view.UIDelegate() {
                let object: &AnyObject = ui.as_ref();
                add_method(
                    object.class(),
                    sel!(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:),
                    std::mem::transmute::<*const (), Imp>(confirm_panel as *const ()),
                    "v@:@@@@?",
                );
                add_method(
                    object.class(),
                    sel!(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:),
                    std::mem::transmute::<*const (), Imp>(alert_panel as *const ()),
                    "v@:@@@@?",
                );
                // WebKit looks up what a delegate answers when it is set
                view.setUIDelegate(None);
                view.setUIDelegate(Some(&ui));
            }
            if let Some(navigation) = view.navigationDelegate() {
                let object: &AnyObject = navigation.as_ref();
                add_method(
                    object.class(),
                    sel!(webViewWebContentProcessDidTerminate:),
                    std::mem::transmute::<*const (), Imp>(content_terminated as *const ()),
                    "v@:@",
                );
            }
        }
    });
}

/// Where Electron's `trafficLightPosition` put them: 14 from the left, centred in the 36 px title bar.
pub fn place_traffic_lights(window: &WebviewWindow, scale: f64) {
    let target = window.clone();
    let _ = window.run_on_main_thread(move || {
        let Ok(handle) = target.ns_window() else {
            return;
        };
        // SAFETY: the NSWindow of a live Tauri window, on the main thread
        let ns = unsafe { &*handle.cast::<NSWindow>() };
        if ns.styleMask().contains(NSWindowStyleMask::FullScreen) {
            return;
        }
        let buttons = [
            NSWindowButton::CloseButton,
            NSWindowButton::MiniaturizeButton,
            NSWindowButton::ZoomButton,
        ];
        let buttons: Vec<_> = buttons
            .iter()
            .filter_map(|b| ns.standardWindowButton(*b))
            .collect();
        // SAFETY: the views belong to the window and are only used here, on the main thread
        let Some(container) = buttons
            .first()
            .and_then(|b| unsafe { b.superview() })
            .and_then(|v| unsafe { v.superview() })
        else {
            return;
        };
        let bar = (36.0 * scale).round();
        let mut frame = container.frame();
        frame.size.height = bar;
        frame.origin.y = ns.frame().size.height - bar;
        container.setFrame(frame);
        for (i, button) in buttons.iter().enumerate() {
            let mut origin = button.frame().origin;
            origin.x = 14.0 + i as f64 * 20.0;
            origin.y = ((bar - button.frame().size.height) / 2.0).round();
            button.setFrameOrigin(origin);
        }
    });
}

/// The paths of the files being dropped on the page: the drag pasteboard still holds them during the drop.
pub fn dragged_files(app: &AppHandle) -> Vec<String> {
    let (send, answer) = mpsc::channel();
    let _ = app.run_on_main_thread(move || {
        // SAFETY: a constant AppKit exports
        let name = unsafe { NSPasteboardNameDrag };
        let items = NSPasteboard::pasteboardWithName(name).pasteboardItems();
        let kind = NSString::from_str("public.file-url");
        let paths: Vec<String> = items
            .iter()
            .flat_map(|list| list.iter())
            .filter_map(|item| item.stringForType(&kind))
            .filter_map(|url| NSURL::URLWithString(&url)?.path())
            .map(|p| p.to_string())
            .collect();
        let _ = send.send(paths);
    });
    answer
        .recv_timeout(Duration::from_secs(2))
        .unwrap_or_default()
}

/// Notification Center refuses a process that is not inside an app bundle.
fn bundled() -> bool {
    let bundle = NSBundle::mainBundle();
    bundle.bundleIdentifier().is_some() && bundle.bundlePath().to_string().ends_with(".app")
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements
    #[unsafe(super(NSObject))]
    #[name = "ArctriNotificationDelegate"]
    struct NotificationDelegate;

    unsafe impl NSObjectProtocol for NotificationDelegate {}

    unsafe impl UNUserNotificationCenterDelegate for NotificationDelegate {
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _: &UNUserNotificationCenter,
            _: &UNNotification,
            done: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            done.call((UNNotificationPresentationOptions::Banner
                | UNNotificationPresentationOptions::Sound,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(
            &self,
            _: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            done: &DynBlock<dyn Fn()>,
        ) {
            let id = response.notification().request().identifier().to_string();
            if let (Some(app), Some((_, session))) = (APP.get(), id.split_once(' ')) {
                crate::notify::clicked(app, session);
            }
            done.call(());
        }
    }
);

fn set_notification_delegate(_: MainThreadMarker) {
    // SAFETY: `init` of NSObject
    let delegate: Retained<NotificationDelegate> =
        unsafe { msg_send![NotificationDelegate::alloc(), init] };
    UNUserNotificationCenter::currentNotificationCenter()
        .setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    // the center keeps a weak reference and the app keeps running
    std::mem::forget(delegate);
}

pub fn notify(_: &AppHandle, session_id: &str, title: &str, body: &str, silent: bool) {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    if !bundled() {
        return;
    }
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(title));
    content.setBody(&NSString::from_str(body));
    if !silent {
        content.setSound(Some(&UNNotificationSound::defaultSound()));
    }
    // the session is in the identifier, so a click knows which tab to show
    let id = format!("{} {session_id}", COUNT.fetch_add(1, Ordering::Relaxed));
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
        &NSString::from_str(&id),
        &content,
        None,
    );
    let center = UNUserNotificationCenter::currentNotificationCenter();
    let asked = RcBlock::new(move |granted: Bool, _: *mut NSError| {
        if granted.as_bool() {
            UNUserNotificationCenter::currentNotificationCenter()
                .addNotificationRequest_withCompletionHandler(&request, None);
        }
    });
    center.requestAuthorizationWithOptions_completionHandler(
        UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
        &asked,
    );
}
