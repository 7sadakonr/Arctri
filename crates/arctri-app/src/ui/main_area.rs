//! What the tab in front shows: its terminal, or the welcome screen when there is none.
use super::components::panel;
use super::theme::{palette, sz};
use super::welcome::Welcome;
use crate::store::Store;
use gpui::{div, prelude::*, Context, Entity, Window};

pub struct MainArea {
    store: Entity<Store>,
    welcome: Entity<Welcome>,
}

impl MainArea {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        let welcome = cx.new(|cx| Welcome::new(store.clone(), window, cx));
        Self { store, welcome }
    }
}

impl Render for MainArea {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let store = self.store.read(cx);
        let view = store.active_tab().map(|t| t.view.clone());
        let error = store.error.clone();
        panel(cx)
            .size_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .children(error.map(|e| div().p(sz(8.0)).text_color(p.danger).child(e)))
            .child(match view {
                Some(view) => div().flex_1().min_h_0().child(view),
                None => div().flex_1().min_h_0().child(self.welcome.clone()),
            })
    }
}
