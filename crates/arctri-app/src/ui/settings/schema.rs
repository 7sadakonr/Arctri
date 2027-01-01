//! Every preference of `src/shared/prefs.ts` as a person reads it: where it is shown, how it is changed, what it
//! accepts and which words find it. `skillsInstalled`, `migrations` and `window` are the app's own bookkeeping.

pub const CATEGORIES: [(&str, &str); 8] = [
    ("general", "sliders-horizontal"),
    ("appearance", "palette"),
    ("terminal", "square-terminal"),
    ("agents", "sparkles"),
    ("notifications", "bell"),
    ("git", "git-branch"),
    ("updates", "download"),
    ("advanced", "wrench"),
];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Control {
    Toggle,
    /// (stored value, label key)
    Choice(&'static [(&'static str, &'static str)]),
    /// A whole number within bounds, typed or stepped.
    Number {
        min: u32,
        max: u32,
        step: u32,
    },
    /// The interface size.
    Scale,
    Cursor,
    Shell,
    ClearHistory,
    ClearRecent,
    Sound,
    Channel,
    Version,
    ResetHints,
    Diagnostics,
    DataFolder,
    Preview,
    /// The cards of the agents, with their status, commands, hooks and program path.
    Agents,
    TaskGates,
}

#[derive(Clone, Copy)]
pub struct Setting {
    /// The preference, or a name for an entry that is an action.
    pub id: &'static str,
    pub category: &'static str,
    pub control: Control,
    /// Technical words that find it.
    pub words: &'static str,
    /// Says that it takes effect in tabs opened from now on.
    pub new_tabs: bool,
    pub windows_only: bool,
}

const fn s(
    id: &'static str,
    category: &'static str,
    control: Control,
    words: &'static str,
) -> Setting {
    Setting {
        id,
        category,
        control,
        words,
        new_tabs: false,
        windows_only: false,
    }
}

const fn later(mut setting: Setting) -> Setting {
    setting.new_tabs = true;
    setting
}

const fn windows(mut setting: Setting) -> Setting {
    setting.windows_only = true;
    setting
}

const fn num(min: u32, max: u32, step: u32) -> Control {
    Control::Number { min, max, step }
}

const LANGUAGES: &[(&str, &str)] = &[
    ("auto", "settings.language.auto"),
    ("en", "system.english"),
    ("th", "system.thai"),
];
const THEMES: &[(&str, &str)] = &[
    ("dark", "settings.theme.dark"),
    ("light", "settings.theme.light"),
    ("auto", "settings.language.auto"),
];
const SIDE_VIEWS: &[(&str, &str)] = &[
    ("files", "agent.files"),
    ("changes", "system.view.changes"),
    ("branches", "system.view.branches"),
    ("history", "system.view.history"),
];
const CONPTY: &[(&str, &str)] = &[
    ("bundled", "settings.conpty.bundled"),
    ("inbox", "settings.conpty.inbox"),
];

pub const SETTINGS: &[Setting] = &[
    s("language", "general", Control::Choice(LANGUAGES), "locale"),
    later(s(
        "defaultProfile",
        "general",
        Control::Shell,
        "shell profile zsh bash powershell",
    )),
    s(
        "backgroundDaemon",
        "general",
        Control::Toggle,
        "daemon background process quit",
    ),
    s(
        "historyLimit",
        "general",
        num(100, 200_000, 1000),
        "history limit",
    ),
    s(
        "clearHistory",
        "general",
        Control::ClearHistory,
        "history delete",
    ),
    s(
        "recentProjects",
        "general",
        Control::ClearRecent,
        "recent folders",
    ),
    s("theme", "appearance", Control::Choice(THEMES), "dark light"),
    s("uiScale", "appearance", Control::Scale, "zoom scale dpi"),
    s("preview", "appearance", Control::Preview, "font cursor"),
    s("fontSize", "appearance", num(9, 28, 1), "font"),
    s("cursorStyle", "appearance", Control::Cursor, "caret"),
    s(
        "spacesRailOpen",
        "appearance",
        Control::Toggle,
        "workspaces rail column",
    ),
    s(
        "spacesRailWidth",
        "appearance",
        num(160, 400, 10),
        "workspaces rail width",
    ),
    s(
        "spacesRailAgents",
        "appearance",
        num(15, 75, 5),
        "agents list height percent",
    ),
    s(
        "sidebarOpen",
        "appearance",
        Control::Toggle,
        "sidebar files panel",
    ),
    s(
        "sidebarView",
        "appearance",
        Control::Choice(SIDE_VIEWS),
        "sidebar tab",
    ),
    s(
        "filePanelWidth",
        "appearance",
        num(200, 600, 10),
        "sidebar width",
    ),
    s(
        "viewerWidth",
        "appearance",
        num(280, 1600, 20),
        "file viewer editor width",
    ),
    later(s(
        "scrollback",
        "terminal",
        num(1000, 200_000, 1000),
        "scrollback buffer lines",
    )),
    later(s(
        "agentNormalBuffer",
        "terminal",
        Control::Toggle,
        "alternate screen fullscreen claude codex mouse wheel",
    )),
    s(
        "osc52",
        "terminal",
        Control::Toggle,
        "osc 52 clipboard escape sequence",
    ),
    windows(later(s(
        "conptyMode",
        "terminal",
        Control::Choice(CONPTY),
        "conpty windows pty",
    ))),
    s(
        "agentCards",
        "agents",
        Control::Agents,
        "claude code codex antigravity path hooks plugin skills agentPaths claudePluginAuto",
    ),
    s(
        "autoMergeWorktrees",
        "agents",
        Control::Toggle,
        "git worktree merge branch",
    ),
    s(
        "taskGates",
        "agents",
        Control::TaskGates,
        "claude teams task gate test",
    ),
    s(
        "agentNotifications",
        "notifications",
        Control::Toggle,
        "notify",
    ),
    s(
        "agentToast",
        "notifications",
        Control::Toggle,
        "toast popup",
    ),
    s(
        "agentSoundAttention",
        "notifications",
        Control::Sound,
        "sound alert approval",
    ),
    s(
        "agentSoundDone",
        "notifications",
        Control::Sound,
        "sound finished",
    ),
    s("gitAutoFetch", "git", Control::Toggle, "git fetch remote"),
    s("version", "updates", Control::Version, "version release"),
    s("updateAuto", "updates", Control::Toggle, "autoCheck update"),
    s(
        "updateChannel",
        "updates",
        Control::Channel,
        "beta stable channel",
    ),
    s(
        "dismissedHints",
        "advanced",
        Control::ResetHints,
        "hints tips",
    ),
    s(
        "diagnostics",
        "advanced",
        Control::Diagnostics,
        "diagnostics log debug",
    ),
    s(
        "dataFolder",
        "advanced",
        Control::DataFolder,
        "user data folder database",
    ),
];

/// The keys of `prefs` that "restore defaults" of a category puts back.
pub fn restored_keys(category: &str) -> Vec<&'static str> {
    SETTINGS
        .iter()
        .filter(|s| s.category == category)
        .flat_map(|s| match s.id {
            "agentCards" => vec!["agentPaths", "claudePluginAuto"],
            "updateAuto" => vec!["updates"],
            // actions and data, not settings
            "clearHistory" | "recentProjects" | "preview" | "version" | "updateChannel"
            | "diagnostics" | "dataFolder" => vec![],
            id => vec![id],
        })
        .collect()
}

