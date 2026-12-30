//! The "+" and the menu of the empty part of the list (`NewWorkspaceMenu.tsx`), with the folders opened lately.
use super::{model, Rail};
use crate::i18n::t;
use crate::platform::recent::{is_home_folder, project_name};
use crate::store::RecentProject;
use crate::ui::actions::{OpenSettings, ToggleRail};
use crate::ui::components::{icon, icon_button};
use crate::ui::theme::{self, palette, sz};
use arctri_core::types::SpaceKind;
use gpui::{div, prelude::*, AnyElement, Context, WeakEntity, Window};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::menu::{ContextMenuExt, DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_component::tooltip::Tooltip;
use gpui_component::Sizable as _;
use serde_json::json;

const SHOWN: usize = 8;

#[derive(Clone)]
struct Folder {
    project: RecentProject,
    /// Already a workspace.
    open: bool,
}

impl Rail {
    fn recent(&self, cx: &Context<Self>) -> Vec<Folder> {
        let store = self.store.read(cx);
        store
            .prefs
            .recent_projects
            .iter()
            .filter(|r| !is_home_folder(&r.path))
            .take(SHOWN)
            .map(|r| Folder {
                open: self
                    .spaces
                    .iter()
                    .any(|s| s.kind == SpaceKind::Project && s.path.path() == r.path),
                project: r.clone(),
            })
            .collect()
    }

    /// Puts a workspace's folder on top of the recent ones, so that it can be found again once closed.
    pub(super) fn remember(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(space) = self
            .spaces
            .iter()
            .find(|s| s.id == id && s.kind == SpaceKind::Project)
        else {
            return;
        };
        let Ok(cwd) = serde_json::to_value(&space.path) else {
            return;
        };
        self.store.update(cx, |s, cx| s.remember_project(&cwd, cx));
    }

    pub(super) fn focus_row(
        &mut self,
        from: &str,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ids: Vec<&str> = model::rail_tree(&self.spaces)
            .into_iter()
            .map(|(space, _)| space.id.as_str())
            .collect();
        let Some(at) = ids.iter().position(|id| *id == from) else {
            return;
        };
        let next = at.saturating_add_signed(delta).min(ids.len() - 1);
        if let Some(focus) = self.row_focus.get(ids[next]) {
            focus.focus(window, cx);
        }
    }

    pub(super) fn new_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let recent = self.recent(cx);
        // with nothing to offer, a menu of one entry would only add a click
        if recent.is_empty() {
            return icon_button("new-space", "plus", cx)
                .tooltip(|window, cx| Tooltip::new(t(cx, "spaces.newTip")).build(window, cx))
                .on_click(cx.listener(|this, _, window, cx| this.add_workspace(window, cx)))
                .into_any_element();
        }
        let p = palette(cx);
        let rail = cx.entity().downgrade();
        Button::new("new-space-menu")
            .ghost()
            .small()
            .size(sz(28.0))
            .child(icon("plus", 15.0, p.muted))
            .tooltip(t(cx, "spaces.newTipMenu"))
            .dropdown_menu(move |menu, _, cx| {
                recent_items(menu, &rail, &recent, cx)
                    .separator()
                    .item(entry(
                        &rail,
                        t(cx, "spaces.openFolderEllipsis"),
                        |this, window, cx| this.add_workspace(window, cx),
                    ))
            })
            .into_any_element()
    }

    /// What is left under the rows, which has a menu of its own.
    pub(super) fn empty_area(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let recent = self.recent(cx);
        let rail = cx.entity().downgrade();
        div()
            .id("spaces-empty-area")
            .flex_1()
            .w_full()
            .min_h(sz(32.0))
            .context_menu(move |menu, _, cx| {
                let mut menu = menu.item(entry(
                    &rail,
                    t(cx, "spaces.menu.new"),
                    |this, window, cx| this.add_workspace(window, cx),
                ));
                if !recent.is_empty() {
                    menu = recent_items(menu.separator(), &rail, &recent, cx);
                }
                menu.separator()
                    .menu(t(cx, "spaces.menu.hide"), Box::new(ToggleRail))
                    .menu(t(cx, "spaces.menu.settings"), Box::new(OpenSettings))
            })
    }
}

fn entry(
    rail: &WeakEntity<Rail>,
    label: gpui::SharedString,
    act: fn(&mut Rail, &mut Window, &mut Context<Rail>),
) -> PopupMenuItem {
    let rail = rail.clone();
    PopupMenuItem::new(label).on_click(move |_, window, cx| {
        let _ = rail.update(cx, |this, cx| act(this, window, cx));
    })
}

fn recent_items(
    menu: PopupMenu,
    rail: &WeakEntity<Rail>,
    recent: &[Folder],
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let home = std::env::var("HOME").ok().filter(|h| !h.is_empty());
    let mut menu = menu.label(t(cx, "spaces.recent"));
    for folder in recent {
        let name = project_name(&folder.project.path).to_string();
        let path = match home
            .as_deref()
            .and_then(|h| folder.project.path.strip_prefix(h))
        {
            Some(rest) if rest.starts_with('/') => format!("~{rest}"),
            _ => folder.project.path.clone(),
        };
        let open = folder.open.then(|| t(cx, "spaces.opened"));
        let (rail, project) = (rail.clone(), folder.project.clone());
        menu = menu.item(
            PopupMenuItem::element(move |_, cx| {
                let p = palette(cx);
                let note = |text| div().text_size(sz(11.0)).text_color(p.muted).child(text);
                div()
                    .w(sz(240.0))
                    .flex()
                    .items_center()
                    .gap(sz(8.0))
                    .py(sz(2.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .font_family(theme::FONT_MEDIUM)
                                    .child(name.clone()),
                            )
                            .child(note(path.clone().into()).truncate()),
                    )
                    .children(open.clone().map(note))
            })
            .on_click(move |_, window, cx| {
                let cwd = json!({ "cwd": {
                    "env": project.env, "path": project.path, "distro": project.distro,
                }});
                let _ = rail.update(cx, |this, cx| {
                    // a folder that is a workspace already is shown, not opened a second time
                    this.make("spaces:openWorkspace", cwd, window, cx);
                });
            }),
        );
    }
    menu
}
