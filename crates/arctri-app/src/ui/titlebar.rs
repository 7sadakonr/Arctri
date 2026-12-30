//! The strip at the top: traffic lights (macOS) or menus and window buttons (Windows), the folder of the tab in
//! front in the middle, its git branch, what waits for the person and the side panel.
use super::actions::ToggleSidePanel;
use super::components::{agent_logo, icon, icon_button};
use super::theme::{self, palette, sz};
use crate::i18n::t;
use crate::platform::commands::{self, shortcut};
use crate::platform::menu::{self, Item};
use crate::platform::System;
use crate::store::Store;
use gpui::{
    deferred, div, img, prelude::*, AnyElement, App, ClipboardItem, Context, Entity, Image,
    ImageFormat, MouseButton, Stateful, Window, WindowControlArea,
};
use serde_json::json;
use std::sync::Arc;

/// Arctri's own mark, `components/ArctriMark.tsx`, in one colour.
pub fn logo(width: f32, cx: &App) -> impl IntoElement {
    let fill = if palette(cx).dark {
        "#ededed"
    } else {
        "#111111"
    };
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 320 289" width="320" height="289" fill="{fill}"><path d="M160.007 0C175.032 0 188.912 8.02623 196.407 21.0479L314.407 226.048C325.979 246.151 319.062 271.829 298.959 283.4C278.856 294.972 253.178 288.056 241.606 267.952L160.007 126.189L78.4072 267.952C66.8355 288.056 41.1581 294.972 21.0547 283.4C0.951332 271.829 -5.96512 246.151 5.60645 226.048L123.606 21.0479L123.962 20.4404C131.535 7.77672 145.217 0 160.007 0Z"/><rect x="112" y="227" width="96" height="40" rx="20"/></svg>"#
    );
    img(Arc::new(Image::from_bytes(
        ImageFormat::Svg,
        svg.into_bytes(),
    )))
    .w(sz(width))
    .h(sz(width * 289.0 / 320.0))
    .flex_none()
}

/// The menus and window buttons of Windows. `ARCTRI_WINDOWS_CHROME` shows them elsewhere, to look at them.
fn windows_chrome() -> bool {
    !cfg!(target_os = "macos")
        || (cfg!(feature = "screenshot") && std::env::var_os("ARCTRI_WINDOWS_CHROME").is_some())
}

#[derive(Clone, Copy, PartialEq)]
enum Open {
    Menu(usize),
    Bell,
}

pub struct TitleBar {
    store: Entity<Store>,
    open: Option<Open>,
}

impl TitleBar {
    pub fn new(store: Entity<Store>, _: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<System>(|_, cx| cx.notify()).detach();
        // a screenshot can start with a menu open: `ARCTRI_OPEN_MENU=0`
        let open = cfg!(feature = "screenshot")
            .then(|| std::env::var("ARCTRI_OPEN_MENU").ok()?.parse().ok())
            .flatten()
            .map(Open::Menu);
        Self { store, open }
    }

    fn set_open(&mut self, open: Option<Open>, cx: &mut Context<Self>) {
        self.open = open;
        cx.notify();
    }

