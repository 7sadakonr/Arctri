//! The command history of a terminal as it is kept for the next start: port of `features/blocks/persist.ts`, in the
//! old app's form of a block (`src/shared/types/block.ts`), so either app reads what the other wrote.
use crate::terminal::blocks::{Block, Snapshot, Status, StyledLine};
use crate::terminal::paint::Style;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};
use arctri_core::types::{EnvRef, SessionInfo};
use serde_json::{json, Value};

const KEEP_BLOCKS: usize = 100;
/// A block whose output is bigger than this keeps its header only.
const KEEP_OUTPUT_CHARS: usize = 200_000;

const NAMED: [NamedColor; 16] = [
    NamedColor::Black,
    NamedColor::Red,
    NamedColor::Green,
    NamedColor::Yellow,
    NamedColor::Blue,
    NamedColor::Magenta,
    NamedColor::Cyan,
    NamedColor::White,
    NamedColor::BrightBlack,
    NamedColor::BrightRed,
    NamedColor::BrightGreen,
    NamedColor::BrightYellow,
    NamedColor::BrightBlue,
    NamedColor::BrightMagenta,
    NamedColor::BrightCyan,
    NamedColor::BrightWhite,
];

/// `p<index>`, `#rrggbb`, or nothing for the default.
fn color_text(color: Color) -> Value {
    match color {
        Color::Named(n) => NAMED
            .iter()
            .position(|c| *c == n)
            .map_or(Value::Null, |i| json!(format!("p{i}"))),
        Color::Indexed(i) => json!(format!("p{i}")),
        Color::Spec(c) => json!(format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)),
    }
}

fn color_of(value: &Value, default: NamedColor) -> Color {
    let fallback = Color::Named(default);
    let Some(text) = value.as_str() else {
        return fallback;
    };
    if let Some(i) = text.strip_prefix('p').and_then(|i| i.parse::<u8>().ok()) {
        return NAMED
            .get(i as usize)
            .map_or(Color::Indexed(i), |n| Color::Named(*n));
    }
    match text
        .strip_prefix('#')
        .filter(|h| h.len() == 6)
        .and_then(|h| u32::from_str_radix(h, 16).ok())
    {
        Some(v) => Color::Spec(Rgb {
            r: (v >> 16) as u8,
            g: (v >> 8) as u8,
            b: v as u8,
        }),
        None => fallback,
    }
}

const FLAGS: [(&str, Flags); 7] = [
    ("bold", Flags::BOLD),
    ("dim", Flags::DIM),
    ("italic", Flags::ITALIC),
    ("underline", Flags::ALL_UNDERLINES),
    ("inverse", Flags::INVERSE),
    ("strike", Flags::STRIKEOUT),
    ("invisible", Flags::HIDDEN),
];

fn pack_output(output: &Snapshot) -> Value {
    let chars: usize = output
        .lines
        .iter()
        .flat_map(|l| &l.runs)
        .map(|(t, _)| t.len())
        .sum();
    if chars > KEEP_OUTPUT_CHARS {
        return json!({ "lines": [], "styles": [], "truncated": true, "charCount": 0 });
    }
    let mut styles: Vec<Style> = Vec::new();
    let lines: Vec<Value> = output
        .lines
        .iter()
        .map(|line| {
            let runs: Vec<Value> = line
                .runs
                .iter()
                .map(|(text, style)| {
                    let at = styles.iter().position(|s| s == style).unwrap_or_else(|| {
                        styles.push(*style);
                        styles.len() - 1
                    });
                    json!({ "text": text, "style": at })
                })
                .collect();
            json!({ "runs": runs })
        })
        .collect();
    let styles: Vec<Value> = styles
        .iter()
        .map(|s| {
            let mut style = json!({ "fg": color_text(s.fg), "bg": color_text(s.bg) });
            for (name, flag) in FLAGS {
                style[name] = json!(s.flags.intersects(flag));
            }
            style
        })
        .collect();
    json!({ "lines": lines, "styles": styles, "truncated": output.truncated, "charCount": chars })
}

fn unpack_output(value: &Value) -> Snapshot {
    let styles: Vec<Style> = value["styles"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| {
            let mut flags = Flags::empty();
            for (name, flag) in FLAGS {
                if s[name] == true {
                    flags |= if name == "underline" {
                        Flags::UNDERLINE
                    } else {
                        flag
                    };
                }
            }
            Style {
                fg: color_of(&s["fg"], NamedColor::Foreground),
                bg: color_of(&s["bg"], NamedColor::Background),
                flags,
                selected: false,
            }
        })
        .collect();
    let lines = value["lines"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|line| StyledLine {
            runs: line["runs"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|run| {
                    let at = run["style"].as_u64().unwrap_or(0) as usize;
                    let style = styles.get(at).copied().unwrap_or_default();
                    Some((run["text"].as_str()?.to_string(), style))
                })
                .collect(),
        })
        .collect();
    Snapshot {
        lines,
        truncated: value["truncated"] == true,
    }
}

