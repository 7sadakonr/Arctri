//! The controls of the Settings dialog. All are tab stops with a visible focus ring; Enter or Space presses them.
use super::{schema, Settings};
use crate::i18n::{t, tf};
use crate::store::Prefs;
use crate::terminal::theme as terminal;
use crate::ui::components::{button, icon, switch, Kind};
use crate::ui::theme::{self, palette, sz};
use gpui::{
    div, prelude::*, px, rgb, AnyElement, App, Context, ElementId, Entity, SharedString, Stateful,
    Subscription, Window,
};
use gpui_component::input::{Input, InputEvent, InputState};
use serde_json::{json, Value};
use std::time::Duration;

pub fn action(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    kind: Kind,
    cx: &App,
) -> Stateful<gpui::Div> {
    let p = palette(cx);
    button(id, label, kind, cx)
        .tab_index(0)
        .border_1()
        .when(kind != Kind::Secondary, |s| {
            s.border_color(gpui::transparent_black())
        })
        .focus_visible(|s| s.border_color(p.fg))
}

pub fn toggle(id: &'static str, on: bool, cx: &App) -> Stateful<gpui::Div> {
    let p = palette(cx);
    switch(id, on, cx)
        .tab_index(0)
        .border_1()
        .border_color(gpui::transparent_black())
        .focus_visible(|s| s.border_color(p.fg))
}

/// The frame of a row of choices.
pub fn group(cx: &App) -> gpui::Div {
    let p = palette(cx);
    div()
        .flex()
        .flex_wrap()
        .justify_end()
        .max_w(sz(420.0))
        .gap(sz(2.0))
        .p(sz(2.0))
        .rounded(sz(theme::RADIUS_MD))
        .bg(p.surface)
}

/// One choice of a group. Add its content and `.on_click`.
pub fn segment(id: impl Into<ElementId>, on: bool, cx: &App) -> Stateful<gpui::Div> {
    let p = palette(cx);
    div()
        .id(id)
        .tab_index(0)
        .h(sz(28.0))
        .px(sz(11.0))
        .flex()
        .items_center()
        .justify_center()
        .gap(sz(7.0))
        .rounded(sz(theme::RADIUS_SM))
        .border_1()
        .border_color(gpui::transparent_black())
        .cursor_pointer()
        .text_size(sz(12.0))
        .map(|s| {
            if on {
                s.bg(p.accent).text_color(p.accent_fg)
            } else {
                s.text_color(p.muted).hover(|s| s.bg(p.hover))
            }
        })
        .focus_visible(|s| s.border_color(if on { p.muted } else { p.fg }))
}

/// A text field and what it saves.
pub struct Field {
    pub input: Entity<InputState>,
    /// The string key saying why the text is refused.
    pub error: Option<&'static str>,
    /// Bounds named in the error.
    bounds: (u32, u32),
    /// Text typed and not saved yet.
    dirty: bool,
    generation: u64,
    _events: Subscription,
}

/// What a field holds, by its id.
#[derive(Clone)]
pub enum FieldKind {
    Number {
        min: u32,
        max: u32,
    },
    /// The program path of an agent, under this key of `agentPaths`.
    Path(String),
    /// The check of the project in this folder.
    Gate(String),
}

