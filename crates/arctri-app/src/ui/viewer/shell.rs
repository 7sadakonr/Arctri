//! What open files ask of the rest of the app: the terminal, git's record of unsaved files, and quitting.
use crate::i18n::t;
use crate::layout::TabRef;
use crate::store::Store;
use gpui::{App, Context, Entity, Global, PromptButton, PromptLevel, WeakEntity, Window};
use serde_json::json;

/// `@path`, quoted when a shell would split it (the old app's `refOf`).
fn reference(rel: &str) -> String {
    let rel = rel.replace('\\', "/");
    if rel.contains(|c: char| c.is_whitespace() || "\"'`$()&;|<>".contains(c)) {
        format!("@\"{}\"", rel.replace('"', "\\\""))
    } else {
        format!("@{rel}")
    }
}

impl Store {
    /// Puts a file's path where the session is typed into, without pressing Enter.
    pub fn insert_path(
        &mut self,
        session: &str,
        rel: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self
            .tabs
            .iter()
            .find(|t| t.info.id == session)
            .map(|t| t.view.clone())
        else {
            return;
        };
        self.activate(session, window, cx);
        let text = format!("{} ", reference(rel));
        view.update(cx, |view, cx| view.offer(&text, window, cx));
    }

    /// Tells the core which files of a session are unsaved, so a pull does not run over them.
    pub fn report_unsaved(&mut self, session: &str, cx: &mut Context<Self>) {
        let rels: Vec<String> = self
            .files
            .iter()
            .filter(|(key, view)| {
                matches!(self.layout.tabs.get(*key), Some(TabRef::File(f)) if f.session_id == session)
                    && view.read(cx).is_dirty()
            })
            .filter_map(|(key, _)| match self.layout.tabs.get(key) {
                Some(TabRef::File(f)) => Some(f.file_path().to_string()),
                _ => None,
            })
            .collect();
        self.backend
            .send("git:unsaved", json!({ "sessionId": session, "rels": rels }));
    }

    pub fn has_unsaved(&self, cx: &App) -> bool {
        self.files.values().any(|f| f.read(cx).is_dirty())
    }
}

struct Guard {
    store: WeakEntity<Store>,
    window: gpui::AnyWindowHandle,
}

impl Global for Guard {}

/// Closing the window or quitting asks first while a file is unsaved.
pub fn guard(store: &Entity<Store>, window: &mut Window, cx: &mut App) {
    cx.set_global(Guard {
        store: store.downgrade(),
        window: window.window_handle(),
    });
    let store = store.downgrade();
    window.on_window_should_close(cx, move |window, cx| {
        let unsaved = store.upgrade().is_some_and(|s| s.read(cx).has_unsaved(cx));
        if unsaved {
            ask(window, cx, |window, _| window.remove_window());
        }
        !unsaved
    });
}

fn ask(window: &mut Window, cx: &mut App, then: impl FnOnce(&mut Window, &mut App) + 'static) {
    let answer = window.prompt(
        PromptLevel::Warning,
        &t(cx, "viewer.quitUnsaved"),
        None,
        &[
            PromptButton::ok(t(cx, "common.ok")),
            PromptButton::cancel(t(cx, "common.cancel")),
        ],
        cx,
    );
    window
        .spawn(cx, async move |cx| {
            if answer.await == Ok(0) {
                let _ = cx.update(then);
            }
        })
        .detach();
}

/// Runs `then` (a quit) now, or once the person agrees to lose the unsaved edits.
pub fn unless_unsaved(cx: &mut App, then: impl FnOnce(&mut App) + 'static) {
    let found = cx
        .try_global::<Guard>()
        .and_then(|g| Some((g.store.upgrade()?, g.window)));
    let Some((store, window)) = found else {
        return then(cx);
    };
    if !store.read(cx).has_unsaved(cx) {
        return then(cx);
    }
    // the request may come from inside that window's own update
    cx.defer(move |cx| {
        let _ = window.update(cx, |_, window, cx| {
            ask(window, cx, move |_, cx| then(cx));
        });
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn paths_are_quoted_only_when_needed() {
        assert_eq!(super::reference("src\\a.rs"), "@src/a.rs");
        assert_eq!(super::reference("a b\".txt"), "@\"a b\\\".txt\"");
    }
}
