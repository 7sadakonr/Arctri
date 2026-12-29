//! Small text helpers: `src/main/spaces/text.ts` and `src/shared/agents/topic.ts`.

use crate::util::tail_utf16;
use regex::Regex;
use std::sync::LazyLock;

static ANSI: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)", // OSC
        r"|\x1b\[[0-?]*[ -/]*[@-~]",          // CSI
        r"|\x1b[()][A-Za-z0-9]",              // charset
        r"|\x1b[@-Z\\-_=>78]",                // two-character escapes
    ))
    .expect("fixed pattern")
});

/// Terminal text without its escape sequences, the way a person would read it.
pub fn strip_ansi(input: &str) -> String {
    let text = ANSI.replace_all(input, "");
    text.chars()
        .filter(|&c| c == '\t' || c == '\n' || !c.is_ascii_control())
        .collect()
}

/// The last `lines` lines, with the empty lines at the end dropped.
pub fn tail_lines(text: &str, lines: usize) -> String {
    let mut all: Vec<&str> = text.split('\n').map(str::trim_end).collect();
    while all.last() == Some(&"") {
        all.pop();
    }
    let from = all.len().saturating_sub(lines.max(1));
    all[from..].join("\n")
}

pub const RECENT_OUTPUT_UNITS: usize = 64 * 1024;

/// What one agent tab has printed most recently, cut to a size that is cheap to hold.
pub fn append_recent(recent: &mut String, chunk: &str) {
    recent.push_str(chunk);
    if recent.len() > RECENT_OUTPUT_UNITS {
        let keep = tail_utf16(recent, RECENT_OUTPUT_UNITS).len();
        recent.drain(..recent.len() - keep);
    }
}

/// Names an agent CLI sets as its window title when it has no subject.
const GENERIC: [&str; 8] = [
    "claude",
    "claude code",
    "codex",
    "openai codex",
    "codex cli",
    "antigravity",
    "antigravity cli",
    "agy",
];
const MAX_TOPIC: usize = 80;

/// The subject of an agent's session, from the window title the CLI sets itself. Only ever a label.
pub fn clean_agent_topic(raw: &str) -> Option<String> {
    let t: String = raw.chars().filter(|c| !c.is_control()).collect();
    // the activity glyph some CLIs put in front (spinners, braille dots, stars, bullets)
    let t = t
        .trim()
        .trim_start_matches(|c: char| !c.is_alphanumeric())
        .trim();
    if t.is_empty() || GENERIC.contains(&t.to_lowercase().as_str()) {
        return None;
    }
    Some(if t.chars().count() > MAX_TOPIC {
        format!("{}…", t.chars().take(MAX_TOPIC - 1).collect::<String>())
    } else {
        t.to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_escape_sequences() {
        assert_eq!(
            strip_ansi("\x1b]0;t\x07\x1b[31mred\x1b[0m\r\n\x1b(Bok\u{7}"),
            "red\nok"
        );
        assert_eq!(tail_lines("a\nb  \nc\n\n\n", 2), "b\nc");
    }

    #[test]
    fn cleans_topics() {
        let topic = clean_agent_topic("✳ Fix tab status");
        assert_eq!(topic.as_deref(), Some("Fix tab status"));
        assert_eq!(clean_agent_topic("✳ Claude Code"), None);
        assert_eq!(clean_agent_topic("  ⠂ "), None);
        let long = clean_agent_topic(&"x".repeat(100)).unwrap();
        assert_eq!(long.chars().count(), 80);
    }

    #[test]
    fn keeps_only_recent_output() {
        let mut r = "a".repeat(RECENT_OUTPUT_UNITS);
        append_recent(&mut r, "end");
        assert_eq!(r.len(), RECENT_OUTPUT_UNITS);
        assert!(r.ends_with("end"));
    }
}