impl Settings {
    /// The field `id`, made on first use, showing `value` unless the person is writing in it.
    pub(super) fn field(
        &mut self,
        id: &str,
        kind: FieldKind,
        value: &str,
        placeholder: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if !self.fields.contains_key(id) {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder.to_string())
                    .default_value(value.to_string())
            });
            let key = id.to_string();
            let what = kind.clone();
            let events = cx.subscribe(&input, move |view: &mut Self, _, event, cx| match event {
                InputEvent::Change => view.typed(&key, what.clone(), cx),
                InputEvent::PressEnter { .. } | InputEvent::Blur => {
                    view.commit(&key, what.clone(), cx)
                }
                _ => {}
            });
            let bounds = match kind {
                FieldKind::Number { min, max } => (min, max),
                _ => (0, 0),
            };
            let field = Field {
                input,
                error: None,
                bounds,
                dirty: false,
                generation: 0,
                _events: events,
            };
            self.fields.insert(id.to_string(), field);
        }
        let field = &self.fields[id];
        let input = field.input.clone();
        let focused = gpui::Focusable::focus_handle(input.read(cx), cx).is_focused(window);
        if !focused && !field.dirty && input.read(cx).value().as_ref() != value {
            let value = value.to_string();
            input.update(cx, |input, cx| input.set_value(value, window, cx));
        }
        input
    }

    /// Says at once what is wrong, and saves once the typing has paused.
    fn typed(&mut self, id: &str, kind: FieldKind, cx: &mut Context<Self>) {
        let Some(field) = self.fields.get_mut(id) else {
            return;
        };
        let text = field.input.read(cx).value();
        field.error = match &kind {
            FieldKind::Number { min, max } => schema::check_number(&text, *min, *max).err(),
            FieldKind::Path(_) => schema::check_path(&text).err(),
            FieldKind::Gate(_) => None,
        };
        field.dirty = true;
        field.generation += 1;
        let generation = field.generation;
        cx.notify();
        let id = id.to_string();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(900))
                .await;
            let _ = this.update(cx, |view, cx| {
                if view
                    .fields
                    .get(&id)
                    .is_some_and(|f| f.generation == generation)
                {
                    view.commit(&id, kind, cx);
                }
            });
        })
        .detach();
    }

    fn commit(&mut self, id: &str, kind: FieldKind, cx: &mut Context<Self>) {
        let Some(field) = self.fields.get_mut(id) else {
            return;
        };
        if !field.dirty || field.error.is_some() {
            return;
        }
        field.dirty = false;
        let text = field.input.read(cx).value().trim().to_string();
        let prefs = &self.store.read(cx).prefs;
        match kind {
            FieldKind::Number { min, max } => {
                if let Ok(value) = schema::check_number(&text, min, max) {
                    self.save(json!({ id: value }), cx);
                }
            }
            FieldKind::Path(key) => {
                let mut paths = prefs.agent_paths.clone();
                if paths.get(&key).map_or("", String::as_str) == text {
                    return;
                }
                if text.is_empty() {
                    paths.remove(&key);
                } else {
                    paths.insert(key, text);
                }
                self.save(json!({ "agentPaths": paths }), cx);
                // the core reads the new path once it is stored: the calls run in order of asking
                self.detect_later(cx);
            }
            FieldKind::Gate(folder) => {
                let mut gates = prefs.task_gates.clone();
                if gates.get(&folder).map_or("", String::as_str) == text {
                    return;
                }
                if text.is_empty() {
                    gates.remove(&folder);
                } else {
                    gates.insert(folder, text);
                }
                self.save(json!({ "taskGates": gates }), cx);
            }
        }
    }

    /// Saves what is still only typed, as the dialog closes.
    pub(super) fn commit_all(&mut self, cx: &mut Context<Self>) {
        let numbers: Vec<(String, (u32, u32))> = self
            .fields
            .iter()
            .filter(|(_, f)| f.dirty)
            .map(|(id, f)| (id.clone(), f.bounds))
            .collect();
        for (id, (min, max)) in numbers {
            let kind = if let Some(key) = id.strip_prefix("path:") {
                FieldKind::Path(key.to_string())
            } else if let Some(folder) = id.strip_prefix("gate:") {
                FieldKind::Gate(folder.to_string())
            } else {
                FieldKind::Number { min, max }
            };
            self.commit(&id, kind, cx);
        }
    }

    pub(super) fn error(&self, id: &str, cx: &App) -> Option<SharedString> {
        let field = self.fields.get(id)?;
        let key = field.error?;
        let (min, max) = field.bounds;
        Some(tf(
            cx,
            key,
            &[("min", &min.to_string()), ("max", &max.to_string())],
        ))
    }

    /// Choices side by side; the chosen one is filled.
    pub(super) fn segments(
        &self,
        id: &'static str,
        items: Vec<(String, SharedString, bool)>,
        patch: impl Fn(&str) -> Value + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut row = group(cx);
        for (i, (value, label, on)) in items.into_iter().enumerate() {
            let patch = patch.clone();
            row = row.child(
                segment((id, i), on, cx)
                    .child(label)
                    .on_click(cx.listener(move |view, _, _, cx| view.save(patch(&value), cx))),
            );
        }
        row.into_any_element()
    }

    /// Less, the number (which can be typed), more.
    pub(super) fn stepper(
        &mut self,
        id: &'static str,
        value: u32,
        (min, max, step): (u32, u32, u32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        let input = self.field(
            id,
            FieldKind::Number { min, max },
            &value.to_string(),
            "",
            window,
            cx,
        );
        let invalid = self.fields[id].error.is_some();
        let button =
            |suffix: &str, name: &str, next: u32, enabled: bool, cx: &mut Context<Self>| {
                div()
                    .id(SharedString::from(format!("{id}-{suffix}")))
                    .tab_index(0)
                    .size(sz(28.0))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .rounded(sz(theme::RADIUS_SM))
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .focus_visible(|s| s.border_color(p.fg))
                    .child(icon(name, 13.0, if enabled { p.fg } else { p.subtle }))
                    .when(enabled, |s| s.cursor_pointer().hover(|s| s.bg(p.hover)))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if let Some(field) = view.fields.get_mut(id) {
                            field.error = None;
                            field.dirty = false;
                        }
                        view.save(json!({ id: next }), cx);
                    }))
            };
        let less = value.saturating_sub(step).max(min);
        let more = value.saturating_add(step).min(max);
        div()
            .flex()
            .items_center()
            .gap(sz(2.0))
            .p(sz(2.0))
            .rounded(sz(theme::RADIUS_MD))
            .bg(p.surface)
            .border_1()
            .border_color(if invalid {
                p.danger
            } else {
                gpui::transparent_black()
            })
            .child(button("less", "minus", less, value > min, cx))
            .child(
                div()
                    .w(sz(82.0))
                    .font_family(theme::FONT_MONO)
                    .text_size(sz(12.0))
                    .child(Input::new(&input).appearance(false)),
            )
            .child(button("more", "plus", more, value < max, cx))
            .into_any_element()
    }
}

