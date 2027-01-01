//! What the person is told when an agent needs them (`features/attention/notify.ts`): toasts, system notifications,
//! the app's sounds and the count on the Dock icon.
use crate::i18n::t;
use crate::platform::sound::{self, Alert};
use crate::platform::{commands, dock};
use crate::store::{CoreEvent, Store};
use crate::terminal::attachments::meta;
use gpui::{App, AppContext, Context, Entity, SharedString, SystemNotification, Window};
use gpui_component::notification::Notification;
use gpui_component::WindowExt;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};

/// Shows `text`; a click shows the terminal of `session`.
pub fn toast(
    text: impl Into<SharedString>,
    session: Option<(Entity<Store>, String)>,
    window: &mut Window,
    cx: &mut App,
) {
    let mut note = Notification::new().message(text.into());
    if let Some((store, id)) = session {
        note = note.on_click(move |_, window, cx| {
            store.update(cx, |store, cx| store.activate(&id, window, cx));
        });
    }
    window.push_notification(note, cx);
}

/// Which event of a status deserves to be announced (`src/shared/agents/notification.ts`): its name, so that it is
/// never announced twice, and its kind. Only news nobody has seen.
fn event_of(status: &Value) -> Option<(String, &'static str)> {
    if status["unread"] != true {
        return None;
    }
    let state = status["state"].as_str()?;
    let since = &status["since"];
    let kind = match state {
        "needs-approval" => "needs-approval",
        "waiting" => "waiting",
        "finished" => "finished",
        "exited" if status["detail"]["exitCode"].as_i64().unwrap_or(0) != 0 => {
            return Some((format!("error@{since}"), "error"))
        }
        "unknown" if status["source"] == "terminal-signal" => {
            return Some((format!("hint@{}", status["timestamp"]), "hint"))
        }
        _ => return None,
    };
    let member = &status["member"];
    let key = if member.is_object() {
        format!("member:{}@{}", member["id"], member["askedAt"])
    } else {
        format!("{kind}@{since}")
    };
    Some((key, kind))
}

/// The events already announced, per tab.
#[derive(Default)]
struct Ledger(HashMap<String, VecDeque<String>>);

impl Ledger {
    /// True the first time this event is seen for the tab.
    fn claim(&mut self, session: &str, key: &str) -> bool {
        let seen = self.0.entry(session.to_string()).or_default();
        if seen.iter().any(|k| k == key) {
            return false;
        }
        if seen.len() >= 20 {
            seen.pop_front();
        }
        seen.push_back(key.to_string());
        true
    }
}

/// What has something to tell the person, and where they are told.
struct Attention {
    store: Entity<Store>,
    ledger: Ledger,
    badge: usize,
}

impl Attention {
    fn told(&mut self, event: &CoreEvent, window: &mut Window, cx: &mut Context<Self>) {
        let p = &event.payload;
        match event.channel.as_str() {
            "agentStatus:changed" => {
                let (Some(id), status) = (p["id"].as_str(), &p["status"]) else {
                    return;
                };
                let Some((key, kind)) = event_of(status) else {
                    return;
                };
                if !self.ledger.claim(id, &key) {
                    return;
                }
                let store = self.store.read(cx);
                let tab = store.tabs.iter().find(|t| t.info.id == id);
                // a teammate that asks is named
                let name = status["member"]["name"]
                    .as_str()
                    .map(str::to_string)
                    .or_else(|| {
                        let agent = tab?.info.agent_in_tab()?;
                        Some(meta(agent).name.to_string())
                    })
                    .unwrap_or_else(|| t(cx, "transcript.agent").to_string());
                let what = match kind {
                    "hint" => "agent.needsAttention".to_string(),
                    "error" => "agent.state.error".to_string(),
                    kind => format!("agent.state.{kind}"),
                };
                let body = tab
                    .and_then(|t| t.info.cwd.as_ref())
                    .and_then(|c| c.path().split(['/', '\\']).rfind(|s| !s.is_empty()))
                    .unwrap_or_default()
                    .to_string();
                let prefs = &store.prefs;
                let done = kind == "finished";
                if done && prefs.agent_sound_done {
                    sound::play(Alert::Done);
                } else if !done && prefs.agent_sound_attention {
                    sound::play(Alert::Attention);
                }
                let title = format!("{name}: {}", t(cx, &what));
                self.announce(id, &title, &body, window, cx);
            }
            // an agent asked, with the `notify` tool, to tell the person something
            "agent:notify" => {
                let (Some(id), Some(title)) = (p["sessionId"].as_str(), p["title"].as_str()) else {
                    return;
                };
                let body = p["body"].as_str().unwrap_or_default();
                let store = self.store.read(cx);
                if window.is_window_active() && store.active.as_deref() == Some(id) {
                    return;
                }
                if store.prefs.agent_sound_attention {
                    sound::play(Alert::Attention);
                }
                self.announce(id, title, body, window, cx);
            }
            "session:closed" => {
                if let Some(id) = p.as_str() {
                    self.ledger.0.remove(id);
                }
            }
            _ => {}
        }
    }

