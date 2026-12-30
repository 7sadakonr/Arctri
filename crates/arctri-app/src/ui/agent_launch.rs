//! Starting agents (`features/launcher`): the new-tab menu's entries, resume and restart, and the look at the
//! repository before an agent starts changing files.
use crate::backend::Backend;
use crate::i18n::{t, tf};
use crate::store::Store;
use arctri_core::types::{EnvPath, SessionInfo};
use futures::future::{select, Either};
use gpui::{AsyncWindowContext, Context, PromptButton, PromptLevel, WeakEntity, Window};
use serde_json::{json, Value};
use std::time::Duration;

/// What the user should hear before an agent starts, from `git:preWorkCheck`; `None` when there is nothing to say.
/// Being offline alone is not worth a question.
fn warning(check: &Value, say: impl Fn(&str, &[(&str, &str)]) -> String) -> Option<String> {
    let snap = check.get("snapshot").filter(|s| s.is_object())?;
    let text = |key: &str| snap[key].as_str().unwrap_or_default().to_string();
    let branch = snap["branch"].as_str().unwrap_or("HEAD").to_string();
    let (upstream, behind) = (text("upstream"), snap["behind"].as_u64().unwrap_or(0));
    let list = |files: &Value| -> Vec<String> {
        files
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|f| f.as_str().map(|f| format!("• {f}")))
            .take(10)
            .collect()
    };
    let mut parts = Vec::new();
    let params = [
        ("branch", branch.as_str()),
        ("upstream", upstream.as_str()),
        ("n", &behind.to_string()),
    ];
    match text("status").as_str() {
        "behind" => parts.push(say("sync.preBehind", &params)),
        "diverged" => parts.push(say("sync.preDiverged", &params)),
        _ => {}
    }
    if snap["dirtyOnDisk"] == true {
        parts.push(say("sync.preDirty", &[]));
        parts.extend(list(&check["dirtyFiles"]));
    }
    let unsaved = list(&snap["unsavedInArctri"]);
    if !unsaved.is_empty() {
        parts.push(say("sync.preUnsaved", &[]));
        parts.extend(unsaved);
    }
    (!parts.is_empty()).then(|| parts.join("\n"))
}

/// The tab whose folder is in this repository, if the branch can be brought up to date without touching anyone's
/// work: the update runs through such a tab.
async fn updatable(
    this: &WeakEntity<Store>,
    backend: &Backend,
    check: &Value,
    cx: &mut AsyncWindowContext,
) -> Option<String> {
    let snap = &check["snapshot"];
    if !can_update(snap) {
        return None;
    }
    let repo = snap["repoId"].as_str()?;
    let ids: Vec<String> = this
        .update(cx, |s, _| s.tabs.iter().map(|t| t.info.id.clone()).collect())
        .ok()?;
    for id in ids {
        let status = backend.call("git:syncStatus", json!({ "sessionId": id }));
        if let Ok(Ok(status)) = status.await {
            if status["repoId"] == repo {
                return Some(id);
            }
        }
    }
    None
}

fn can_update(snap: &Value) -> bool {
    snap["status"] == "behind"
        && snap["dirtyOnDisk"] != true
        && snap["activeAgent"] != true
        && snap["unsavedInArctri"]
            .as_array()
            .is_none_or(|u| u.is_empty())
}

/// Asks about what `check` found; false when the agent is not to start.
async fn before_work(
    this: &WeakEntity<Store>,
    backend: &Backend,
    check: &Value,
    cx: &mut AsyncWindowContext,
) -> bool {
    loop {
        let tab = updatable(this, backend, check, cx).await;
        let answer = this.update_in(cx, |_, window, cx| {
            let text = warning(check, |key, params| tf(cx, key, params).to_string())?;
            let mut buttons = vec![PromptButton::ok(t(cx, "sync.preContinue"))];
            if tab.is_some() {
                buttons.push(PromptButton::new(t(cx, "sync.update")));
            }
            buttons.push(PromptButton::cancel(t(cx, "sync.preCancel")));
            Some(window.prompt(
                PromptLevel::Warning,
                &t(cx, "sync.preTitle"),
                Some(&text),
                &buttons,
                cx,
            ))
        });
        let answer = match answer {
            Ok(Some(answer)) => answer.await,
            Ok(None) => return true,
            Err(_) => return false,
        };
        let id = match (answer, tab) {
            (Ok(0), _) => return true,
            (Ok(1), Some(id)) => id,
            _ => return false,
        };
        let snap = &check["snapshot"];
        let payload = json!({ "sessionId": id, "expectHead": snap["headSha"],
                              "expectUpstream": snap["upstream"] });
        let done = backend.call("git:updateSafe", payload).await;
        let failed = match done {
            Ok(Ok(r)) if r["ok"] == true => None,
            Ok(Ok(r)) => Some((
                r["code"].as_str().unwrap_or("FAILED").to_string(),
                r["error"].as_str().unwrap_or_default().to_string(),
            )),
            Ok(Err(e)) => Some(("FAILED".to_string(), format!("{e:?}"))),
            Err(e) => Some(("FAILED".to_string(), e.to_string())),
        };
        let shown = this.update_in(cx, |_, window, cx| {
            let text = match &failed {
                None => t(cx, "sync.updated"),
                Some((code, reason)) => {
                    tf(cx, &format!("sync.err.{code}"), &[("reason", reason)])
                }
            };
            crate::ui::notify::toast(text, None, window, cx);
        });
        if failed.is_none() {
            return shown.is_ok();
        }
        // the question stays, so that the person still chooses
    }
}

