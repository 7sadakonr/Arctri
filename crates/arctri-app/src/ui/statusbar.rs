//! The strip at the bottom: the folder of the session in front (click copies it, double click shows it in the file
//! manager) and its git branch (click lists the branches).
use super::components::icon;
use super::theme::{self, palette, sz};
use crate::platform::commands;
use crate::store::Store;
use gpui::{div, prelude::*, App, ClipboardItem, Context, Entity, SharedString, Stateful, Window};
use serde_json::json;

pub struct StatusBar {
    store: Entity<Store>,
}

impl StatusBar {
    pub fn new(store: Entity<Store>, _: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        Self { store }
    }
}

fn entry(id: &'static str, name: &str, text: SharedString, cx: &App) -> Stateful<gpui::Div> {
    let p = palette(cx);
    div()
        .id(id)
        .h(sz(20.0))
        .min_w_0()
        .flex()
        .items_center()
        .gap(sz(6.0))
        .px(sz(8.0))
        .rounded(sz(theme::RADIUS_XS))
        .cursor_pointer()
        .hover(|s| s.bg(p.hover).text_color(p.fg))
        .child(icon(name, 12.0, p.muted))
        .child(div().min_w_0().truncate().child(text))
}

impl Render for StatusBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let info = self.store.read(cx).active_tab().map(|tab| &tab.info);
        let folder = info
            .and_then(|i| i.cwd.as_ref())
            .map(|c| c.path().to_string());
        let branch = info.and_then(|i| i.git_branch.clone());
        let folder = folder.map(|path| {
            let shown: SharedString = path.clone().into();
            entry("status-folder", "folder", shown, cx).on_click(move |event, _, cx| {
                if event.click_count() > 1 {
                    cx.reveal_path(std::path::Path::new(&path));
                } else {
                    cx.write_to_clipboard(ClipboardItem::new_string(path.clone()));
                }
            })
        });
        let branch = branch.map(|name| {
            let store = self.store.clone();
            entry("status-branch", "git-branch", name.into(), cx)
                .flex_none()
                .max_w(sz(240.0))
                .on_click(move |_, _, cx| {
                    commands::set_pref(
                        &store,
                        json!({ "sidebarOpen": true, "sidebarView": "branches" }),
                        cx,
                    )
                })
        });
        div()
            .h(sz(24.0))
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap(sz(8.0))
            .px(sz(8.0))
            .text_size(sz(11.0))
            .text_color(p.muted)
            .child(div().min_w_0().flex().children(folder))
            .children(branch)
    }
}
