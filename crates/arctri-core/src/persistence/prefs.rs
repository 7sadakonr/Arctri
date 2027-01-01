//! `src/shared/prefs.ts` and `src/main/persistence/prefs.ts`: validated preferences. A stored value that is not
//! valid falls back to its default, field by field.

use crate::store::Store;
use serde_json::{json, Map, Value};
use std::sync::{Arc, Mutex};

const AGENT_FULLSCREEN: &str = "agent-fullscreen-default-v2";
const SOUND_SPLIT: &str = "agent-sound-split";
const KEY: &str = "prefs";

pub fn defaults() -> Map<String, Value> {
    let Value::Object(map) = json!({
        "language": "auto", "theme": "dark", "fontSize": 14, "cursorStyle": "bar", "uiScale": 1.1,
        "sidebarOpen": true, "sidebarView": "files", "filePanelWidth": 280, "spacesRailOpen": true,
        "spacesRailWidth": 220, "spacesRailAgents": 40, "viewerWidth": 560, "scrollback": 10000, "agentNormalBuffer": false,
        "claudePluginAuto": true, "autoMergeWorktrees": true, "taskGates": {}, "skillsInstalled": "",
        "backgroundDaemon": false, "conptyMode": "bundled", "osc52": false, "historyLimit": 10000,
        "agentPaths": {}, "agentNotifications": true, "agentSoundAttention": true,
        "agentSoundDone": true, "agentToast": true, "gitAutoFetch": true, "dismissedHints": [],
        "updates": { "autoCheck": true }, "recentProjects": [], "migrations": [],
        "window": { "width": 1100, "height": 700, "maximized": false }
    }) else {
        unreachable!("an object literal")
    };
    map
}

fn text(v: &Value, max: usize) -> bool {
    v.as_str().is_some_and(|s| s.chars().count() <= max)
}

fn int(v: &Value, min: i64, max: i64) -> Option<Value> {
    let n = v.as_f64()?;
    (n.fract() == 0.0 && n >= min as f64 && n <= max as f64).then(|| json!(n as i64))
}

fn strings_map(v: &Value, key_max: usize, value_max: usize) -> bool {
    v.as_object().is_some_and(|m| {
        m.iter()
            .all(|(k, v)| k.chars().count() <= key_max && text(v, value_max))
    })
}

/// Keeps only the named keys that are there (what zod does with an object).
fn pick(v: &Map<String, Value>, keys: &[&str]) -> Value {
    Value::Object(
        keys.iter()
            .filter_map(|&k| Some((k.to_string(), v.get(k)?.clone())))
            .collect(),
    )
}

fn recent_project(v: &Value) -> Option<Value> {
    let m = v.as_object()?;
    let ok = matches!(m.get("env")?.as_str()?, "windows" | "wsl" | "local")
        && m.get("distro").is_none_or(|d| text(d, 200))
        && text(m.get("path")?, 4096)
        && m.get("openedAt")?.is_number();
    ok.then(|| pick(m, &["env", "distro", "path", "openedAt"]))
}

fn window(v: &Value, fill: bool) -> Option<Value> {
    let m = v.as_object()?;
    let mut out = Map::new();
    for k in ["x", "y"] {
        if let Some(n) = m.get(k) {
            out.insert(k.into(), int(n, i64::from(i32::MIN), i64::from(i32::MAX))?);
        }
    }
    for (k, min, default) in [("width", 640, 1100), ("height", 400, 700)] {
        match m.get(k) {
            Some(n) => out.insert(k.into(), int(n, min, i64::MAX)?),
            None if fill => out.insert(k.into(), json!(default)),
            None => return None,
        };
    }
    match m.get("maximized") {
        Some(b) => out.insert("maximized".into(), Value::Bool(b.as_bool()?)),
        None if fill => out.insert("maximized".into(), Value::Bool(false)),
        None => return None,
    };
    Some(Value::Object(out))
}

