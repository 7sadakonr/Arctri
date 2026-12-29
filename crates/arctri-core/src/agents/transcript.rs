//! `transcript-view.ts`: the JSONL transcript Claude Code keeps for a subagent or teammate, as the lines a person
//! reads.

use serde::Serialize;
use serde_json::Value;
use std::io::{Read, Seek};
use std::path::Path;

const MAX_TAIL_BYTES: u64 = 2 * 1024 * 1024;
const MAX_RESULT: usize = 500;
const MAX_TEXT: usize = 6000;
const MAX_ENTRIES: usize = 300;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Entry {
    Text { role: String, text: String },
    Tool { name: String, summary: String },
    Result { text: String },
}

#[derive(Debug, Serialize)]
pub struct View {
    pub mtime: u64,
    pub changed: bool,
    pub entries: Vec<Entry>,
}

fn cut(s: &str, n: usize) -> String {
    match s.char_indices().nth(n) {
        Some((at, _)) => format!("{}…", &s[..at]),
        None => s.to_string(),
    }
}

fn one_line(s: &str) -> String {
    cut(&s.split_whitespace().collect::<Vec<_>>().join(" "), 140)
}

/// The one line that says what a tool call is about.
fn summary_of(input: Option<&Value>) -> String {
    let Some(o) = input.and_then(Value::as_object) else {
        return String::new();
    };
    const KEYS: [&str; 8] = [
        "description",
        "file_path",
        "path",
        "command",
        "pattern",
        "query",
        "url",
        "prompt",
    ];
    let text = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(one_line);
    KEYS.iter()
        .find_map(|k| o.get(*k).and_then(text))
        .or_else(|| o.values().find_map(text))
        .unwrap_or_default()
}

fn result_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|c| c["text"].as_str().unwrap_or(""))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// Thinking blocks and unknown lines are left out; a half-written last line is ignored. Only the last `max` stay.
pub fn parse_transcript(text: &str, max: usize) -> Vec<Entry> {
    let mut out = Vec::new();
    for line in text.lines() {
        let Ok(e) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let Some(role) = e["type"]
            .as_str()
            .filter(|t| *t == "user" || *t == "assistant")
        else {
            continue;
        };
        let said = |out: &mut Vec<Entry>, t: &str| {
            if !t.trim().is_empty() {
                out.push(Entry::Text {
                    role: role.into(),
                    text: cut(t.trim(), MAX_TEXT),
                });
            }
        };
        match &e["message"]["content"] {
            Value::String(s) => said(&mut out, s),
            Value::Array(blocks) => {
                for b in blocks {
                    match b["type"].as_str() {
                        Some("text") => said(&mut out, b["text"].as_str().unwrap_or("")),
                        Some("tool_use") => {
                            if let Some(name) = b["name"].as_str() {
                                out.push(Entry::Tool {
                                    name: name.into(),
                                    summary: summary_of(b.get("input")),
                                });
                            }
                        }
                        Some("tool_result") => {
                            let t = result_text(b.get("content"));
                            if !t.trim().is_empty() {
                                out.push(Entry::Result {
                                    text: cut(t.trim(), MAX_RESULT),
                                });
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    let from = out.len().saturating_sub(max);
    out.split_off(from)
}

/// The end of a transcript file (at most 2 MB), parsed; `since` is the mtime the caller already has.
pub fn read_transcript_file(file: &Path, since: Option<f64>) -> Option<View> {
    let mut f = std::fs::File::open(file).ok()?;
    let meta = f.metadata().ok()?;
    // whole milliseconds, so the number survives the trip to the page and back
    let mtime = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_millis() as u64;
    if since == Some(mtime as f64) {
        return Some(View {
            mtime,
            changed: false,
            entries: Vec::new(),
        });
    }
    let start = meta.len().saturating_sub(MAX_TAIL_BYTES);
    f.seek(std::io::SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::new();
    f.take(MAX_TAIL_BYTES).read_to_end(&mut buf).ok()?;
    let mut text = String::from_utf8_lossy(&buf).into_owned();
    if start > 0 {
        // the cut can fall in the middle of a line
        text = text
            .split_once('\n')
            .map_or(String::new(), |(_, r)| r.into());
    }
    Some(View {
        mtime,
        changed: true,
        entries: parse_transcript(&text, MAX_ENTRIES),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn shows_what_was_said_called_and_returned() {
        let lines = [
            json!({ "type": "user", "message": { "content": "find the bug" } }),
            json!({ "type": "assistant", "message": { "content": [
                { "type": "thinking", "thinking": "hm" },
                { "type": "text", "text": " Looking. " },
                { "type": "tool_use", "name": "Bash", "input": { "command": "ls   -l\n/tmp" } },
            ] } }),
            json!({ "type": "user", "message": { "content": [
                { "type": "tool_result", "content": [{ "type": "text", "text": "x".repeat(600) }] },
            ] } }),
            json!({ "type": "summary" }),
        ];
        let mut text = lines.map(|l| l.to_string()).join("\n");
        text.push_str("\n{ half");
        let out = parse_transcript(&text, 300);
        assert_eq!(out.len(), 4);
        assert_eq!(
            serde_json::to_value(&out[2]).unwrap(),
            json!({ "kind": "tool", "name": "Bash", "summary": "ls -l /tmp" })
        );
        assert!(matches!(&out[3], Entry::Result { text } if text.chars().count() == 501));
        assert_eq!(parse_transcript(&text, 1).len(), 1);
    }

    #[test]
    fn reads_the_file_once_until_it_changes() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("agent-a.jsonl");
        std::fs::write(
            &file,
            "{\"type\":\"user\",\"message\":{\"content\":\"hi\"}}\n",
        )
        .unwrap();
        let first = read_transcript_file(&file, None).unwrap();
        assert!(first.changed && first.entries.len() == 1);
        let again = read_transcript_file(&file, Some(first.mtime as f64)).unwrap();
        assert!(!again.changed && again.entries.is_empty());
        assert!(read_transcript_file(&dir.path().join("none"), None).is_none());
    }
}
