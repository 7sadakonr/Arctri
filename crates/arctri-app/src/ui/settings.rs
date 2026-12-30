use super::theme::{palette, sz};
use crate::store::Store;
use gpui::{div, prelude::*, Context, Entity, Window};

pub struct Settings {
    store: Entity<Store>,
}

impl Settings {
    pub fn new(store: Entity<Store>, _: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        Self { store }
    }
}

impl Render for Settings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let _ = &self.store;
        div()
            .w(sz(640.0))
            .h(sz(440.0))
            .p(sz(16.0))
            .rounded(sz(24.0))
            .bg(p.panel)
            .border_1()
            .border_color(p.border_strong)
            .child("Settings")
    }
}