    fn dropdown(&self, cx: &mut Context<Self>) -> gpui::Div {
        let p = palette(cx);
        div()
            .absolute()
            .top(sz(32.0))
            .min_w(sz(240.0))
            .max_h(sz(520.0))
            .flex()
            .flex_col()
            .p(sz(5.0))
            .rounded(sz(theme::RADIUS_MD))
            .bg(p.panel)
            .border_1()
            .border_color(p.border_strong)
            .shadow_lg()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|bar, _, _, cx| bar.set_open(None, cx)))
    }

    fn menu_rows(&self, items: Vec<Item>, rows: &mut Vec<AnyElement>, cx: &mut Context<Self>) {
        let p = palette(cx);
        for item in items {
            let index = rows.len();
            match item {
                Item::Separator => rows.push(
                    div()
                        .h(sz(1.0))
                        .mx(sz(6.0))
                        .my(sz(4.0))
                        .bg(p.border)
                        .into_any_element(),
                ),
                Item::Sub { title, items } => {
                    rows.push(
                        div()
                            .px(sz(8.0))
                            .pt(sz(6.0))
                            .pb(sz(2.0))
                            .text_size(sz(11.0))
                            .text_color(p.subtle)
                            .child(title)
                            .into_any_element(),
                    );
                    self.menu_rows(items, rows, cx);
                }
                Item::Command {
                    title,
                    action,
                    checked,
                    ..
                } => {
                    let keys = shortcut(action.as_ref(), cx).join(" ");
                    rows.push(
                        div()
                            .id(("menu-item", index))
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(sz(8.0))
                            .h(sz(28.0))
                            .px(sz(8.0))
                            .rounded(sz(theme::RADIUS_XS))
                            .cursor_pointer()
                            .text_size(sz(12.0))
                            .hover(|s| s.bg(p.hover))
                            .child(
                                div()
                                    .w(sz(14.0))
                                    .flex_none()
                                    .when(checked, |s| s.child(icon("check", 13.0, p.fg))),
                            )
                            .child(div().flex_1().truncate().child(title))
                            .child(div().text_size(sz(11.0)).text_color(p.subtle).child(keys))
                            .on_click(cx.listener(move |bar, _, window, cx| {
                                bar.set_open(None, cx);
                                window.dispatch_action(action.boxed_clone(), cx);
                            }))
                            .into_any_element(),
                    );
                }
            }
        }
    }

    fn menus(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let model = menu::model(self.store.read(cx), cx);
        let mut bar = div().flex().items_center().gap(sz(2.0));
        for (i, (name, items)) in model.into_iter().enumerate() {
            let open = self.open == Some(Open::Menu(i));
            let list = open.then(|| {
                let mut rows = Vec::new();
                self.menu_rows(items, &mut rows, cx);
                deferred(
                    self.dropdown(cx)
                        .left_0()
                        .id(("menu-list", i))
                        .overflow_y_scroll()
                        .children(rows),
                )
            });
            bar = bar.child(
                div()
                    .relative()
                    .child(
                        div()
                            .id(("menu", i))
                            .px(sz(9.0))
                            .h(sz(26.0))
                            .flex()
                            .items_center()
                            .rounded(sz(theme::RADIUS_XS))
                            .cursor_pointer()
                            .text_size(sz(12.0))
                            .text_color(p.muted)
                            .when(open, |s| s.bg(p.hover).text_color(p.fg))
                            .hover(|s| s.bg(p.hover).text_color(p.fg))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |bar, _, _, cx| {
                                let next =
                                    (bar.open != Some(Open::Menu(i))).then_some(Open::Menu(i));
                                bar.set_open(next, cx);
                            }))
                            .child(name),
                    )
                    .children(list),
            );
        }
        bar
    }

    fn bell(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let store = self.store.read(cx);
        let waiting: Vec<(String, String, &'static str, &'static str)> =
            commands::attention(store, cx)
                .into_iter()
                .map(|(id, title, state)| {
                    let agent = store
                        .tabs
                        .iter()
                        .find(|tab| tab.info.id == *id)
                        .and_then(|tab| tab.info.agent_in_tab())
                        .map_or("claude-code", |a| a.as_str());
                    (id.to_string(), title.to_string(), state, agent)
                })
                .collect();
        let open = self.open == Some(Open::Bell);
        let list = open.then(|| {
            let mut list = self.dropdown(cx).right_0().w(sz(280.0)).child(
                div()
                    .px(sz(8.0))
                    .py(sz(6.0))
                    .text_size(sz(12.0))
                    .font_family(theme::FONT_MEDIUM)
                    .child(t(cx, "attention.title")),
            );
            if waiting.is_empty() {
                list = list.child(
                    div()
                        .px(sz(8.0))
                        .pb(sz(8.0))
                        .text_size(sz(12.0))
                        .text_color(p.muted)
                        .child(t(cx, "attention.empty")),
                );
            }
            for (i, (id, title, state, agent)) in waiting.iter().cloned().enumerate() {
                list = list.child(
                    div()
                        .id(("attention", i))
                        .flex()
                        .items_center()
                        .gap(sz(8.0))
                        .px(sz(8.0))
                        .py(sz(6.0))
                        .rounded(sz(theme::RADIUS_XS))
                        .cursor_pointer()
                        .hover(|s| s.bg(p.hover))
                        .text_size(sz(12.0))
                        .child(agent_logo(agent, 13.0, cx))
                        .child(div().flex_1().truncate().child(title))
                        .child(div().text_color(p.muted).child(t(cx, state)))
                        .on_click(cx.listener(move |bar, _, window, cx| {
                            bar.set_open(None, cx);
                            bar.store.update(cx, |s, cx| {
                                s.backend
                                    .send("agentStatus:markRead", json!({ "sessionId": id }));
                                s.activate(&id, window, cx);
                            });
                        })),
                );
            }
            deferred(list)
        });
        div()
            .relative()
            .child(
                icon_button("bell", "bell", cx)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|bar, _, _, cx| {
                        let next = (bar.open != Some(Open::Bell)).then_some(Open::Bell);
                        bar.set_open(next, cx);
                    })),
            )
            .when(!waiting.is_empty(), |s| {
                s.child(
                    div()
                        .absolute()
                        .top(sz(5.0))
                        .right(sz(6.0))
                        .size(sz(7.0))
                        .rounded_full()
                        .bg(p.warn),
                )
            })
            .children(list)
    }
}

