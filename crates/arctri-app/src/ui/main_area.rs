//! What the tab in front shows: its terminal, or the welcome screen when there is none.
use super::components::{button, panel, Kind};
use super::theme::{palette, sz};
use super::welcome::Welcome;
use crate::i18n::{t, tf};
use crate::store::Store;
use arctri_core::types::{IntegrationStatus, Presentation, SessionInfo, SessionKind, SessionState};
use gpui::{div, prelude::*, Context, Entity, SharedString, Window};

pub struct MainArea {
    store: Entity<Store>,
    welcome: Entity<Welcome>,
}

impl MainArea {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe_in(&store, window, |area, _, window, cx| {
            area.apply_look(window, cx);
            cx.notify();
        })
        .detach();
        let welcome = cx.new(|cx| Welcome::new(store.clone(), window, cx));
        Self { store, welcome }
    }

    /// Font size and cursor style of the preferences, in every terminal.
    fn apply_look(&self, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let prefs = &store.prefs;
        let (size, style, scrollback) = (
            prefs.font_size as f32,
            prefs.cursor_style.clone(),
            prefs.scrollback as usize,
        );
        let views: Vec<_> = store.tabs.iter().map(|t| t.view.clone()).collect();
        for view in views {
            view.update(cx, |view, cx| {
                view.set_look(size, &style, scrollback, window, cx)
            });
        }
    }

    /// The line under a session that ended or that has no command blocks.
    fn footer(&self, info: &SessionInfo, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let p = palette(cx);
        let bar = |text: SharedString, color| {
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(sz(8.0))
                .px(sz(14.0))
                .py(sz(6.0))
                .border_t_1()
                .border_color(p.border)
                .text_size(sz(12.0))
                .text_color(color)
                .child(div().flex_1().child(text))
        };
        if matches!(info.state, SessionState::Exited | SessionState::Failed) {
            let exit = info.exit.as_ref();
            let code = exit.and_then(|e| e.code).unwrap_or(0);
            let failed = info.state == SessionState::Failed;
            let text = if failed {
                let reason = exit.and_then(|e| e.reason.as_deref()).unwrap_or("");
                tf(cx, "session.failed", &[("reason", reason)])
            } else {
                tf(cx, "session.exited", &[("code", &code.to_string())])
            };
            let color = if failed || code != 0 {
                p.danger
            } else {
                p.muted
            };
            let restart = button("restart", t(cx, "session.restart"), Kind::Secondary, cx)
                .on_click({
                    let (store, id) = (self.store.clone(), info.id.clone());
                    let cwd = info.cwd.as_ref().map(|c| c.path().to_string());
                    move |_, window, cx| {
                        store.update(cx, |s, cx| {
                            s.close_tab(&id, window, cx);
                            s.open_terminal(cwd.clone(), window, cx);
                        });
                    }
                });
            let close = button("close", t(cx, "session.close"), Kind::Ghost, cx).on_click({
                let (store, id) = (self.store.clone(), info.id.clone());
                move |_, window, cx| store.update(cx, |s, cx| s.close_tab(&id, window, cx))
            });
            return Some(bar(text, color).child(restart).child(close));
        }
        if info.kind != SessionKind::Shell {
            return None;
        }
        match info.integration {
            IntegrationStatus::Unavailable if info.presentation == Presentation::Blocks => {
                Some(bar(t(cx, "banner.noIntegration"), p.muted))
            }
            IntegrationStatus::Degraded => Some(bar(t(cx, "banner.degraded"), p.warn)),
            _ => None,
        }
    }
}

impl Render for MainArea {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let store = self.store.read(cx);
        let tab = store.active_tab().map(|t| (t.view.clone(), t.info.clone()));
        let error = store.error.clone();
        let footer = tab.as_ref().and_then(|(_, info)| self.footer(info, cx));
        panel(cx)
            .size_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .children(error.map(|e| div().p(sz(8.0)).text_color(p.danger).child(e)))
            .child(match tab {
                Some((view, _)) => div().flex_1().min_h_0().child(view),
                None => div().flex_1().min_h_0().child(self.welcome.clone()),
            })
            .children(footer)
    }
}
