//! The row of tabs above the main pane.
use super::components::{icon, icon_button};
use super::theme::{self, palette, sz};
use crate::store::Store;
use gpui::{div, prelude::*, Context, Entity, Window};

pub struct Tabs {
    store: Entity<Store>,
}

impl Tabs {
    pub fn new(store: Entity<Store>, _: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        Self { store }
    }
}

impl Render for Tabs {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let store = self.store.read(cx);
        let tabs: Vec<_> = store
            .tabs
            .iter()
            .map(|t| {
                (
                    t.info.id.clone(),
                    t.info.title.clone(),
                    store.active.as_deref() == Some(t.info.id.as_str()),
                )
            })
            .collect();
        div()
            .h(sz(36.0))
            .w_full()
            .px(sz(8.0))
            .flex()
            .items_center()
            .gap(sz(4.0))
            .children(
                tabs.into_iter()
                    .enumerate()
                    .map(|(i, (id, title, active))| {
                        let store = self.store.clone();
                        div()
                            .id(("tab", i))
                            .h(sz(28.0))
                            .max_w(sz(200.0))
                            .px(sz(10.0))
                            .flex()
                            .items_center()
                            .gap(sz(8.0))
                            .rounded(sz(theme::RADIUS_SM))
                            .cursor_pointer()
                            .text_size(sz(12.0))
                            .text_color(if active { p.fg } else { p.muted })
                            .when(active, |s| s.bg(p.surface))
                            .hover(|s| s.bg(p.hover))
                            .child(icon("square-terminal", 13.0, p.muted))
                            .child(div().truncate().child(title))
                            .on_click(move |_, window, cx| {
                                store.update(cx, |s, cx| s.activate(&id, window, cx));
                            })
                    }),
            )
            .child(icon_button("new-tab", "plus", cx).on_click({
                let store = self.store.clone();
                move |_, window, cx| store.update(cx, |s, cx| s.open_terminal(None, window, cx))
            }))
    }
}
