use super::theme::{palette, sz};
use crate::store::Store;
use gpui::{div, prelude::*, Context, Entity, Window};

pub struct TitleBar {
    store: Entity<Store>,
}

impl TitleBar {
    pub fn new(store: Entity<Store>, _: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        Self { store }
    }
}

impl Render for TitleBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let _ = &self.store;
        div()
            .h(sz(40.0))
            .w_full()
            .flex()
            .items_center()
            .justify_center()
            .text_color(p.muted)
            .child("Arctri")
    }
}
