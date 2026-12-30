//! The "+" of a tab strip: a terminal in any shell, or an agent, new or resumed.
use super::theme::sz;
use crate::i18n::t;
use crate::platform::System;
use crate::store::Store;
use arctri_core::types::EnvRef;
use gpui::{div, prelude::*, Anchor, Entity, SharedString};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::menu::{DropdownMenu, PopupMenu, PopupMenuItem};
use gpui_component::{Icon, Sizable};

pub fn new_tab_button(store: &Entity<Store>, group: &str, cx: &gpui::App) -> impl IntoElement {
    let store = store.clone();
    let group = group.to_string();
    let plus = Button::new(SharedString::from(format!("new-{group}")))
        .ghost()
        .small()
        .icon(Icon::default().path("icons/plus.svg").size(sz(14.0)))
        .tooltip(t(cx, "tab.new"))
        .on_click({
            let (store, group) = (store.clone(), group.clone());
            move |_, window, cx| {
                store.update(cx, |s, cx| {
                    s.layout.focus_group(&group);
                    s.open_here(None, window, cx);
                })
            }
        });
    let more = Button::new(SharedString::from(format!("new-more-{group}")))
        .ghost()
        .xsmall()
        .icon(
            Icon::default()
                .path("icons/chevron-down.svg")
                .size(sz(12.0)),
        )
        .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu: PopupMenu, _, cx| {
            let local = if cfg!(windows) {
                EnvRef::Windows
            } else {
                EnvRef::Local
            };
            let profiles = store.read(cx).profiles.clone();
            let agents = cx.global::<System>().agents.clone();
            let cwd = store.read(cx).active_tab().and_then(|t| t.info.cwd.clone());

            let mut menu = menu.scrollable(true);
            {
                let (store, group) = (store.clone(), group.clone());
                menu = menu.item(PopupMenuItem::new(t(cx, "launcher.terminal")).on_click(
                    move |_, window, cx| {
                        store.update(cx, |s, cx| {
                            s.layout.focus_group(&group);
                            s.open_here(None, window, cx);
                        })
                    },
                ));
            }
            for profile in profiles {
                let (store, group) = (store.clone(), group.clone());
                menu = menu.item(PopupMenuItem::new(profile.label.clone()).on_click(
                    move |_, window, cx| {
                        store.update(cx, |s, cx| {
                            s.layout.focus_group(&group);
                            s.open_here(Some(profile.id.clone()), window, cx);
                        })
                    },
                ));
            }
            let installed = agents.iter().filter(|a| {
                a.environments
                    .iter()
                    .any(|e| e.env == local && e.installation.is_some())
            });
            for (ix, agent) in installed.enumerate() {
                if ix == 0 {
                    menu = menu.separator();
                }
                let resumed = format!("{} · {}", agent.display_name, t(cx, "agent.resume"));
                for (label, resume) in [(agent.display_name.clone(), None), (resumed, Some("last"))]
                {
                    let (store, group) = (store.clone(), group.clone());
                    let (adapter, cwd) = (agent.adapter_id.clone(), cwd.clone());
                    menu = menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                        store.update(cx, |s, cx| {
                            s.layout.focus_group(&group);
                            s.start_agent(adapter.clone(), resume, cwd.clone(), window, cx);
                        })
                    }));
                }
            }
            menu
        });
    div().flex().items_center().child(plus).child(more)
}
