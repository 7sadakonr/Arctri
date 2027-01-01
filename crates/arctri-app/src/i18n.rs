//! The strings of the app, English and Thai, by the keys the Electron app used (`assets/i18n/*.json`).
use gpui::{App, Global, SharedString};
use std::collections::HashMap;

type Table = HashMap<String, String>;

pub struct I18n {
    en: Table,
    th: Table,
    thai: bool,
}

impl Global for I18n {}

/// The strings carried over from the Electron app, then the ones each area of this app added.
fn table(files: &[&str]) -> Table {
    let mut all = Table::new();
    for json in files {
        let part: Table = serde_json::from_str(json).expect("a bundled string table");
        all.extend(part);
    }
    all
}

impl I18n {
    fn new() -> Self {
        Self {
            en: table(&[
                include_str!("../assets/i18n/en.json"),
                include_str!("../assets/i18n/en.terminal.json"),
                include_str!("../assets/i18n/en.panels.json"),
                include_str!("../assets/i18n/en.system.json"),
                include_str!("../assets/i18n/en.viewer.json"),
                include_str!("../assets/i18n/en.panes.json"),
            ]),
            th: table(&[
                include_str!("../assets/i18n/th.json"),
                include_str!("../assets/i18n/th.terminal.json"),
                include_str!("../assets/i18n/th.panels.json"),
                include_str!("../assets/i18n/th.system.json"),
                include_str!("../assets/i18n/th.viewer.json"),
                include_str!("../assets/i18n/th.panes.json"),
            ]),
            thai: false,
        }
    }

    fn get(&self, key: &str) -> SharedString {
        let own = if self.thai { self.th.get(key) } else { None };
        match own.or_else(|| self.en.get(key)) {
            Some(text) => text.clone().into(),
            // a missing key shows itself, so it is seen and fixed
            None => key.to_string().into(),
        }
    }
}

/// `pref` is `auto`, `en` or `th`.
pub fn set_language(pref: &str, cx: &mut App) {
    let thai = match pref {
        "th" => true,
        "en" => false,
        _ => system_is_thai(),
    };
    if !cx.has_global::<I18n>() {
        cx.set_global(I18n::new());
    }
    cx.global_mut::<I18n>().thai = thai;
}

fn system_is_thai() -> bool {
    #[cfg(target_os = "macos")]
    {
        // an app opened from Finder has no LANG. Asked of the system directly: running `defaults` for it held up
        // the start
        use objc2_foundation::{NSString, NSUserDefaults};
        NSUserDefaults::standardUserDefaults()
            .stringForKey(&NSString::from_str("AppleLocale"))
            .is_some_and(|locale| locale.to_string().starts_with("th"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        std::env::var("LANG").is_ok_and(|l| l.starts_with("th"))
    }
}

pub fn is_thai(cx: &App) -> bool {
    cx.global::<I18n>().thai
}

pub fn t(cx: &App, key: &str) -> SharedString {
    cx.global::<I18n>().get(key)
}

/// The English and the Thai text of a key, for a search that understands both.
pub fn both(cx: &App, key: &str) -> (SharedString, SharedString) {
    let tables = cx.global::<I18n>();
    let find = |table: &Table| {
        table
            .get(key)
            .map_or_else(|| "".into(), |v| v.clone().into())
    };
    (find(&tables.en), find(&tables.th))
}

/// `t` with `{name}` placeholders filled in.
pub fn tf(cx: &App, key: &str, params: &[(&str, &str)]) -> SharedString {
    fill(&t(cx, key), params).into()
}

fn fill(text: &str, params: &[(&str, &str)]) -> String {
    params.iter().fold(text.to_string(), |out, (name, value)| {
        out.replace(&format!("{{{name}}}"), value)
    })
}

pub fn format_duration(ms: u64) -> String {
    if ms < 1000 {
        return format!("{ms} ms");
    }
    let s = ms as f64 / 1000.0;
    if s < 60.0 {
        return if s < 10.0 {
            format!("{s:.1} s")
        } else {
            format!("{} s", s.round())
        };
    }
    let (m, rest) = ((s / 60.0) as u64, (s % 60.0).round() as u64);
    if m < 60 {
        format!("{m}m {rest}s")
    } else {
        format!("{}h {}m", m / 60, m % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_tables_hold_the_same_keys() {
        let i18n = I18n::new();
        let mut missing: Vec<_> = i18n
            .en
            .keys()
            .filter(|k| !i18n.th.contains_key(*k))
            .collect();
        missing.extend(i18n.th.keys().filter(|k| !i18n.en.contains_key(*k)));
        assert!(missing.is_empty(), "{missing:?}");
    }

    /// Product names, commands and git's own verbs stay as they are in Thai, as in the old app.
    const SAME_IN_THAI: &[&str] = &[
        "system.english",
        "system.category.git",
        "app.name",
        "launcher.windows",
        "launcher.wsl",
        "launcher.agents",
        "settings.agents",
        "sidebar.commit",
        "sidebar.commitN",
        "sidebar.publish",
        "sidebar.push",
        "sidebar.pushN",
        "sidebar.pull",
        "sidebar.pullN",
        "sidebar.fetch",
        "sidebar.gitFailed",
        "sidebar.branches",
        "about.electron",
        "about.node",
        "settings.conpty",
        "agent.richInput",
        "agent.remoteControl",
        "agent.source.antigravity-title",
        "agent.statusDetail",
        "settings.agentSkills.claude",
        "settings.agentSkills.codex",
        "settings.agentSkills.antigravity",
        "attention.project",
    ];

    #[test]
    fn a_thai_string_is_in_thai_unless_it_is_a_name() {
        let i18n = I18n::new();
        let mut english: Vec<_> = i18n
            .th
            .iter()
            .filter(|(_, v)| !v.chars().any(|c| ('\u{e00}'..='\u{e7f}').contains(&c)))
            .filter(|(_, v)| v.chars().any(|c| c.is_ascii_alphabetic()))
            .filter(|(k, _)| !SAME_IN_THAI.contains(&k.as_str()))
            .collect();
        english.sort();
        assert!(english.is_empty(), "{english:?}");
    }

    #[test]
    fn fills_placeholders_and_formats_durations() {
        assert_eq!(
            fill("{a} of {a} {b}", &[("a", "1"), ("b", "2")]),
            "1 of 1 2"
        );
        assert_eq!(format_duration(999), "999 ms");
        assert_eq!(format_duration(3100), "3.1 s");
        assert_eq!(format_duration(46_000), "46 s");
        assert_eq!(format_duration(125_000), "2m 5s");
    }
}