/// The stored form of one preference, or `None` when the value is not valid. `fill` adds the defaults of nested
/// fields (a stored value); a patch from the window must be complete. `Some(Null)` for an unknown key.
pub fn clean(key: &str, v: &Value, fill: bool) -> Option<Value> {
    let keep = |ok: bool| ok.then(|| v.clone());
    let one_of = |list: &[&str]| keep(v.as_str().is_some_and(|s| list.contains(&s)));
    match key {
        "language" => one_of(&["auto", "en", "th"]),
        "theme" => one_of(&["dark", "light", "auto"]),
        "defaultProfile" => keep(text(v, 200)),
        "fontSize" => int(v, 9, 28),
        "cursorStyle" => one_of(&["bar", "block", "underline"]),
        "uiScale" => keep(v.as_f64().is_some_and(|n| (0.8..=1.5).contains(&n))),
        "sidebarView" => one_of(&["files", "changes", "branches", "history"]),
        "filePanelWidth" => int(v, 200, 600),
        "spacesRailWidth" => int(v, 160, 400),
        // the most of the left column, in percent, that the Agents list takes from the workspaces
        "spacesRailAgents" => int(v, 15, 75),
        "viewerWidth" => int(v, 280, 1600),
        "scrollback" => int(v, 1000, 200_000),
        "historyLimit" => int(v, 100, 200_000),
        "sidebarOpen"
        | "spacesRailOpen"
        | "agentNormalBuffer"
        | "claudePluginAuto"
        | "autoMergeWorktrees"
        | "backgroundDaemon"
        | "osc52"
        | "agentNotifications"
        | "agentSoundAttention"
        | "agentSoundDone"
        | "agentToast"
        | "gitAutoFetch" => keep(v.is_boolean()),
        "taskGates" => keep(strings_map(v, 4096, 500)),
        "agentPaths" => keep(strings_map(v, 100, 1000)),
        "skillsInstalled" => keep(text(v, 80)),
        "conptyMode" => one_of(&["bundled", "inbox"]),
        "dismissedHints" => keep(
            v.as_array()
                .is_some_and(|a| a.len() <= 50 && a.iter().all(|s| text(s, 100))),
        ),
        "updates" => {
            let m = v.as_object()?;
            let mut out = Map::new();
            match m.get("autoCheck") {
                Some(b) => out.insert("autoCheck".into(), Value::Bool(b.as_bool()?)),
                None if fill => out.insert("autoCheck".into(), Value::Bool(true)),
                None => return None,
            };
            if let Some(c) = m.get("channel") {
                matches!(c.as_str()?, "beta" | "stable").then_some(())?;
                out.insert("channel".into(), c.clone());
            }
            Some(Value::Object(out))
        }
        "recentProjects" => {
            let a = v.as_array().filter(|a| a.len() <= 20)?;
            a.iter()
                .map(recent_project)
                .collect::<Option<Vec<_>>>()
                .map(Value::Array)
        }
        "window" => window(v, fill),
        _ => Some(Value::Null),
    }
}

/// `prefsSchema`: the defaults with every valid stored value laid over them.
fn load(raw: Option<&Value>) -> Map<String, Value> {
    let mut out = defaults();
    for (k, v) in raw.and_then(Value::as_object).into_iter().flatten() {
        let cleaned = if k == "migrations" {
            v.as_array()
                .is_some_and(|a| a.len() <= 50 && a.iter().all(|s| text(s, 60)))
                .then(|| v.clone())
        } else {
            clean(k, v, true).filter(|c| !c.is_null())
        };
        if let Some(c) = cleaned {
            out.insert(k.clone(), c);
        }
    }
    out
}

pub struct PrefsStore {
    store: Arc<Store>,
    value: Mutex<Map<String, Value>>,
}

impl PrefsStore {
    pub fn open(store: Arc<Store>) -> Self {
        let raw = store.get(KEY);
        let mut value = load(raw.as_ref());
        let done = |v: &Map<String, Value>, name: &str| {
            v["migrations"]
                .as_array()
                .is_some_and(|a| a.iter().any(|m| m == name))
        };
        let mut changed = false;
        for name in [AGENT_FULLSCREEN, SOUND_SPLIT] {
            if done(&value, name) {
                continue;
            }
            if name == AGENT_FULLSCREEN {
                // 0.4.2 stored `true` for everyone: agents on the main screen repaint from the top on resize
                value.insert("agentNormalBuffer".into(), Value::Bool(false));
            } else if raw.as_ref().and_then(|r| r.get("agentSound")) == Some(&Value::Bool(false)) {
                // one switch became two: someone who had sound off keeps both off
                value.insert("agentSoundAttention".into(), Value::Bool(false));
                value.insert("agentSoundDone".into(), Value::Bool(false));
            }
            if let Some(list) = value["migrations"].as_array_mut() {
                list.push(json!(name));
            }
            changed = true;
        }
        if changed {
            let _ = store.set(KEY, &value);
        }
        Self {
            store,
            value: Mutex::new(value),
        }
    }