/// Why a typed number is refused: `(string key, min, max)`.
pub fn check_number(text: &str, min: u32, max: u32) -> Result<u32, &'static str> {
    let text = text.trim();
    let Ok(value) = text.parse::<i64>() else {
        return Err("system.invalid.number");
    };
    if value < i64::from(min) {
        Err("system.invalid.low")
    } else if value > i64::from(max) {
        Err("system.invalid.high")
    } else {
        Ok(value as u32)
    }
}

/// A program path for an agent: empty (search PATH) or a full path.
pub fn check_path(text: &str) -> Result<(), &'static str> {
    let text = text.trim();
    let full = text.starts_with('/')
        || text.starts_with("\\\\")
        || (text.len() > 2 && text.as_bytes()[1] == b':');
    if text.is_empty() || (full && text.chars().count() <= 1000) {
        Ok(())
    } else {
        Err("system.invalid.path")
    }
}

/// Every word of the query is somewhere in the texts.
pub fn matches(texts: &[&str], query: &str) -> bool {
    let all = texts.join(" ").to_lowercase();
    query
        .to_lowercase()
        .split_whitespace()
        .all(|word| all.contains(word))
}

#[cfg(test)]
mod tests {
    use super::*;
    use arctri_core::persistence::prefs;

    #[test]
    fn every_preference_has_a_place() {
        let mut shown: Vec<&str> = SETTINGS.iter().flat_map(|s| [s.id]).collect();
        // shown under another name
        shown.extend(["agentPaths", "claudePluginAuto", "updates"]);
        // the app's own bookkeeping
        shown.extend(["skillsInstalled", "migrations", "window"]);
        let missing: Vec<_> = prefs::defaults()
            .keys()
            .filter(|k| !shown.contains(&k.as_str()))
            .cloned()
            .collect();
        assert!(missing.is_empty(), "{missing:?}");
    }

    #[test]
    fn restored_keys_are_accepted_by_the_core() {
        let defaults = prefs::defaults();
        for (category, _) in CATEGORIES {
            for key in restored_keys(category) {
                if key == "defaultProfile" {
                    continue; // restored as ""
                }
                let value = &defaults[key];
                assert!(prefs::clean(key, value, false).is_some(), "{key}");
            }
        }
    }

    #[test]
    fn number_bounds_are_the_cores() {
        for setting in SETTINGS {
            let Control::Number { min, max, .. } = setting.control else {
                continue;
            };
            for (value, ok) in [(min, true), (max, true), (min - 1, false), (max + 1, false)] {
                let taken = prefs::clean(setting.id, &value.into(), false).is_some();
                assert_eq!(taken, ok, "{} {value}", setting.id);
            }
        }
    }

    #[test]
    fn says_why_a_value_is_refused() {
        assert_eq!(check_number(" 12 ", 9, 28), Ok(12));
        assert_eq!(check_number("12.5", 9, 28), Err("system.invalid.number"));
        assert_eq!(check_number("8", 9, 28), Err("system.invalid.low"));
        assert_eq!(check_number("99", 9, 28), Err("system.invalid.high"));
        assert!(check_path("").is_ok() && check_path("/usr/bin/claude").is_ok());
        assert!(check_path("C:\\tools\\codex.exe").is_ok());
        assert_eq!(check_path("claude"), Err("system.invalid.path"));
    }

    #[test]
    fn finds_by_every_word_in_either_language() {
        assert!(matches(&["Theme", "ธีม", "dark light"], "ธีม dark"));
        assert!(!matches(&["Theme", "ธีม"], "ธีม font"));
    }
}
