//! The worktree dialogs (`features/spaces/{NewWorktreeDialog,OpenWorktreeDialog}.tsx`) and merge.
use super::theme::{self, palette, sz};
use crate::i18n::{t, tf};
use crate::store::Store;
use arctri_core::types::Space;
use gpui::{
    div, prelude::*, uniform_list, App, Context, Entity, SharedString, Subscription,
    UniformListScrollHandle, Window,
};
use gpui_component::input::{Escape, Input, InputEvent, InputState, MoveDown, MoveUp};
use gpui_component::WindowExt;
use serde::Deserialize;
use serde_json::{json, Value};
use std::ops::Range;

const ADJECTIVES: [&str; 16] = [
    "amber", "brisk", "calm", "deft", "eager", "fleet", "gentle", "keen", "lucid", "nimble",
    "plucky", "quiet", "rapid", "sunny", "tidy", "vivid",
];
const NOUNS: [&str; 16] = [
    "otter", "falcon", "maple", "comet", "harbor", "lynx", "meadow", "pebble", "ridge", "sparrow",
    "tundra", "willow", "yarrow", "ember", "glacier", "heron",
];

/// A readable name such as `calm-otter`.
fn random_name(seed: u64) -> String {
    let mixed = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32;
    format!(
        "{}-{}",
        ADJECTIVES[(mixed % 16) as usize],
        NOUNS[(mixed / 16 % 16) as usize]
    )
}

/// What the workspace channels answer.
#[derive(Deserialize)]
struct Outcome {
    ok: bool,
    value: Option<Value>,
    error: Option<String>,
}

fn outcome(
    answer: Result<Result<Value, impl std::fmt::Debug>, impl std::fmt::Display>,
) -> Result<Value, String> {
    let value = match answer {
        Ok(Ok(value)) => value,
        Ok(Err(e)) => return Err(format!("{e:?}")),
        Err(e) => return Err(e.to_string()),
    };
    let out: Outcome = serde_json::from_value(value).map_err(|e| e.to_string())?;
    if out.ok {
        Ok(out.value.unwrap_or_default())
    } else {
        Err(out.error.unwrap_or_default())
    }
}

/// Brings the first tab of a workspace that was just made to the front.
fn show_space(store: &Entity<Store>, space: Value, window: &mut Window, cx: &mut App) {
    let Ok(space) = serde_json::from_value::<Space>(space) else {
        return;
    };
    store.update(cx, |store, cx| match space.session_ids.first() {
        Some(id) => store.show_when_it_arrives(id.clone(), window, cx),
        None => store.open_terminal(Some(space.path.path().to_string()), window, cx),
    });
}

/// Asks for the branch of a new worktree; a random name is filled in, so Enter takes it.
pub struct NewWorktree {
    store: Entity<Store>,
    space: String,
    branch: Entity<InputState>,
    error: Option<SharedString>,
    busy: bool,
    _enter: Subscription,
}

pub fn new_worktree(
    store: Entity<Store>,
    space: String,
    name: &str,
    window: &mut Window,
    cx: &mut App,
) {
    let title = tf(cx, "spaces.newWorktreeTitle", &[("name", name)]);
    let view = cx.new(|cx| {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as u64);
        let branch = cx.new(|cx| {
            let mut state = InputState::new(window, cx);
            state.set_value(random_name(seed), window, cx);
            state
        });
        let enter = cx.subscribe_in(
            &branch,
            window,
            |this: &mut NewWorktree, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.create(window, cx);
                }
            },
        );
        NewWorktree {
            store,
            space,
            branch,
            error: None,
            busy: false,
            _enter: enter,
        }
    });
    let input = view.read(cx).branch.clone();
    window.open_dialog(cx, move |dialog, _, _| {
        dialog
            .title(title.clone())
            .w(gpui::px(440.0))
            .child(view.clone())
    });
    input.update(cx, |state, cx| state.focus(window, cx));
}