/// The newest blocks of one terminal, as text to store.
pub fn pack(blocks: &[Block], info: &SessionInfo) -> String {
    let from = blocks.len().saturating_sub(KEEP_BLOCKS);
    let list: Vec<Value> = blocks[from..]
        .iter()
        .map(|b| {
            let mut out = json!({
                "id": format!("{}:{}", info.id, b.id),
                "sessionId": info.id,
                "command": b.command,
                "env": info.env,
                "shell": info.shell,
                "status": match b.status {
                    Status::Running => "running",
                    Status::Success => "success",
                    Status::Failed => "failed",
                    Status::Interrupted => "interrupted",
                    Status::Unknown => "unknown",
                },
                "startedAt": b.started_at,
                "usedAltScreen": b.used_alt_screen,
                "output": pack_output(&b.output),
                "collapsed": b.collapsed,
            });
            if let Some(code) = b.exit_code {
                out["exitCode"] = json!(code);
            }
            if let Some(at) = b.ended_at {
                out["endedAt"] = json!(at);
            }
            if let Some(path) = &b.cwd {
                out["cwd"] = match &info.env {
                    EnvRef::Wsl { distro } => {
                        json!({ "env": "wsl", "distro": distro, "path": path })
                    }
                    EnvRef::Windows => json!({ "env": "windows", "path": path }),
                    _ => json!({ "env": "local", "path": path }),
                };
            }
            out
        })
        .collect();
    Value::Array(list).to_string()
}

/// Stored blocks, numbered from 1. A command still running when it was stored cannot be followed any more: in a new
/// terminal it did not finish; in the same one its outcome is unknown.
pub fn unpack(json: &str, same_process: bool) -> Vec<Block> {
    let Ok(Value::Array(list)) = serde_json::from_str(json) else {
        return Vec::new();
    };
    let kept = list
        .iter()
        .filter(|b| b["id"].is_string() && b["command"].is_string());
    kept.zip(1..)
        .map(|(b, id)| Block {
            id,
            command: b["command"].as_str().unwrap_or_default().to_string(),
            cwd: b["cwd"]["path"].as_str().map(str::to_string),
            status: match b["status"].as_str() {
                Some("success") => Status::Success,
                Some("failed") => Status::Failed,
                Some("interrupted") => Status::Interrupted,
                Some("running") if !same_process => Status::Interrupted,
                _ => Status::Unknown,
            },
            exit_code: b["exitCode"].as_i64(),
            started_at: b["startedAt"].as_i64().unwrap_or(0),
            ended_at: b["endedAt"].as_i64(),
            used_alt_screen: b["usedAltScreen"] == true,
            output: unpack_output(&b["output"]),
            collapsed: true,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info() -> SessionInfo {
        serde_json::from_value(json!({
            "id": "a", "title": "zsh", "titleSource": "auto", "profileId": "zsh", "env": { "kind": "local" },
            "shell": "zsh", "kind": "shell", "presentation": "blocks", "integration": "active", "phase": "editing",
            "pid": 1, "state": "running", "nonce": "n", "createdAt": 0
        }))
        .unwrap()
    }

    #[test]
    fn keeps_text_colours_and_status_and_interrupts_what_was_running() {
        let red = Style {
            fg: Color::Named(NamedColor::Red),
            bg: Color::Spec(Rgb { r: 1, g: 2, b: 3 }),
            flags: Flags::BOLD,
            selected: false,
        };
        let block = Block {
            id: 9,
            command: "echo ไทย".into(),
            cwd: Some("/p".into()),
            status: Status::Running,
            exit_code: None,
            started_at: 5,
            ended_at: None,
            used_alt_screen: false,
            output: Snapshot {
                lines: vec![StyledLine {
                    runs: vec![("ไทย".into(), red), (" x".into(), Style::default())],
                }],
                truncated: false,
            },
            collapsed: false,
        };
        let text = pack(std::slice::from_ref(&block), &info());
        let back = unpack(&text, false);
        assert_eq!((back[0].id, back[0].status), (1, Status::Interrupted));
        assert_eq!(back[0].command, "echo ไทย");
        assert_eq!(back[0].output, block.output);
        assert_eq!(unpack(&text, true)[0].status, Status::Unknown);
        assert!(unpack("{", false).is_empty());
    }
}