/// The terminal as the settings draw it, in its own colours.
pub fn preview(prefs: &Prefs, cx: &App) -> AnyElement {
    let p = palette(cx);
    let size = prefs.font_size as f32;
    let dark = p.bg.l < 0.5;
    let colors = terminal::TermTheme::new(dark, p.panel);
    let fg = rgb(colors.fg);
    let green = rgb(colors.indexed(2));
    let blue = rgb(colors.indexed(4));
    let cell = px(size * 0.6);
    let cursor = div().flex_none().bg(rgb(colors.cursor));
    let cursor = match prefs.cursor_style.as_str() {
        "block" => cursor.w(cell).h(px(size * 1.25)),
        "underline" => cursor.w(cell).h(px(2.0)).mt(px(size * 1.1)),
        _ => cursor.w(px(2.0)).h(px(size * 1.25)),
    };
    let line = || div().flex().items_center().h(px(size * 1.45));
    div()
        .flex()
        .flex_col()
        .overflow_hidden()
        .p(sz(14.0))
        .rounded(sz(theme::RADIUS_MD))
        .bg(rgb(colors.bg))
        .border_1()
        .border_color(p.border_strong)
        .font(crate::fonts::terminal_font())
        .text_size(px(size))
        .text_color(fg)
        .child(
            line()
                .child(div().text_color(blue).child("~/project "))
                .child(div().child("git status")),
        )
        .child(line().text_color(green).child(t(cx, "system.preview.line")))
        .child(
            line()
                .child(div().text_color(blue).child("~/project "))
                .child(div().child("npm test "))
                .child(cursor),
        )
        .into_any_element()
}
