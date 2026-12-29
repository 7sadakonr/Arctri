//! `src/shared/osc`: the streaming OSC extractor and Arctri's shell integration protocol.
//!
//!  - OSC 133;A|B|C|D[;exit];aid=<nonce>   FinalTerm-compatible prompt marks
//!  - OSC 6973;<nonce>;hello;<shell>;<version>;<blocks 0|1>
//!  - OSC 6973;<nonce>;cmd;<commandId>;<base64 command>[;<base64 command with aliases expanded>]
//!  - OSC 6973;<nonce>;cwd;<base64 path>
//!  - OSC 6973;<nonce>;cwdp;<plain path>   (cmd.exe)
//!
//! Anything without the session nonce is ignored (a `cat`-ed file must not forge events).

use crate::types::ShellKind;
use crate::util::{b64_decode_text, head_utf16};

pub const OSC_MARK: u32 = 133;
pub const OSC_ARCTRI: u32 = 6973;
/// OSC 7501;nonce=<nonce>;state=working|blocked|done|idle[;msg=<percent-encoded text>]: an agent reports its status.
pub const OSC_AGENT_STATUS: u32 = 7501;

const MAX_PAYLOAD: usize = 64 * 1024;
pub const MAX_REPORT_MESSAGE: usize = 200;

#[derive(Debug, PartialEq, Eq)]
pub struct OscToken {
    pub id: u32,
    pub payload: String,
}

#[derive(Default, Clone, Copy, PartialEq)]
enum State {
    #[default]
    Ground,
    Esc,
    Osc,
    OscEsc,
}

/// Only observes the stream; sequences split across chunks are handled.
#[derive(Default)]
pub struct OscTokenizer {
    state: State,
    buf: String,
}

impl OscTokenizer {
    pub fn push(&mut self, chunk: &str) -> Vec<OscToken> {
        let mut out = Vec::new();
        for c in chunk.chars() {
            match self.state {
                State::Ground => {
                    if c == '\x1b' {
                        self.state = State::Esc;
                    }
                }
                State::Esc => match c {
                    ']' => {
                        self.state = State::Osc;
                        self.buf.clear();
                    }
                    '\x1b' => {}
                    _ => self.state = State::Ground,
                },
                State::Osc => match c {
                    '\x07' => self.finish(&mut out),
                    '\x1b' => self.state = State::OscEsc,
                    _ => {
                        self.buf.push(c);
                        if self.buf.len() > MAX_PAYLOAD {
                            self.reset();
                        }
                    }
                },
                State::OscEsc => {
                    if c == '\\' {
                        self.finish(&mut out);
                    } else {
                        // aborted OSC; ESC starts a new sequence
                        self.state = if c == ']' { State::Osc } else { State::Ground };
                        self.buf.clear();
                    }
                }
            }
        }
        out
    }