impl Store {
    /// Starts an agent in a tab of its own, in `cwd` or where the default shell starts. `resume` is `last` or
    /// `picker`.
    pub fn start_agent(
        &mut self,
        adapter: String,
        resume: Option<&'static str>,
        cwd: Option<EnvPath>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let backend = self.backend.clone();
        let cwd = cwd.and_then(|c| serde_json::to_value(c).ok());
        // the shell profile of the folder's environment runs it
        let profile = cwd
            .as_ref()
            .and_then(|cwd| {
                self.profiles
                    .iter()
                    .find(|p| serde_json::to_value(&p.env).is_ok_and(|e| e["kind"] == cwd["env"]))
            })
            .or_else(|| self.default_profile())
            .map(|p| p.id.clone());
        let (size, scrollback) = self.new_grid();
        cx.spawn_in(window, async move |this, cx| {
            let Some(profile) = profile else {
                return;
            };
            if let Some(cwd) = &cwd {
                let asked = backend.call("git:preWorkCheck", json!({ "cwd": cwd }));
                let limit = cx.background_executor().timer(Duration::from_secs(4));
                // a check that fails or takes too long lets the agent start
                if let Either::Left((Ok(Ok(check)), _)) = select(asked, limit).await {
                    if !before_work(&this, &backend, &check, cx).await {
                        return;
                    }
                }
            }
            let mut options = json!({});
            if let Some(resume) = resume {
                options["resume"] = resume.into();
            }
            let mut spec = json!({ "profileId": profile, "kind": "agent", "cols": size.cols, "rows": size.rows,
                                   "agent": { "adapterId": adapter, "options": options } });
            if let Some(cwd) = &cwd {
                spec["cwd"] = cwd.clone();
            }
            let opened = match backend.call("session:create", spec).await {
                Ok(Ok(info)) => serde_json::from_value::<SessionInfo>(info).map_err(|e| e.to_string()),
                Ok(Err(e)) => Err(format!("{e:?}")),
                Err(e) => Err(e.to_string()),
            };
            let _ = this.update_in(cx, |store, window, cx| {
                match opened {
                    Ok(info) => {
                        if let Some(cwd) = &cwd {
                            store.remember_project(cwd, cx);
                        }
                        store.add_tab(info, size, scrollback, window, cx);
                    }
                    Err(reason) => {
                        let params = [("agent", adapter.as_str()), ("reason", reason.as_str())];
                        store.error = Some(tf(cx, "agent.launchFailed", &params).to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// An agent was typed into a shell: nothing is intercepted, but the user hears if it works on old files.
    pub fn warn_stale(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let asked = self
            .backend
            .call("git:syncStatus", json!({ "sessionId": id }));
        cx.spawn_in(window, async move |_, cx| {
            let Ok(Ok(s)) = asked.await else {
                return;
            };
            let Some(upstream) = s["upstream"].as_str() else {
                return;
            };
            let branch = s["branch"].as_str().unwrap_or("HEAD");
            let n = s["behind"].as_u64().unwrap_or(0).to_string();
            let key = match s["status"].as_str() {
                Some("behind") => "sync.passiveBehind",
                Some("diverged") => "sync.passiveDiverged",
                _ => return,
            };
            let _ = cx.update(|window, cx| {
                let params = [("branch", branch), ("upstream", upstream), ("n", &n)];
                crate::ui::notify::toast(tf(cx, key, &params), None, window, cx);
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_clean_branch_that_is_behind_is_offered_an_update() {
        let clean = json!({ "status": "behind", "dirtyOnDisk": false, "activeAgent": false,
                            "unsavedInArctri": [] });
        assert!(can_update(&clean));
        for (key, value) in [
            ("status", json!("diverged")),
            ("dirtyOnDisk", json!(true)),
            ("activeAgent", json!(true)),
            ("unsavedInArctri", json!(["a.rs"])),
        ] {
            let mut snap = clean.clone();
            snap[key] = value;
            assert!(!can_update(&snap), "{key}");
        }
    }

    #[test]
    fn only_something_to_act_on_is_asked_about() {
        let say = |key: &str, _: &[(&str, &str)]| key.to_string();
        let check = |snap: Value| json!({ "snapshot": snap, "dirtyFiles": ["a.rs"] });
        assert_eq!(warning(&json!({ "snapshot": null }), say), None);
        let offline = json!({ "status": "offline", "dirtyOnDisk": false, "unsavedInArctri": [] });
        assert_eq!(warning(&check(offline), say), None);
        let behind = json!({ "status": "behind", "dirtyOnDisk": true, "unsavedInArctri": [] });
        assert_eq!(
            warning(&check(behind), say).as_deref(),
            Some("sync.preBehind\nsync.preDirty\n• a.rs")
        );
    }
}
