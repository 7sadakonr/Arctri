//! The "+" of a tab strip: a terminal in any shell, or an agent, new or resumed.
use super::theme::sz;
use crate::i18n::t;
use crate::platform::System;
use crate::store::{Launch, Store};
use arctri_core::types::EnvRef;
use gpui::{prelude::*, Anchor, Entity, SharedString};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::menu::{DropdownMenu, PopupMenu, PopupMenuItem};
use gpui_component::{Icon, Sizable};

pub fn new_tab_button(store: &Entity<Store>, group: &str, cx: &gpui::App) -> impl IntoElement {
    let store = store.clone();
    let group = group.to_string();
    Button::new(SharedString::from(format!("new-{group}")))
        .ghost()
        .small()
        .icon(Icon::default().path("icons/plus.svg").size(sz(14.0)))
        .tooltip(t(cx, "tab.new"))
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
                            s.open_terminal(None, window, cx);
                        })
                    },
                ));
            }
            for profile in profiles {
                let (store, group) = (store.clone(), group.clone());
                menu = menu.item(PopupMenuItem::new(profile.label.clone()).on_click(
                    move |_, window, cx| {
                        let launch = Launch {
                            profile: Some(profile.id.clone()),
                            ..Launch::default()
                        };
                        store.update(cx, |s, cx| {
                            s.layout.focus_group(&group);
                            s.open(launch, window, cx);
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
        })
}
