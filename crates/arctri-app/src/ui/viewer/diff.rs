//! The two sides of a change as a patch for gpui-component's diff view. One hunk holds the whole file, so unchanged
//! lines can be opened.
use similar::{ChangeTag, TextDiff};

/// Beyond this a diff is not worth waiting for.
pub const MAX_BYTES: usize = 3 * 1024 * 1024;

fn quoted(name: &str) -> String {
    let escaped = name
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t");
    format!("\"{escaped}\"")
}

/// `None` for a side means the file is not there on that side. Line endings are compared as `\n`.
pub fn patch(path: &str, old: Option<&str>, new: Option<&str>) -> String {
    let (a, b) = (quoted(&format!("a/{path}")), quoted(&format!("b/{path}")));
    let lf = |s: Option<&str>| s.unwrap_or_default().replace("\r\n", "\n");
    let (old_text, new_text) = (lf(old), lf(new));
    let old_lines: Vec<&str> = old_text.split_inclusive('\n').collect();
    let new_lines: Vec<&str> = new_text.split_inclusive('\n').collect();
    let mut out = format!("diff --git {a} {b}\n");
    if old.is_none() {
        out.push_str("new file mode 100644\n");
    } else if new.is_none() {
        out.push_str("deleted file mode 100644\n");
    }
    out.push_str(&format!(
        "--- {}\n+++ {}\n",
        if old.is_some() { &a } else { "/dev/null" },
        if new.is_some() { &b } else { "/dev/null" },
    ));
    if old_lines.is_empty() && new_lines.is_empty() {
        return out;
    }
    out.push_str(&format!(
        "@@ -{},{} +{},{} @@\n",
        usize::from(!old_lines.is_empty()),
        old_lines.len(),
        usize::from(!new_lines.is_empty()),
        new_lines.len()
    ));
    let diff = TextDiff::from_slices(&old_lines, &new_lines);
    for op in diff.ops() {
        for change in diff.iter_changes(op) {
            out.push(match change.tag() {
                ChangeTag::Equal => ' ',
                ChangeTag::Delete => '-',
                ChangeTag::Insert => '+',
            });
            out.push_str(change.value());
            if !change.value().ends_with('\n') {
                out.push_str("\n\\ No newline at end of file\n");
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_component::diff::DiffFile;

    fn counts(old: Option<&str>, new: Option<&str>) -> (usize, usize) {
        let files = DiffFile::parse(&patch("ก ข/a \"b\".rs", old, new)).expect("a patch");
        assert_eq!(files.len(), 1);
        (files[0].additions(), files[0].deletions())
    }

    #[test]
    fn patches_parse_and_count() {
        assert_eq!(counts(Some("a\nb\nc\n"), Some("a\nB\nc\nd")), (2, 1));
        assert_eq!(counts(None, Some("x\ny\n")), (2, 0));
        assert_eq!(counts(Some("x\r\ny\r\n"), None), (0, 2));
        assert_eq!(counts(Some("same\r\n"), Some("same\n")), (0, 0));
    }
}
