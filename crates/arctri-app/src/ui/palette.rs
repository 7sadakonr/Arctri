use super::theme::{palette, sz};
use crate::store::Store;
use gpui::{div, prelude::*, Context, Entity, Window};

pub struct Palette {
    store: Entity<Store>,
}

impl Palette {
    pub fn new(store: Entity<Store>, _: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        Self { store }
    }
}

impl Render for Palette {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let _ = &self.store;
        div()
            .w(sz(520.0))
            .p(sz(12.0))
            .rounded(sz(16.0))
            .bg(p.panel)
            .border_1()
            .border_color(p.border_strong)
            .child("Command palette")
    }
}
