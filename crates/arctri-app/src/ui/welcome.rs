//! The page shown while no tab is open: start something new, go back to a recent folder, and see what was found
//! on this computer.
use super::actions::{NewTab, OpenFolder};
use super::components::{agent_logo, icon};
use super::theme::{self, palette, sz};
use super::titlebar::logo;
use crate::i18n::t;
use crate::platform::commands::{self, shortcut, CloneRepository, Number};
use crate::platform::recent::project_name;
use crate::platform::{install_guide, system, System};
use crate::store::Store;
use arctri_core::types::{env_setting_key, Integration};
use gpui::{
    div, prelude::*, Action, AnyElement, App, Context, Entity, SharedString, Stateful, Window,
};

const RECENT_SHOWN: usize = 5;

pub struct Welcome {
    store: Entity<Store>,
}

impl Welcome {
    pub fn new(store: Entity<Store>, _: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<System>(|_, cx| cx.notify()).detach();
        Self { store }
    }
}

/// An element the keyboard reaches with Tab, unless a dialog is over the page.
fn reachable(element: Stateful<gpui::Div>, stop: bool, cx: &App) -> Stateful<gpui::Div> {
    let p = palette(cx);
    element
        .when(stop, |s| s.tab_index(0))
        .border_1()
        .focus_visible(|s| s.border_color(p.fg))
}

fn heading(text: SharedString, cx: &App) -> gpui::Div {
    let p = palette(cx);
    div()
        .flex()
        .items_center()
        .gap(sz(14.0))
        .mt(sz(28.0))
        .mb(sz(12.0))
        .text_size(sz(11.0))
        .text_color(p.muted)
        .child(div().flex_none().child(text.to_uppercase()))
        .child(div().flex_1().h(sz(1.0)).bg(p.border))
}

fn key_hint(keys: Vec<String>, cx: &App) -> Option<gpui::Div> {
    let p = palette(cx);
    (!keys.is_empty()).then(|| {
        div()
            .px(sz(7.0))
            .py(sz(2.0))
            .rounded(sz(theme::RADIUS_XS))
            .bg(p.hover)
            .text_size(sz(11.0))
            .text_color(p.muted)
            .child(keys.join(" "))
    })
}

