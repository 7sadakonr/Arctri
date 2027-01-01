//! The agents: what was found, Arctri's commands in them, how their status arrives, where their program is, and
//! the checks a teammate's task must pass.
use super::controls::{self, FieldKind};
use super::Settings;
use crate::i18n::{t, tf};
use crate::platform::{detect_agents, install_guide, system, Agent, AgentEnv};
use crate::ui::components::{agent_logo, Kind};
use crate::ui::theme::{self, palette, sz};
use arctri_core::types::{env_setting_key, EnvRef};
use gpui::{div, prelude::*, AnyElement, Context, SharedString, Window};
use gpui_component::input::Input;
use serde_json::{json, Value};
use std::time::Duration;

fn env_name(env: &EnvRef) -> String {
    match env {
        EnvRef::Windows => "Windows".into(),
        EnvRef::Wsl { distro } => distro.clone(),
        EnvRef::Local => "".into(),
    }
}

impl Settings {
    /// Asks the core what only the dialog shows.
    pub(super) fn load_agents(&mut self, cx: &mut Context<Self>) {
        self.ask_skills("status", cx);
        self.ask_hooks("status", cx);
    }

    pub(super) fn detect_later(&mut self, cx: &mut Context<Self>) {
        let store = self.store.clone();
        cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            cx.update(|cx| detect_agents(&store, true, cx));
        })
        .detach();
    }

    fn ask_skills(&mut self, action: &'static str, cx: &mut Context<Self>) {
        let answer = self
            .store
            .read(cx)
            .backend
            .call("agents:agentSkills", json!({ "action": action }));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(value)) = answer.await else {
                return;
            };
            let _ = this.update(cx, |view, cx| {
                view.skills = value;
                cx.notify();
            });
        })
        .detach();
    }

    /// The optional hooks of Antigravity, on this machine (not for Windows programs).
    fn ask_hooks(&mut self, action: &'static str, cx: &mut Context<Self>) {
        if cfg!(windows) {
            return;
        }
        let answer = self.store.read(cx).backend.call(
            "agents:antigravityHooks",
            json!({ "env": { "kind": "local" }, "action": action }),
        );
        cx.spawn(async move |this, cx| {
            let Ok(Ok(value)) = answer.await else {
                return;
            };
            let _ = this.update(cx, |view, cx| {
                view.hooks = value;
                cx.notify();
            });
        })
        .detach();
    }

    fn line(label: SharedString, value: impl IntoElement, cx: &Context<Self>) -> gpui::Div {
        let p = palette(cx);
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(sz(10.0))
            .min_h(sz(30.0))
            .child(
                div()
                    .w(sz(130.0))
                    .flex_none()
                    .text_size(sz(11.5))
                    .text_color(p.muted)
                    .child(label),
            )
            .child(value)
    }

    fn agent_card(
        &mut self,
        index: usize,
        agent: &Agent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let p = palette(cx);
        let adapter = agent.adapter_id.clone();
        let found: Vec<&AgentEnv> = agent
            .environments
            .iter()
            .filter(|e| e.installation.is_some())
            .collect();
        let status = div()
            .flex()
            .items_center()
            .gap(sz(6.0))
            .text_size(sz(11.5))
            .text_color(if found.is_empty() { p.muted } else { p.ok })
            .child(div().size(sz(6.0)).rounded_full().bg(if found.is_empty() {
                p.subtle
            } else {
                p.ok
            }))
            .child(t(
                cx,
                if found.is_empty() {
                    "launcher.agentMissing"
                } else {
                    "system.ready"
                },
            ));
        let mut card = div()
            .flex()
            .flex_col()
            .gap(sz(4.0))
            .p(sz(14.0))
            .rounded(sz(theme::RADIUS_LG))
            .bg(p.surface)
            .border_1()
            .border_color(p.border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(sz(8.0))
                            .font_family(theme::FONT_MEDIUM)
                            .child(agent_logo(&adapter, 14.0, cx))
                            .child(agent.display_name.clone()),
                    )
                    .child(status),
            );
        if found.is_empty() {
            let guide = install_guide(&adapter);
            card = card.child(
                div().flex().child(
                    controls::action(
                        ("agent-guide", index),
                        t(cx, "launcher.installHelp"),
                        Kind::Secondary,
                        cx,
                    )
                    .on_click(move |_, _, cx| cx.open_url(guide)),
                ),
            );
        }

        // Arctri's commands (/arctri:spawn, …) as this agent has them
        let which = match adapter.as_str() {
            "claude-code" => "claude",
            other => other,
        };
        let state = self.skills[which].as_str().unwrap_or("");
        let commands: SharedString = if state.is_empty() {
            t(cx, "env.checking")
        } else {
            t(cx, &format!("settings.agentSkills.state.{state}"))
        };
        card = card.child(Self::line(
            t(cx, "system.agent.commands"),
            div().text_size(sz(12.0)).child(commands),
            cx,
        ));

        // how Arctri learns what the agent is doing
        let hooks: AnyElement = match adapter.as_str() {
            "antigravity" if self.hooks["available"] == true => {
                let on = self.hooks["enabled"] == true;
                let outdated = on && self.hooks["outdated"] == true;
                let label = if outdated {
                    "settings.antigravityHooksUpdate"
                } else if on {
                    "settings.antigravityHooksDisable"
                } else {
                    "settings.antigravityHooksEnable"
                };
                let next = if on && !outdated { "disable" } else { "enable" };
                div()
                    .flex()
                    .items_center()
                    .gap(sz(8.0))
                    .text_size(sz(12.0))
                    .child(t(
                        cx,
                        if on {
                            "system.hooks.on"
                        } else {
                            "system.hooks.basic"
                        },
                    ))
                    .child(
                        controls::action(("agy-hooks", index), t(cx, label), Kind::Secondary, cx)
                            .on_click(cx.listener(move |view, _, _, cx| view.ask_hooks(next, cx))),
                    )
                    .into_any_element()
            }
            _ => div()
                .flex_1()
                .min_w(sz(180.0))
                .text_size(sz(12.0))
                .child(t(cx, &format!("system.hooks.{adapter}")))
                .into_any_element(),
        };
        card = card.child(Self::line(t(cx, "system.agent.hooks"), hooks, cx));

        let paths = self.store.read(cx).prefs.agent_paths.clone();
        for e in agent.environments.iter().filter(|e| !e.stopped) {
            let key = format!("{adapter}:{}", env_setting_key(&e.env));
            let id = format!("path:{key}");
            let value = paths.get(&key).cloned().unwrap_or_default();
            let resolved = e
                .installation
                .as_ref()
                .map(|i| i.resolved_path.clone())
                .unwrap_or_default();
            let placeholder = if resolved.is_empty() {
                t(cx, "system.path.search").to_string()
            } else {
                resolved.clone()
            };
            let input = self.field(&id, FieldKind::Path(key), &value, &placeholder, window, cx);
            let name = env_name(&e.env);
            let label = if name.is_empty() {
                t(cx, "system.agent.path")
            } else {
                tf(cx, "system.agent.pathIn", &[("env", &name)])
            };
            let field = div()
                .flex_1()
                .min_w(sz(200.0))
                .h(sz(30.0))
                .flex()
                .items_center()
                .px(sz(4.0))
                .rounded(sz(theme::RADIUS_SM))
                .bg(p.panel)
                .border_1()
                .border_color(p.border_strong)
                .font_family(theme::FONT_MONO)
                .text_size(sz(11.5))
                .child(Input::new(&input).appearance(false));
            card = card.child(Self::line(label, field, cx));
            let version = e.installation.as_ref().and_then(|i| i.version.clone());
            let note = self
                .error(&id, cx)
                .map(|text| (text, p.danger))
                .or_else(|| {
                    if !value.is_empty() && resolved != value {
                        Some((t(cx, "system.path.notThere"), p.danger))
                    } else {
                        version
                            .map(|v| (tf(cx, "system.agent.version", &[("version", &v)]), p.muted))
                    }
                });
            if let Some((text, color)) = note {
                card = card.child(
                    div()
                        .pl(sz(140.0))
                        .text_size(sz(11.0))
                        .text_color(color)
                        .child(text),
                );
            }
        }
        card
    }

    pub(super) fn agent_cards(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        let auto = self.store.read(cx).prefs.claude_plugin_auto;
        let agents = system(cx).agents.clone();
        let detecting = system(cx).detecting;
        let mut out = div().flex().flex_col().gap(sz(10.0)).child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(sz(10.0))
                .child(
                    controls::toggle("claudePluginAuto", auto, cx).on_click(cx.listener(
                        move |view, _, _, cx| {
                            view.save(json!({ "claudePluginAuto": !auto }), cx);
                            view.skills = Value::Null;
                            view.ask_skills(if auto { "disable" } else { "enable" }, cx);
                        },
                    )),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(sz(160.0))
                        .text_size(sz(12.0))
                        .child(t(cx, "system.agent.install")),
                )
                .child(
                    controls::action(
                        "rescan",
                        t(
                            cx,
                            if detecting {
                                "env.checking"
                            } else {
                                "launcher.rescan"
                            },
                        ),
                        Kind::Secondary,
                        cx,
                    )
                    .on_click(cx.listener(|view, _, _, cx| {
                        detect_agents(&view.store, true, cx);
                        view.load_agents(cx);
                    })),
                ),
        );
        if self.skills["changed"] == false {
            out = out.child(
                div()
                    .text_size(sz(11.5))
                    .text_color(p.danger)
                    .child(t(cx, "settings.agentSkillsFailed")),
            );
        }
        if agents.is_empty() {
            out = out.child(div().text_color(p.muted).child(t(cx, "env.checking")));
        }
        for (i, agent) in agents.iter().enumerate() {
            let card = self.agent_card(i, agent, window, cx);
            out = out.child(card);
        }
        out.into_any_element()
    }

    /// The check of the project in front, and the ones set for other folders.
    pub(super) fn task_gates(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let store = self.store.read(cx);
        let gates = store.prefs.task_gates.clone();
        let current = store
            .active_tab()
            .and_then(|t| t.info.cwd.as_ref())
            .map(|c| c.path().to_string());
        let mut folders: Vec<String> = gates.keys().cloned().collect();
        folders.sort();
        if let Some(current) = current {
            if !folders.contains(&current) {
                folders.insert(0, current);
            }
        }
        let mut out = div().flex().flex_col().gap(sz(8.0));
        if folders.is_empty() {
            out = out.child(
                div()
                    .text_size(sz(11.5))
                    .text_color(p.muted)
                    .child(t(cx, "system.gate.openFirst")),
            );
        }
        for folder in folders {
            let value = gates.get(&folder).cloned().unwrap_or_default();
            let input = self.field(
                &format!("gate:{folder}"),
                FieldKind::Gate(folder.clone()),
                &value,
                "npm test",
                window,
                cx,
            );
            out = out.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(sz(4.0))
                    .child(
                        div()
                            .truncate()
                            .text_size(sz(11.5))
                            .text_color(p.muted)
                            .child(folder),
                    )
                    .child(
                        div()
                            .h(sz(30.0))
                            .flex()
                            .items_center()
                            .px(sz(4.0))
                            .rounded(sz(theme::RADIUS_SM))
                            .bg(p.surface)
                            .border_1()
                            .border_color(p.border_strong)
                            .font_family(theme::FONT_MONO)
                            .text_size(sz(12.0))
                            .child(Input::new(&input).appearance(false)),
                    ),
            );
        }
        out.into_any_element()
    }
}
