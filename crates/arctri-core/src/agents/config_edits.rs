//! `codex-config.ts` and `antigravity-hooks.ts`: the smallest possible edits of the agents' own settings files.

use super::launch::is_safe_hook_path;
use serde_json::{json, Map, Value};

/// True when Codex is already set to show notifications (`tui.notifications` is true or a non-empty list).
pub fn tui_notifications_enabled(text: &str) -> bool {
    let Ok(table) = text.parse::<toml::Table>() else {
        return false;
    };
    match table.get("tui").and_then(|t| t.get("notifications")) {
        Some(toml::Value::Boolean(on)) => *on,
        Some(toml::Value::Array(list)) => !list.is_empty(),
        _ => false,
    }
}

fn sets(line: &str, key: &str) -> bool {
    line.trim_start()
        .strip_prefix(key)
        .is_some_and(|rest| rest.trim_start().starts_with('='))
}

/// Turns on `tui.notifications` (sent as OSC 9, which Arctri listens for). Comments, ordering and every other
/// setting stay exactly as they are. Fails if the result would not be valid TOML.
pub fn enable_tui_notifications(text: &str) -> Result<String, String> {
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = if text.is_empty() {
        Vec::new()
    } else {
        text.split('\n')
            .map(|l| l.strip_suffix('\r').unwrap_or(l).to_string())
            .collect()
    };
    let header = lines.iter().position(|l| {
        l.trim()
            .strip_prefix("[tui]")
            .is_some_and(|rest| rest.trim_start().is_empty() || rest.trim_start().starts_with('#'))
    });
    match header {
        None => {
            if lines.last().is_some_and(String::is_empty) {
                lines.pop();
            }
            if !lines.is_empty() {
                lines.push(String::new());
            }
            lines.extend(
                [
                    "[tui]",
                    "notifications = true",
                    "notification_method = \"osc9\"",
                    "",
                ]
                .map(String::from),
            );
        }
        Some(header) => {
            let mut end = (header + 1..lines.len())
                .find(|&i| lines[i].trim_start().starts_with('['))
                .unwrap_or(lines.len());
            // an explicit choice of the person (e.g. "bel") is kept
            for (key, value, only_if_missing) in [
                ("notification_method", "\"osc9\"", true),
                ("notifications", "true", false),
            ] {
                let line = format!("{key} = {value}");
                match (header + 1..end).find(|&i| sets(&lines[i], key)) {
                    Some(at) if !only_if_missing => lines[at] = line,
                    Some(_) => {}
                    None => {
                        lines.insert(header + 1, line);
                        end += 1;
                    }
                }
            }
        }
    }
    let out = lines.join(eol);
    if !tui_notifications_enabled(&out) {
        return Err("notifications were not enabled by the edit".into());
    }
    Ok(out)
}

fn backup_name(file: &str, ms: i64) -> String {
    format!(
        "{file}.arctri-backup-{}",
        crate::log::iso(ms).replace([':', '.'], "-")
    )
}

pub fn codex_backup_name(ms: i64) -> String {
    backup_name("config.toml", ms)
}

pub fn antigravity_backup_name(ms: i64) -> String {
    backup_name("hooks.json", ms)
}

const HOOK_KEY: &str = "arctri";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HooksStatus {
    pub enabled: bool,
    /// An `arctri` hook exists but points at an older script path (after an app update or move).
    pub outdated: bool,
}

fn command_for(script: &str) -> String {
    format!("sh '{script}' antigravity")
}

fn hooks_object(raw: Option<&str>) -> Result<Map<String, Value>, String> {
    let Some(raw) = raw.filter(|r| !r.trim().is_empty()) else {
        return Ok(Map::new());
    };
    match serde_json::from_str(raw) {
        Ok(Value::Object(o)) => Ok(o),
        Ok(_) => Err("hooks.json must be a JSON object".into()),
        Err(e) => Err(e.to_string()),
    }
}

/// Inspects `~/.gemini/config/hooks.json` without modifying it.
pub fn antigravity_status(raw: Option<&str>, script: &str) -> HooksStatus {
    let off = HooksStatus::default();
    let Ok(all) = hooks_object(raw) else {
        return off;
    };
    let Some(entry) = all.get(HOOK_KEY) else {
        return off;
    };
    if entry["enabled"] == false {
        return off;
    }
    match entry["Stop"][0]["command"].as_str() {
        Some(command) => HooksStatus {
            enabled: true,
            outdated: command != command_for(script),
        },
        None => off,
    }
}

fn written(all: Map<String, Value>) -> Result<String, String> {
    serde_json::to_string_pretty(&all)
        .map(|s| s + "\n")
        .map_err(|e| e.to_string())
}