impl NewWorktree {
    fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let branch = self.branch.read(cx).value().trim().to_string();
        if branch.is_empty() || self.busy {
            return;
        }
        self.busy = true;
        let asked = self.store.read(cx).backend.call(
            "spaces:create",
            json!({ "fromSpaceId": self.space, "branch": branch }),
        );
        cx.spawn_in(window, async move |this, cx| {
            let answer = outcome(asked.await);
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match answer {
                    Ok(space) => {
                        window.close_dialog(cx);
                        show_space(&this.store, space, window, cx);
                    }
                    Err(e) => this.error = Some(e.into()),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for NewWorktree {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        div()
            .flex()
            .flex_col()
            .gap(sz(10.0))
            .child(Input::new(&self.branch).aria_label(t(cx, "spaces.branchName")))
            .child(
                div()
                    .text_size(sz(12.0))
                    .text_color(p.muted)
                    .child(t(cx, "spaces.branchHint")),
            )
            .children(
                self.error
                    .clone()
                    .map(|e| div().text_size(sz(12.0)).text_color(p.danger).child(e)),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(sz(8.0))
                    .child(
                        super::components::button(
                            "worktree-cancel",
                            t(cx, "spaces.cancel"),
                            super::components::Kind::Ghost,
                            cx,
                        )
                        .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        super::components::button(
                            "worktree-create",
                            t(cx, "spaces.create"),
                            super::components::Kind::Primary,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, window, cx| this.create(window, cx))),
                    ),
            )
    }
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Checkout {
    path: String,
    branch: Option<String>,
    #[serde(default)]
    is_main: bool,
    #[serde(default)]
    open: bool,
}

/// Every checkout of a repository: filter by typing, move with the arrows, Enter opens.
pub struct OpenWorktree {
    store: Entity<Store>,
    space: String,
    filter: Entity<InputState>,
    items: Option<Vec<Checkout>>,
    cursor: usize,
    error: Option<SharedString>,
    scroll: UniformListScrollHandle,
    _changes: Subscription,
}

pub fn open_worktree(
    store: Entity<Store>,
    space: String,
    name: &str,
    window: &mut Window,
    cx: &mut App,
) {
    let title = tf(cx, "spaces.openWorktreeTitle", &[("name", name)]);
    let asked = store
        .read(cx)
        .backend
        .call("spaces:checkouts", json!({ "id": space }));
    let view = cx.new(|cx| {
        let filter =
            cx.new(|cx| InputState::new(window, cx).placeholder(t(cx, "spaces.filterWorktrees")));
        let changes = cx.subscribe_in(
            &filter,
            window,
            |this: &mut OpenWorktree, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.cursor = 0;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => this.choose(this.cursor, window, cx),
                _ => {}
            },
        );
        cx.spawn(async move |this, cx| {
            let answer = outcome(asked.await);
            let _ = this.update(cx, |this: &mut OpenWorktree, cx| {
                match answer.and_then(|v| {
                    serde_json::from_value::<Vec<Checkout>>(v).map_err(|e| e.to_string())
                }) {
                    Ok(items) => this.items = Some(items),
                    Err(e) => this.error = Some(e.into()),
                }
                cx.notify();
            });
        })
        .detach();
        OpenWorktree {
            store,
            space,
            filter,
            items: None,
            cursor: 0,
            error: None,
            scroll: UniformListScrollHandle::new(),
            _changes: changes,
        }
    });
    let input = view.read(cx).filter.clone();
    window.open_dialog(cx, move |dialog, _, _| {
        dialog
            .title(title.clone())
            .w(gpui::px(600.0))
            .child(view.clone())
    });
    input.update(cx, |state, cx| state.focus(window, cx));
}

impl OpenWorktree {
    fn shown(&self, cx: &App) -> Vec<Checkout> {
        let query = self.filter.read(cx).value().trim().to_lowercase();
        self.items
            .iter()
            .flatten()
            .filter(|c| {
                let text = format!("{} {}", c.branch.as_deref().unwrap_or(""), c.path);
                text.to_lowercase().contains(&query)
            })
            .cloned()
            .collect()
    }

    fn step(&mut self, step: isize, cx: &mut Context<Self>) {
        let last = self.shown(cx).len().saturating_sub(1);
        self.cursor = self.cursor.saturating_add_signed(step).min(last);
        self.scroll
            .scroll_to_item(self.cursor, gpui::ScrollStrategy::Nearest);
        cx.notify();
    }

    fn choose(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chosen) = self.shown(cx).get(ix).cloned() else {
            return;
        };
        let asked = self.store.read(cx).backend.call(
            "spaces:openCheckout",
            json!({ "id": self.space, "path": chosen.path }),
        );
        cx.spawn_in(window, async move |this, cx| {
            let answer = outcome(asked.await);
            let _ = this.update_in(cx, |this, window, cx| match answer {
                Ok(space) => {
                    window.close_dialog(cx);
                    show_space(&this.store, space, window, cx);
                }
                Err(e) => {
                    this.error = Some(e.into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn rows(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let p = palette(cx);
        let shown = self.shown(cx);
        range
            .filter_map(|ix| {
                let c = shown.get(ix)?;
                let branch = c
                    .branch
                    .clone()
                    .map_or_else(|| t(cx, "spaces.detached"), SharedString::from);
                let small = |text: SharedString| {
                    div()
                        .flex_none()
                        .text_size(sz(11.5))
                        .text_color(p.muted)
                        .child(text)
                };
                Some(
                    div()
                        .id(("checkout", ix))
                        .h(sz(46.0))
                        .w_full()
                        .px(sz(10.0))
                        .flex()
                        .flex_col()
                        .justify_center()
                        .rounded(sz(theme::RADIUS_SM))
                        .cursor_pointer()
                        .when(ix == self.cursor, |s| s.bg(p.hover))
                        .hover(|s| s.bg(p.hover))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(sz(8.0))
                                .child(div().flex_1().min_w_0().truncate().child(branch))
                                .when(c.is_main, |s| s.child(small(t(cx, "spaces.mainCheckout"))))
                                .child(small(t(
                                    cx,
                                    if c.open {
                                        "spaces.opened"
                                    } else {
                                        "spaces.openWord"
                                    },
                                ))),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(sz(11.5))
                                .text_color(p.muted)
                                .child(SharedString::from(c.path.clone())),
                        )
                        .on_click(
                            cx.listener(move |this, _, window, cx| this.choose(ix, window, cx)),
                        )
                        .into_any_element(),
                )
            })
            .collect()
    }
}

impl Render for OpenWorktree {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let count = self.shown(cx).len();
        let total = self.items.as_ref().map_or(0, Vec::len);
        let note = |text: SharedString| div().text_size(sz(12.0)).text_color(p.muted).child(text);
        div()
            .flex()
            .flex_col()
            .gap(sz(8.0))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                cx.stop_propagation();
                this.step(-1, cx);
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                cx.stop_propagation();
                this.step(1, cx);
            }))
            .capture_action(cx.listener(|_, _: &Escape, window, cx| {
                cx.stop_propagation();
                window.close_dialog(cx);
            }))
            .child(note(tf(
                cx,
                "spaces.checkouts",
                &[("n", &total.to_string())],
            )))
            .child(Input::new(&self.filter).aria_label(t(cx, "spaces.filterWorktrees")))
            .children(
                self.error
                    .clone()
                    .map(|e| div().text_size(sz(12.0)).text_color(p.danger).child(e)),
            )
            .map(|s| {
                if self.items.is_some() && count == 0 {
                    s.child(note(t(cx, "spaces.noCheckouts")))
                } else {
                    s.child(
                        uniform_list(
                            "checkouts",
                            count,
                            cx.processor(|this, range, _, cx| this.rows(range, cx)),
                        )
                        .track_scroll(&self.scroll)
                        .h(sz(276.0)),
                    )
                }
            })
            .child(note(t(cx, "spaces.openWorktreeKeys")))
    }
}

/// "Merge" on a worktree: its agent (one is started when none runs) commits, merges and removes the worktree.
pub fn merge(store: Entity<Store>, space: String, window: &mut Window, cx: &mut App) {
    let asked = store
        .read(cx)
        .backend
        .call("spaces:requestMerge", json!({ "id": space }));
    window
        .spawn(cx, async move |cx| {
            let answer = outcome(asked.await);
            let _ = cx.update(|window, cx| {
                let text = match answer {
                    Ok(v) if v["merged"] == true => t(cx, "spaces.merged"),
                    Ok(v) => {
                        store.update(cx, |store, cx| store.show_agent_of(&space, window, cx));
                        if v["opened"] == true {
                            return;
                        }
                        t(cx, "spaces.mergeQueued")
                    }
                    Err(e) => tf(cx, "spaces.failed", &[("error", &e)]),
                };
                super::notify::toast(text, None, window, cx);
            });
        })
        .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_two_words_and_vary_with_the_seed() {
        let names: std::collections::HashSet<String> = (1..50).map(random_name).collect();
        assert!(names.len() > 30);
        assert!(names.iter().all(|n| n.split('-').count() == 2));
    }
}
