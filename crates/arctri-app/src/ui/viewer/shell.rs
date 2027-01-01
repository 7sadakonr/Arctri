//! What open files ask of the rest of the app: the terminal and git's record of unsaved files.
use crate::layout::TabRef;
use crate::store::Store;
use gpui::{App, Context, Window};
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
                matches!(self.grids().find_map(|g| g.tabs.get(*key)), Some(TabRef::File(f)) if f.session_id == session)
                    && view.read(cx).is_dirty()
            })
            .filter_map(|(key, _)| match self.grids().find_map(|g| g.tabs.get(key)) {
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

#[cfg(test)]
mod tests {
    #[test]
    fn paths_are_quoted_only_when_needed() {
        assert_eq!(super::reference("src\\a.rs"), "@src/a.rs");
        assert_eq!(super::reference("a b\".txt"), "@\"a b\\\".txt\"");
    }
}