/// A pill of the title bar: an icon and one line of text.
fn pill(id: &'static str, name: &str, text: String, cx: &App) -> Stateful<gpui::Div> {
    let p = palette(cx);
    div()
        .id(id)
        .h(sz(26.0))
        .min_w_0()
        .flex()
        .items_center()
        .gap(sz(7.0))
        .px(sz(12.0))
        .rounded_full()
        .bg(p.surface)
        .text_size(sz(11.5))
        .text_color(p.muted)
        .cursor_pointer()
        .hover(|s| s.bg(p.hover).text_color(p.fg))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .when(!name.is_empty(), |s| s.child(icon(name, 12.0, p.muted)))
        .child(div().min_w_0().truncate().child(text))
}

fn window_button(
    id: &'static str,
    name: &str,
    area: WindowControlArea,
    cx: &App,
) -> Stateful<gpui::Div> {
    let p = palette(cx);
    let close = area == WindowControlArea::Close;
    div()
        .id(id)
        .w(sz(40.0))
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .window_control_area(area)
        .hover(move |s| s.bg(if close { p.danger } else { p.hover }))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        // Windows handles the area itself; elsewhere (the preview) the click has to
        .on_click(move |_, window, cx| {
            if cfg!(windows) {
                return;
            }
            match area {
                WindowControlArea::Min => window.minimize_window(),
                WindowControlArea::Max => window.zoom_window(),
                _ => cx.quit(),
            }
        })
        .child(icon(name, 14.0, p.muted))
}

impl Render for TitleBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let windows = windows_chrome();
        let store = self.store.read(cx);
        let info = store.active_tab().map(|tab| &tab.info);
        let folder = info
            .and_then(|i| i.cwd.as_ref())
            .map(|c| c.path().to_string());
        let branch = info.and_then(|i| i.git_branch.clone());
        let side_open = store.prefs.sidebar_open;
        let menus = windows.then(|| self.menus(cx));
        let bell = self.bell(cx);
        // the lights leave with the title bar in full screen
        let lights = cfg!(target_os = "macos") && !windows && !window.is_fullscreen();

        let location = match folder {
            Some(path) => {
                let copy = path.clone();
                pill("location-path", "folder", path.clone(), cx)
                    .max_w(sz(520.0))
                    .on_click(move |event, _, cx| {
                        if event.click_count() > 1 {
                            cx.reveal_path(std::path::Path::new(&path));
                        } else {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                        }
                    })
            }
            None => pill("location-path", "", "Arctri".to_string(), cx),
        };
        let branch = branch.map(|name| {
            let store = self.store.clone();
            pill("location-branch", "git-branch", name, cx)
                .max_w(sz(220.0))
                .border_1()
                .border_color(p.border)
                .bg(p.bg)
                .on_click(move |_, _, cx| {
                    commands::set_pref(
                        &store,
                        json!({ "sidebarOpen": true, "sidebarView": "branches" }),
                        cx,
                    )
                })
        });

        div()
            .id("titlebar")
            .h(sz(42.0))
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .gap(sz(8.0))
            .window_control_area(WindowControlArea::Drag)
            .on_mouse_down(MouseButton::Left, |event, window, _| {
                if event.click_count > 1 {
                    window.titlebar_double_click();
                } else {
                    window.start_window_move();
                }
            })
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap(sz(10.0))
                    // the traffic lights are placed by the system, in real pixels
                    .map(|s| {
                        if lights {
                            s.pl(gpui::px(82.0))
                        } else {
                            s.pl(sz(14.0))
                        }
                    })
                    .child(logo(18.0, cx))
                    .children(menus),
            )
            .child(
                div()
                    .min_w_0()
                    .max_w(gpui::relative(0.42))
                    .flex()
                    .justify_center()
                    .child(location),
            )
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(sz(4.0))
                    .children(super::update::pill(cx))
                    .children(branch)
                    .child(bell)
                    .child(
                        icon_button("toggle-side", "panel-right", cx)
                            .when(side_open, |s| s.bg(p.surface))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(ToggleSidePanel), cx)
                            }),
                    )
                    .when(windows, |s| {
                        s.child(window_button("min", "minus", WindowControlArea::Min, cx))
                            .child(window_button("max", "square", WindowControlArea::Max, cx))
                            .child(window_button("close", "x", WindowControlArea::Close, cx))
                    })
                    .when(!windows, |s| s.pr(sz(10.0))),
            )
    }
}