    fn finish(&mut self, out: &mut Vec<OscToken>) {
        let (id, payload) = match self.buf.split_once(';') {
            Some((a, b)) => (a, b),
            None => (self.buf.as_str(), ""),
        };
        if !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) {
            if let Ok(id) = id.parse() {
                out.push(OscToken {
                    id,
                    payload: payload.to_string(),
                });
            }
        }
        self.reset();
    }

    fn reset(&mut self) {
        self.state = State::Ground;
        self.buf.clear();
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellEvent {
    Hello {
        shell: ShellKind,
        version: String,
        blocks: bool,
    },
    PromptStart,
    InputStart,
    CommandLine {
        command_id: i64,
        text: String,
        expanded: Option<String>,
    },
    Executed,
    Finished {
        exit_code: Option<i64>,
    },
    Cwd {
        path: String,
    },
}

fn shell_of(s: &str) -> ShellKind {
    match s {
        "pwsh" => ShellKind::Pwsh,
        "powershell" => ShellKind::Powershell,
        "cmd" => ShellKind::Cmd,
        "bash" => ShellKind::Bash,
        "zsh" => ShellKind::Zsh,
        _ => ShellKind::Other,
    }
}

pub fn parse_osc(id: u32, payload: &str, nonce: &str) -> Option<ShellEvent> {
    if nonce.is_empty() {
        return None;
    }
    let parts: Vec<&str> = payload.split(';').collect();
    if id == OSC_MARK {
        let aid = parts.iter().find(|p| p.starts_with("aid="))?;
        if aid[4..] != *nonce {
            return None;
        }
        let rest: Vec<&str> = parts
            .iter()
            .filter(|p| !p.starts_with("aid="))
            .copied()
            .collect();
        return match *rest.first()? {
            "A" => Some(ShellEvent::PromptStart),
            "B" => Some(ShellEvent::InputStart),
            "C" => Some(ShellEvent::Executed),
            "D" => Some(ShellEvent::Finished {
                exit_code: rest.get(1).and_then(|c| {
                    let digits = c.strip_prefix('-').unwrap_or(c);
                    let numeric = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
                    numeric.then(|| c.parse().ok()).flatten()
                }),
            }),
            _ => None,
        };
    }
    if id != OSC_ARCTRI || parts.first() != Some(&nonce) {
        return None;
    }
    let at = |i: usize| parts.get(i).copied().unwrap_or("");
    match at(1) {
        "hello" => Some(ShellEvent::Hello {
            shell: shell_of(at(2)),
            version: at(3).to_string(),
            blocks: at(4) == "1",
        }),
        "cmd" => {
            let command_id = at(2).parse().ok()?;
            let expanded = b64_decode_text(at(4));
            Some(ShellEvent::CommandLine {
                command_id,
                text: b64_decode_text(at(3)),
                expanded: (!expanded.is_empty()).then_some(expanded),
            })
        }
        "cwd" => Some(ShellEvent::Cwd {
            path: b64_decode_text(at(2)),
        }),
        // plain path, used by cmd.exe PROMPT which cannot base64
        "cwdp" => Some(ShellEvent::Cwd {
            path: parts.get(2..).map(|p| p.join(";")).unwrap_or_default(),
        }),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportedState {
    Working,
    Blocked,
    Done,
    Idle,
}

impl ReportedState {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "working" => Some(Self::Working),
            "blocked" => Some(Self::Blocked),
            "done" => Some(Self::Done),
            "idle" => Some(Self::Idle),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Blocked => "blocked",
            Self::Done => "done",
            Self::Idle => "idle",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentReport {
    pub state: ReportedState,
    pub message: Option<String>,
}

/// Cleans a free-text status line: single line, no control characters, bounded.
pub fn clean_report_message(raw: &str) -> Option<String> {
    let t: String = raw
        .chars()
        .map(|c| if c.is_ascii_control() { ' ' } else { c })
        .collect();
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    (!t.is_empty()).then(|| head_utf16(&t, MAX_REPORT_MESSAGE).to_string())
}

/// `decodeURIComponent`: `None` for a broken escape or bytes that are not UTF-8.
pub fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = b.get(i + 1..i + 3)?;
            if !hex.iter().all(u8::is_ascii_hexdigit) {
                return None;
            }
            out.push(u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Parses the payload of OSC 7501. Without the tab's nonce it is ignored.
pub fn parse_agent_report(payload: &str, nonce: &str) -> Option<AgentReport> {
    if nonce.is_empty() {
        return None;
    }
    let mut saw_nonce = false;
    let mut state = None;
    let mut message = None;
    for part in payload.split(';') {
        let Some((k, v)) = part.split_once('=') else {
            continue;
        };
        match k {
            "nonce" => saw_nonce = v == nonce,
            "state" => state = ReportedState::parse(v),
            "msg" => message = percent_decode(v).and_then(|m| clean_report_message(&m)),
            _ => {}
        }
    }
    let state = state?;
    saw_nonce.then_some(AgentReport { state, message })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::b64_encode;

    #[test]
    fn extracts_sequences_split_across_chunks() {
        let mut t = OscTokenizer::default();
        assert!(t.push("a\x1b]0;ti").is_empty());
        assert!(t.push("tle\x1b").is_empty());
        let out = t.push("\\b\x1b]133;A\x07");
        assert_eq!(out.len(), 2);
        assert_eq!((out[0].id, out[0].payload.as_str()), (0, "title"));
        assert_eq!((out[1].id, out[1].payload.as_str()), (133, "A"));
    }

    #[test]
    fn drops_oversized_and_non_numeric_sequences() {
        let mut t = OscTokenizer::default();
        let big = format!("\x1b]1;{}\x07", "x".repeat(MAX_PAYLOAD + 1));
        assert!(t.push(&big).is_empty());
        assert!(t.push("\x1b]abc;1\x07").is_empty());
        assert_eq!(t.push("\x1b]7\x07")[0].id, 7);
    }

    #[test]
    fn reads_events_only_with_the_nonce() {
        assert_eq!(
            parse_osc(133, "D;-1;aid=n", "n"),
            Some(ShellEvent::Finished {
                exit_code: Some(-1)
            })
        );
        assert_eq!(parse_osc(133, "A;aid=evil", "n"), None);
        assert_eq!(parse_osc(133, "A", "n"), None);
        assert_eq!(parse_osc(6973, "evil;hello;bash;5;1", "n"), None);
        let cmd = format!("n;cmd;3;{}", b64_encode("ls ผู้ใช้".as_bytes()));
        assert_eq!(
            parse_osc(6973, &cmd, "n"),
            Some(ShellEvent::CommandLine {
                command_id: 3,
                text: "ls ผู้ใช้".into(),
                expanded: None
            })
        );
        assert_eq!(
            parse_osc(6973, "n;cwdp;C:\\a;b", "n"),
            Some(ShellEvent::Cwd {
                path: "C:\\a;b".into()
            })
        );
    }

    #[test]
    fn reads_agent_reports() {
        assert_eq!(
            parse_agent_report("nonce=n;state=blocked;msg=need%20OK", "n"),
            Some(AgentReport {
                state: ReportedState::Blocked,
                message: Some("need OK".into())
            })
        );
        assert_eq!(parse_agent_report("state=blocked", "n"), None);
        let broken = parse_agent_report("nonce=n;state=done;msg=%zz", "n").unwrap();
        assert_eq!(broken.message, None);
    }
}
