//! Toasts in the corner of the window.
use crate::store::Store;
use gpui::{App, Entity, SharedString, Window};
use gpui_component::notification::Notification;
use gpui_component::WindowExt;

/// Shows `text`; a click shows the terminal of `session`.
pub fn toast(
    text: impl Into<SharedString>,
    session: Option<(Entity<Store>, String)>,
    window: &mut Window,
    cx: &mut App,
) {
    let mut note = Notification::new().message(text.into());
    if let Some((store, id)) = session {
        note = note.on_click(move |_, window, cx| {
            store.update(cx, |store, cx| store.activate(&id, window, cx));
        });
    }
    window.push_notification(note, cx);
}