    pub fn get(&self) -> Value {
        Value::Object(self.value.lock().unwrap().clone())
    }

    /// Applies a partial update from the window: only the keys that were sent change. One bad value refuses all.
    pub fn set(&self, patch: &Value) -> Result<Value, String> {
        let patch = patch.as_object().ok_or("preferences must be an object")?;
        let mut cleaned = Vec::new();
        for (k, v) in patch {
            if k == "migrations" {
                continue;
            }
            match clean(k, v, false) {
                Some(Value::Null) => {}
                Some(c) => cleaned.push((k.clone(), c)),
                None => return Err(format!("invalid preference: {k}")),
            }
        }
        let mut value = self.value.lock().unwrap();
        value.extend(cleaned);
        self.store
            .set(KEY, &*value)
            .map_err(|e| format!("preferences not saved: {e}"))?;
        Ok(Value::Object(value.clone()))
    }

    pub fn bool(&self, key: &str) -> bool {
        self.value.lock().unwrap().get(key).and_then(Value::as_bool) == Some(true)
    }

    pub fn int(&self, key: &str) -> i64 {
        let value = self.value.lock().unwrap();
        value.get(key).and_then(Value::as_i64).unwrap_or(0)
    }

    pub fn text(&self, key: &str) -> String {
        let value = self.value.lock().unwrap();
        let text = value.get(key).and_then(Value::as_str);
        text.unwrap_or_default().to_string()
    }

    /// A preference that is a map of strings (`agentPaths`, `taskGates`).
    pub fn map(&self, key: &str) -> std::collections::BTreeMap<String, String> {
        let value = self.value.lock().unwrap();
        value
            .get(key)
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(stored: Value) -> (PrefsStore, Arc<Store>, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(dir.path()));
        store.set(KEY, stored).unwrap();
        (PrefsStore::open(store.clone()), store, dir)
    }

    #[test]
    fn migrations_run_once_and_respect_later_choices() {
        let (p, store, _d) =
            open(json!({ "agentNormalBuffer": true, "fontSize": 16, "agentSound": false }));
        assert!(!p.bool("agentNormalBuffer") && p.int("fontSize") == 16);
        assert!(!p.bool("agentSoundAttention") && !p.bool("agentSoundDone"));
        p.set(&json!({ "agentNormalBuffer": true, "agentSoundDone": true }))
            .unwrap();
        let again = PrefsStore::open(store);
        assert!(again.bool("agentNormalBuffer") && again.bool("agentSoundDone"));
        assert!(!again.bool("agentSoundAttention"));
        assert_eq!(
            again.get()["migrations"],
            json!([AGENT_FULLSCREEN, SOUND_SPLIT])
        );
    }

    #[test]
    fn bad_stored_values_fall_back_one_by_one_and_bad_patches_are_refused() {
        let (p, _, _d) = open(
            json!({ "fontSize": "big", "language": "th", "scrollback": 50000, "window": { "width": 900 } }),
        );
        assert_eq!(p.text("language"), "th");
        assert_eq!((p.int("fontSize"), p.int("scrollback")), (14, 50000));
        assert_eq!(
            p.get()["window"],
            json!({ "width": 900, "height": 700, "maximized": false })
        );
        for bad in [
            json!({ "fontSize": 3 }),
            json!({ "uiScale": 3 }),
            json!({ "filePanelWidth": 100 }),
            json!({ "spacesRailAgents": 90 }),
        ] {
            assert!(p.set(&bad).is_err(), "{bad}");
        }
        let next = p
            .set(&json!({ "theme": "light", "spacesRailAgents": 15, "migrations": [], "junk": 1 }))
            .unwrap();
        assert_eq!(
            (next["theme"].clone(), next["language"].clone()),
            (json!("light"), json!("th"))
        );
        assert!(next.get("junk").is_none());
        assert_eq!(next["spacesRailAgents"], json!(15));
        assert_eq!(next["migrations"].as_array().unwrap().len(), 2);
        assert_eq!(
            (next["uiScale"].clone(), next["viewerWidth"].clone()),
            (json!(1.1), json!(560))
        );
    }
}