/// Adds or updates only the `arctri` entry, keeping every other hook. A file that is not valid JSON is never
/// overwritten.
pub fn enable_antigravity_hooks(raw: Option<&str>, script: &str) -> Result<String, String> {
    if !is_safe_hook_path(script) {
        return Err("Unsafe hook script path".into());
    }
    let mut all = hooks_object(raw)?;
    let handler = json!({ "type": "command", "command": command_for(script), "timeout": 5 });
    let grouped = json!([{ "matcher": "*", "hooks": [handler] }]);
    let entry = json!({
        "enabled": true,
        "SessionStart": [handler], "PreInvocation": [handler], "Stop": [handler],
        "PreToolUse": grouped, "PostToolUse": grouped
    });
    all.insert(HOOK_KEY.into(), entry);
    written(all)
}

pub fn disable_antigravity_hooks(raw: Option<&str>) -> Result<String, String> {
    let mut all = hooks_object(raw)?;
    all.shift_remove(HOOK_KEY);
    written(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCRIPT: &str = "/opt/arctri/resources/agent-hooks/arctri-hook.sh";

    fn tui(text: &str) -> toml::Value {
        text.parse::<toml::Table>().unwrap()["tui"].clone()
    }

    #[test]
    fn adds_the_codex_keys_and_leaves_the_rest_alone() {
        let real = "model = \"gpt-5.6-terra\"\n# my comment\n[tui]\nscreen_reader_detection_done = true\ntheme = \"one-half-dark\"\n\n[tui.model_availability_nux]\ngpt-6-astra = 4\n\n[projects.\"/home/me\"]\n";
        let out = enable_tui_notifications(real).unwrap();
        assert!(tui_notifications_enabled(&out));
        assert_eq!(tui(&out)["notification_method"].as_str(), Some("osc9"));
        assert_eq!(tui(&out)["theme"].as_str(), Some("one-half-dark"));
        assert_eq!(
            tui(&out)["model_availability_nux"]["gpt-6-astra"].as_integer(),
            Some(4)
        );
        assert!(out.contains("# my comment"));

        let off = "[tui]\nnotifications = false\nnotification_method = \"bel\"\n";
        let out = enable_tui_notifications(off).unwrap();
        assert_eq!(tui(&out)["notifications"].as_bool(), Some(true));
        assert_eq!(tui(&out)["notification_method"].as_str(), Some("bel"));

        for text in ["", "model = \"x\"\n"] {
            assert!(tui_notifications_enabled(
                &enable_tui_notifications(text).unwrap()
            ));
        }
        assert!(enable_tui_notifications("model = \"x\"\r\n")
            .unwrap()
            .contains("\r\n[tui]\r\n"));
        assert!(tui_notifications_enabled(
            "[tui]\nnotifications = [\"agent-turn-complete\"]\n"
        ));
        assert!(!tui_notifications_enabled("[tui]\nnotifications = []\n"));
        assert!(!tui_notifications_enabled("not = [valid"));
        assert!(enable_tui_notifications("this is = = broken").is_err());
        assert_eq!(
            codex_backup_name(1_791_558_245_123),
            "config.toml.arctri-backup-2026-10-09T15-04-05-123Z"
        );
    }

    #[test]
    fn edits_only_the_arctri_antigravity_hook() {
        assert_eq!(antigravity_status(None, SCRIPT), HooksStatus::default());
        let out = enable_antigravity_hooks(None, SCRIPT).unwrap();
        let parsed: Value = serde_json::from_str(&out).unwrap();
        let command = format!("sh '{SCRIPT}' antigravity");
        assert_eq!(parsed["arctri"]["SessionStart"][0]["command"], command);
        assert_eq!(parsed["arctri"]["PreToolUse"][0]["matcher"], "*");
        let on = HooksStatus {
            enabled: true,
            outdated: false,
        };
        assert_eq!(antigravity_status(Some(&out), SCRIPT), on);

        let mine = "{\n  \"my-linter\": {\n    \"PostToolUse\": []\n  }\n}\n";
        let enabled = enable_antigravity_hooks(Some(mine), SCRIPT).unwrap();
        assert_eq!(disable_antigravity_hooks(Some(&enabled)).unwrap(), mine);

        let old = enable_antigravity_hooks(None, "/old/path/arctri-hook.sh").unwrap();
        assert!(antigravity_status(Some(&old), SCRIPT).outdated);
        let updated = enable_antigravity_hooks(Some(&old), SCRIPT).unwrap();
        assert_eq!(antigravity_status(Some(&updated), SCRIPT), on);

        assert!(enable_antigravity_hooks(Some("{broken"), SCRIPT).is_err());
        assert!(enable_antigravity_hooks(Some("[]"), SCRIPT).is_err());
        assert!(enable_antigravity_hooks(None, "/tmp/';rm -rf /;'").is_err());
    }
}