    /// The toast in the window and the notification of the system, each as the preferences say.
    fn announce(&self, id: &str, title: &str, body: &str, window: &mut Window, cx: &mut App) {
        let prefs = &self.store.read(cx).prefs;
        let (in_app, system) = (prefs.agent_toast, prefs.agent_notifications);
        if in_app {
            let text = if body.is_empty() {
                title.to_string()
            } else {
                format!("{title}\n{body}")
            };
            toast(text, Some((self.store.clone(), id.to_string())), window, cx);
        }
        if system {
            // does nothing outside an app bundle
            cx.show_system_notification(SystemNotification {
                tag: id.to_string().into(),
                title: title.to_string().into(),
                body: body.to_string().into(),
                actions: Vec::new(),
            });
        }
    }

    /// The number of tabs that want the person, on the Dock icon.
    fn count(&mut self, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let count = commands::attention_count(&commands::attention(store, cx));
        if count != self.badge {
            self.badge = count;
            dock::badge(count);
        }
    }
}

/// Announces what agents report, for as long as the window is there.
pub fn follow(store: Entity<Store>, window: &mut Window, cx: &mut App) {
    let attention = cx.new(|cx: &mut Context<Attention>| {
        cx.subscribe_in(&store, window, |this, _, event: &CoreEvent, window, cx| {
            this.told(event, window, cx);
        })
        .detach();
        cx.observe(&store, |this, _, cx| this.count(cx)).detach();
        // the core asks the server and marks things seen according to whether the window is in front
        cx.observe_window_activation(window, |this: &mut Attention, window, cx| {
            let focused = window.is_window_active();
            this.store
                .read(cx)
                .backend
                .send("shell:focus", json!({ "focused": focused }));
        })
        .detach();
        Attention {
            store: store.clone(),
            ledger: Ledger::default(),
            badge: 0,
        }
    });
    let target = store.clone();
    let handle = window.window_handle();
    // a click on a system notification shows its tab; the closure also keeps `attention` alive
    cx.on_system_notification_response(move |response, cx| {
        let _keep = &attention;
        let _ = handle.update(cx, |_, window, cx| {
            cx.activate(true);
            window.activate_window();
            target.update(cx, |store, cx| store.activate(&response.tag, window, cx));
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_unread_news_is_announced_and_only_once() {
        let asking = json!({ "unread": true, "state": "waiting", "since": 5 });
        let (key, kind) = event_of(&asking).unwrap();
        assert_eq!((key.as_str(), kind), ("waiting@5", "waiting"));
        assert_eq!(
            event_of(&json!({ "unread": false, "state": "waiting" })),
            None
        );
        assert_eq!(
            event_of(&json!({ "unread": true, "state": "working" })),
            None
        );
        let ended =
            json!({ "unread": true, "state": "exited", "since": 1, "detail": { "exitCode": 0 } });
        assert_eq!(event_of(&ended), None);
        let mut ledger = Ledger::default();
        assert!(ledger.claim("s", &key));
        assert!(!ledger.claim("s", &key));
        for i in 0..30 {
            ledger.claim("s", &i.to_string());
        }
        assert_eq!(ledger.0["s"].len(), 20);
    }

    use crate::platform::sound::PLAYED;
    use crate::platform::{dock, request, Request};
    use crate::store::Overlay;
    use crate::ui::click_tests::{click, tab, window};
    use gpui::{MouseButton, SystemNotificationResponse, TestAppContext};

    #[gpui::test]
    fn an_agent_that_needs_the_person_is_announced_and_counted(cx: &mut TestAppContext) {
        let (store, cx) = window(cx);
        // the test platform shows notifications only to an app with a name, as macOS only does to a bundle
        cx.update(|window, cx| {
            cx.set_app_identity("dev.arctri.test", "Arctri test");
            follow(store.clone(), window, cx);
        });
        tab(&store, "asks", cx);
        tab(&store, "other", cx);
        store.update(cx, |s, cx| {
            s.tabs[0].info.kind = arctri_core::types::SessionKind::Agent;
            s.tabs[0].info.agent_id = serde_json::from_value(json!("claude-code")).ok();
            cx.notify();
        });
        let asking = |since: i64, cx: &mut gpui::VisualTestContext| {
            store.update(cx, |_, cx| {
                let status = json!({ "sessionId": "asks", "state": "needs-approval", "unread": true,
                                     "since": since, "source": "hook", "confidence": "high" });
                cx.emit(CoreEvent {
                    channel: "agentStatus:changed".into(),
                    payload: json!({ "id": "asks", "status": status }),
                });
                cx.notify();
            });
            cx.run_until_parked();
        };
        asking(1, cx);
        let shown = cx.shown_system_notifications();
        assert_eq!(shown.len(), 1);
        assert!(
            shown[0].title.starts_with("Claude Code: "),
            "{}",
            shown[0].title
        );
        assert_eq!(shown[0].tag.as_ref(), "asks");
        assert_eq!(PLAYED.take(), [Alert::Attention]);
        assert_eq!(dock::SHOWN.get(), 1);
        // the same request again is not news
        asking(1, cx);
        assert_eq!(cx.shown_system_notifications().len(), 1);
        assert_eq!(PLAYED.take(), []);
        // a click on it goes to the tab
        assert_eq!(
            store.read_with(cx, |s, _| s.active.clone()).as_deref(),
            Some("other")
        );
        cx.simulate_system_notification_response(SystemNotificationResponse {
            tag: "asks".into(),
            action_id: None,
        });
        cx.run_until_parked();
        assert_eq!(
            store.read_with(cx, |s, _| s.active.clone()).as_deref(),
            Some("asks")
        );
        // with both switched off, only the count moves on
        store.update(cx, |s, _| {
            s.prefs.agent_notifications = false;
            s.prefs.agent_sound_attention = false;
        });
        asking(2, cx);
        assert_eq!(cx.shown_system_notifications().len(), 1);
        assert_eq!(PLAYED.take(), []);
    }

    #[gpui::test]
    fn each_play_button_plays_its_own_sound(cx: &mut TestAppContext) {
        let (store, cx) = window(cx);
        cx.update(|_, cx| request(Request::Settings("notifications"), cx));
        store.update_in(cx, |s, window, cx| {
            s.show(Some(Overlay::Settings), window, cx)
        });
        cx.run_until_parked();
        PLAYED.take();
        click("play-agentSoundDone", MouseButton::Left, cx);
        click("play-agentSoundAttention", MouseButton::Left, cx);
        assert_eq!(PLAYED.take(), [Alert::Done, Alert::Attention]);
    }
}
