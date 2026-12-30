//! What Cmd+click (Ctrl elsewhere) opens in terminal text: a web address, or a file of the tab's folder.

#[derive(Debug, PartialEq)]
pub enum Link {
    Url(String),
    /// A path as written, with the `:line:column` that followed it, if any ([`split_line`] takes them apart).
    Path(String),
}

fn ends_a_word(c: char) -> bool {
    c.is_whitespace() || "<>\"'`|".contains(c)
}

/// Punctuation that closes a sentence or a bracket around the link, not part of it.
fn trim_end(mut word: &str) -> &str {
    loop {
        let Some(last) = word.chars().last() else {
            return word;
        };
        let unbalanced = |open: char| word.matches(last).count() > word.matches(open).count();
        let drop = match last {
            '.' | ',' | ';' | ':' | '!' | '?' => true,
            ')' => unbalanced('('),
            ']' => unbalanced('['),
            '}' => unbalanced('{'),
            _ => false,
        };
        if !drop {
            return word;
        }
        word = &word[..word.len() - last.len_utf8()];
    }
}

/// The link that covers the `at`-th character of `line`.
pub fn find(line: &str, at: usize) -> Option<Link> {
    find_span(line, at).map(|(link, _)| link)
}

/// [`find`], with the characters of `line` the link is written in.
pub fn find_span(line: &str, at: usize) -> Option<(Link, std::ops::Range<usize>)> {
    let chars: Vec<char> = line.chars().collect();
    if chars.get(at).is_none_or(|c| ends_a_word(*c)) {
        return None;
    }
    let start = chars[..at]
        .iter()
        .rposition(|c| ends_a_word(*c))
        .map_or(0, |i| i + 1);
    let end = chars[at..]
        .iter()
        .position(|c| ends_a_word(*c))
        .map_or(chars.len(), |i| at + i);
    let word: String = chars[start..end].iter().collect();
    let clicked: usize = chars[start..at].iter().map(|c| c.len_utf8()).sum();

    for scheme in ["https://", "http://"] {
        if let Some(from) = word.find(scheme) {
            let url = trim_end(&word[from..]);
            let covers = clicked >= from && clicked < from + url.len();
            let first = start + word[..from].chars().count();
            let span = first..first + url.chars().count();
            return (covers && url.len() > scheme.len())
                .then(|| (Link::Url(url.to_string()), span));
        }
    }
    let written = path(&word)?;
    // a path is shown from its first letter: brackets before it and git's `a/` are not part of it
    let from = word.find(&written).unwrap_or(0);
    let first = start + word[..from].chars().count();
    let span = first..first + written.chars().count();
    Some((Link::Path(written), span))
}

fn path(word: &str) -> Option<String> {
    let written = trim_end(word.trim_start_matches(['(', '[', '{', '@', '=']));
    let word = bare(written);
    let suffix = &written[word.len()..];
    // git's `a/` and `b/` in a diff header name no folder of the project
    let word = word
        .strip_prefix("a/")
        .or_else(|| word.strip_prefix("b/"))
        .unwrap_or(word);
    let named = word.rsplit_once('.').is_some_and(|(stem, ext)| {
        !stem.is_empty()
            && (1..=8).contains(&ext.len())
            && ext.chars().all(|c| c.is_ascii_alphanumeric())
            && !ext.chars().all(|c| c.is_ascii_digit())
    });
    let looks = (word.contains('/') || named) && !word.contains("://") && word.len() < 1024;
    (looks && !word.trim_matches(['/', '.']).is_empty()).then(|| format!("{word}{suffix}"))
}

/// `src/a.rs:12:3` without the numbers.
fn bare(mut word: &str) -> &str {
    while let Some((head, tail)) = word.rsplit_once(':') {
        if tail.is_empty() || !tail.chars().all(|c| c.is_ascii_digit()) {
            break;
        }
        word = head;
    }
    word
}

/// A clicked path and the line and column (both counted from 1) written after it.
pub fn split_line(written: &str) -> (&str, Option<(u32, u32)>) {
    let path = bare(written);
    let mut numbers = written[path.len()..]
        .split(':')
        .skip(1)
        .map(str::parse::<u32>);
    let at = match numbers.next() {
        Some(Ok(line)) => Some((line, numbers.next().and_then(Result::ok).unwrap_or(1))),
        _ => None,
    };
    (path, at)
}

/// `written` as a path under `root`, from a shell that stands in `base`; `None` when it leads outside `root`.
pub fn relative(written: &str, base: &str, root: &str, home: Option<&str>) -> Option<String> {
    let full = match (written.strip_prefix("~/"), home) {
        (Some(rest), Some(home)) => format!("{home}/{rest}"),
        _ if written.starts_with('/') => written.to_string(),
        _ => format!("{}/{written}", base.trim_end_matches('/')),
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in full.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    let full = format!("/{}", parts.join("/"));
    let rel = full.strip_prefix(root.trim_end_matches('/'))?;
    let rel = rel.strip_prefix('/')?;
    (!rel.is_empty()).then(|| rel.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(line: &str, needle: &str) -> Option<Link> {
        find(line, line[..line.find(needle).unwrap()].chars().count())
    }

    #[test]
    fn addresses_stop_before_the_punctuation_around_them() {
        let url = Link::Url("https://a.dev/x_(y)?q=1".into());
        assert_eq!(at("see (https://a.dev/x_(y)?q=1).", "a.dev"), Some(url));
        assert_eq!(at("see https://a.dev now", "see"), None);
        assert_eq!(at("see https://a.dev now", " https"), None);
    }

    #[test]
    fn paths_lose_line_numbers_and_diff_prefixes() {
        let path = |p: &str| Some(Link::Path(p.into()));
        assert_eq!(
            at(" --> src/main.rs:12:5", "main"),
            path("src/main.rs:12:5")
        );
        assert_eq!(
            split_line("src/main.rs:12:5"),
            ("src/main.rs", Some((12, 5)))
        );
        assert_eq!(split_line("a.py:7"), ("a.py", Some((7, 1))));
        assert_eq!(split_line("a.py"), ("a.py", None));
        assert_eq!(at("+++ b/ไทย/a.txt", "a.txt"), path("ไทย/a.txt"));
        assert_eq!(at("open notes.md.", "notes"), path("notes.md"));
        assert_eq!(at("version 1.2.3 ok", "1.2"), None);
        assert_eq!(at("just words", "words"), None);
    }

    #[test]
    fn paths_resolve_inside_the_tabs_folder_only() {
        let rel = |w: &str, base: &str| relative(w, base, "/r", Some("/h"));
        assert_eq!(rel("a/b.rs", "/r").as_deref(), Some("a/b.rs"));
        assert_eq!(rel("../b.rs", "/r/a").as_deref(), Some("b.rs"));
        assert_eq!(rel("/r/c.rs", "/x").as_deref(), Some("c.rs"));
        assert_eq!(rel("../../etc/passwd", "/r"), None);
        assert_eq!(rel("/rx/c.rs", "/r"), None);
        assert_eq!(rel("~/c.rs", "/r"), None);
    }
}
