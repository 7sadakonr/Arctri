use super::theme::{palette, sz};
use crate::store::Store;
use gpui::{div, prelude::*, Context, Entity, Window};

pub struct Rail {
    store: Entity<Store>,
}

impl Rail {
    pub fn new(store: Entity<Store>, _: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        Self { store }
    }
}

impl Render for Rail {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let _ = &self.store;
        div()
            .w(sz(220.0))
            .h_full()
            .p(sz(8.0))
            .text_color(p.muted)
            .child("Workspaces")
    }
}