fn card(
    id: &'static str,
    name: &str,
    title: SharedString,
    below: Option<gpui::Div>,
    action: Box<dyn Action>,
    stop: bool,
    cx: &App,
) -> Stateful<gpui::Div> {
    let p = palette(cx);
    let card = div()
        .id(id)
        .flex_1()
        .min_w(sz(150.0))
        .max_w_full()
        .flex()
        .flex_col()
        .items_start()
        .p(sz(16.0))
        .rounded(sz(theme::RADIUS_LG))
        .bg(p.surface)
        .border_color(p.border)
        .cursor_pointer()
        .hover(|s| s.bg(p.hover))
        .child(
            div()
                .size(sz(34.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(sz(theme::RADIUS_SM))
                .bg(p.hover)
                .child(icon(name, 16.0, p.fg)),
        )
        .child(
            div()
                .mt(sz(16.0))
                .mb(sz(5.0))
                .font_family(theme::FONT_MEDIUM)
                .child(title),
        )
        .children(below)
        .on_click(move |_, window, cx| window.dispatch_action(action.boxed_clone(), cx));
    reachable(card, stop, cx)
}

impl Welcome {
    fn recent(&self, stop: bool, cx: &App) -> gpui::Div {
        let p = palette(cx);
        let store = self.store.read(cx);
        let list = div()
            .rounded(sz(theme::RADIUS_LG))
            .border_1()
            .border_color(p.border)
            .bg(p.surface)
            .overflow_hidden()
            .flex()
            .flex_col();
        if store.prefs.recent_projects.is_empty() {
            return list.child(
                div()
                    .px(sz(16.0))
                    .py(sz(12.0))
                    .text_size(sz(12.0))
                    .text_color(p.muted)
                    .child(t(cx, "welcome.noRecent")),
            );
        }
        list.children(
            store
                .prefs
                .recent_projects
                .iter()
                .take(RECENT_SHOWN)
                .enumerate()
                .map(|(i, r)| {
                    let detail = match &r.distro {
                        Some(distro) if r.env == "wsl" => format!("{distro}: {}", r.path),
                        _ => r.path.clone(),
                    };
                    let store = self.store.clone();
                    let forget = self.store.clone();
                    let row = div()
                        .id(("recent", i))
                        .group("recent")
                        .flex()
                        .items_center()
                        .gap(sz(12.0))
                        .h(sz(40.0))
                        .px(sz(16.0))
                        .border_color(gpui::transparent_black())
                        .cursor_pointer()
                        .hover(|s| s.bg(p.hover))
                        .child(icon("square-terminal", 14.0, p.muted))
                        .child(
                            div()
                                .flex_none()
                                .max_w(sz(220.0))
                                .truncate()
                                .font_family(theme::FONT_MEDIUM)
                                .child(project_name(&r.path).to_string()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(sz(11.5))
                                .text_color(p.muted)
                                .child(detail),
                        )
                        .child(
                            div()
                                .id(("recent-forget", i))
                                .size(sz(22.0))
                                .flex()
                                .flex_none()
                                .items_center()
                                .justify_center()
                                .rounded(sz(theme::RADIUS_XS))
                                .invisible()
                                .group_hover("recent", |s| s.visible())
                                .hover(|s| s.bg(p.border_strong))
                                .child(icon("x", 12.0, p.muted))
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    commands::forget_recent(&forget, i, cx);
                                }),
                        )
                        .children(key_hint(shortcut(&Number { n: i + 1 }, cx), cx))
                        .on_click(move |_, window, cx| {
                            commands::open_recent(&store, i, window, cx)
                        });
                    reachable(row, stop, cx).into_any_element()
                })
                .collect::<Vec<AnyElement>>(),
        )
    }

    fn environment(&self, cx: &App) -> gpui::Div {
        let p = palette(cx);
        let store = self.store.read(cx);
        let system = system(cx);
        let column = |title: SharedString| {
            div()
                .flex_1()
                .min_w(sz(250.0))
                .max_w_full()
                .flex()
                .flex_col()
                .gap(sz(8.0))
                .p(sz(16.0))
                .rounded(sz(theme::RADIUS_LG))
                .bg(p.surface)
                .border_1()
                .border_color(p.border)
                .child(
                    div()
                        .mb(sz(4.0))
                        .text_size(sz(11.0))
                        .text_color(p.muted)
                        .child(title.to_uppercase()),
                )
        };
        let line = |ok: bool, logo: Option<gpui::Svg>, name: String, note: SharedString| {
            div()
                .flex()
                .items_center()
                .gap(sz(8.0))
                .text_size(sz(12.5))
                .child(div().size(sz(6.0)).flex_none().rounded_full().bg(if ok {
                    p.ok
                } else {
                    p.subtle
                }))
                .children(logo)
                .child(div().flex_1().min_w_0().truncate().child(name))
                .child(
                    div()
                        .flex_none()
                        .text_size(sz(11.5))
                        .text_color(p.muted)
                        .child(note),
                )
        };

        let mut shells = column(t(cx, "env.shells"));
        if store.profiles.is_empty() {
            shells = shells.child(
                div()
                    .text_size(sz(12.0))
                    .text_color(p.muted)
                    .child(t(cx, "env.checking")),
            );
        }
        for profile in &store.profiles {
            let note = if profile.integration == Integration::Blocks {
                "env.shellBlocks"
            } else {
                "env.shellClassic"
            };
            shells = shells.child(line(true, None, profile.label.clone(), t(cx, note)));
        }

        let mut agents = column(t(cx, "env.agents"));
        if system.agents.is_empty() {
            agents = agents.child(
                div()
                    .text_size(sz(12.0))
                    .text_color(p.muted)
                    .child(t(cx, "env.checking")),
            );
        }
        for (i, agent) in system.agents.iter().enumerate() {
            let found: Vec<String> = agent
                .environments
                .iter()
                .filter(|e| e.installation.is_some())
                .map(|e| env_setting_key(&e.env))
                .collect();
            if !found.is_empty() {
                agents = agents.child(line(
                    true,
                    Some(agent_logo(&agent.adapter_id, 13.0, cx)),
                    agent.display_name.clone(),
                    t(cx, "system.ready"),
                ));
                continue;
            }
            let guide = install_guide(&agent.adapter_id);
            agents = agents.child(
                line(
                    false,
                    Some(agent_logo(&agent.adapter_id, 13.0, cx)),
                    agent.display_name.clone(),
                    "".into(),
                )
                .child(
                    div()
                        .id(("guide", i))
                        .text_size(sz(11.5))
                        .text_color(p.muted)
                        .cursor_pointer()
                        .hover(|s| s.text_color(p.fg))
                        .child(t(cx, "launcher.installHelp"))
                        .on_click(move |_, _, cx| cx.open_url(guide)),
                ),
            );
        }
        agents = agents.child(
            div()
                .mt(sz(2.0))
                .text_size(sz(11.5))
                .text_color(p.muted)
                .child(t(cx, "env.agentsNote")),
        );

        div()
            .flex()
            .flex_wrap()
            .gap(sz(12.0))
            .child(shells)
            .child(agents)
    }
}

impl Render for Welcome {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let stop = self.store.read(cx).overlay.is_none();
        let header = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(sz(16.0))
            .child(logo(70.0, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(sz(34.0))
                            .line_height(sz(40.0))
                            .font_weight(gpui::FontWeight::BOLD)
                            .child("Arctri"),
                    )
                    .child(
                        div()
                            .text_size(sz(12.5))
                            .text_color(p.muted)
                            .child(t(cx, "system.tagline")),
                    ),
            );
        let cards = div()
            .flex()
            .flex_wrap()
            .gap(sz(12.0))
            .child(card(
                "welcome-terminal",
                "plus",
                t(cx, "welcome.newTerminal"),
                key_hint(shortcut(&NewTab, cx), cx),
                Box::new(NewTab),
                stop,
                cx,
            ))
            .child(card(
                "welcome-folder",
                "folder-open",
                t(cx, "welcome.openProject"),
                key_hint(shortcut(&OpenFolder, cx), cx),
                Box::new(OpenFolder),
                stop,
                cx,
            ))
            .child(card(
                "welcome-clone",
                "git-fork",
                t(cx, "welcome.cloneRepo"),
                Some(
                    div()
                        .text_size(sz(11.5))
                        .text_color(p.muted)
                        .child(t(cx, "system.fromUrl")),
                ),
                Box::new(CloneRepository),
                stop,
                cx,
            ));
        div().id("welcome").size_full().overflow_y_scroll().child(
            // centred while it fits, scrolled from the top once it does not
            div()
                .min_h_full()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .px(sz(20.0))
                .py(sz(32.0))
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .max_w(sz(660.0))
                        .flex_none()
                        .flex()
                        .flex_col()
                        .child(header)
                        .child(heading(t(cx, "welcome.getStarted"), cx))
                        .child(cards)
                        .child(heading(t(cx, "welcome.recent"), cx))
                        .child(self.recent(stop, cx))
                        .child(heading(t(cx, "env.title"), cx))
                        .child(self.environment(cx)),
                ),
        )
    }
}
