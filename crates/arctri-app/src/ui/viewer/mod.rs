//! A file (or a diff of it) in a tab. Only the frame yet: the viewers themselves go in this folder.
use super::theme::{palette, sz};
use crate::layout::FileTab;
use crate::store::Store;
use gpui::{div, prelude::*, Context, Entity, EventEmitter, FocusHandle, Window};

pub enum FileEvent {
    /// The unsaved state changed, so the tab has to be drawn again (and a preview tab is now kept).
    Dirty,
}

pub struct FileView {
    store: Entity<Store>,
    pub tab: FileTab,
    pub focus_handle: FocusHandle,
}

impl EventEmitter<FileEvent> for FileView {}

impl FileView {
    pub fn new(store: Entity<Store>, tab: FileTab, _: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            store,
            tab,
            focus_handle: cx.focus_handle(),
        }
    }

    /// The same tab was asked for again, perhaps as a diff or at another commit.
    pub fn show(&mut self, tab: FileTab, _: &mut Window, cx: &mut Context<Self>) {
        self.tab = tab;
        cx.notify();
    }

    pub fn is_dirty(&self) -> bool {
        false
    }
}

impl Render for FileView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        div()
            .track_focus(&self.focus_handle)
            .size_full()
            .p(sz(16.0))
            .text_color(p.muted)
            .child(self.tab.file_path().to_string())
    }
}
