//! What the old terminal did with input and output beyond the grid: Thai Backspace in programs that would take a
//! whole cluster, and the two escape sequences with which agent CLIs ask for attention.

fn is_base(c: char) -> bool {
    matches!(c, '\u{e01}'..='\u{e30}' | '\u{e32}' | '\u{e33}' | '\u{e40}'..='\u{e46}')
}

fn is_mark(c: char) -> bool {
    matches!(c, '\u{e31}' | '\u{e34}'..='\u{e3a}' | '\u{e47}'..='\u{e4e}')
}

/// The byte where the cluster at the end of `text` starts, when it is a consonant or vowel followed by marks.
fn cluster_tail(text: &str) -> Option<usize> {
    let mut marks = 0;
    for (i, c) in text.char_indices().rev() {
        if is_mark(c) {
            marks += 1;
        } else {
            return (marks > 0 && is_base(c)).then_some(i);
        }
    }
    None
}

/// What to type again after a Backspace that takes all of `cluster`, so that only its last mark goes.
pub fn cluster_keeps(cluster: &str) -> Option<String> {
    (cluster_tail(cluster) == Some(0)).then(|| {
        let mut keeps = cluster.to_string();
        keeps.pop();
        keeps
    })
}

/// Follows what was typed into a program that draws its own input line (an agent CLI), because the screen does not
/// say where its caret is. It stops answering as soon as the text could have changed some other way, until the line
/// is sent or cleared.
#[derive(Default)]
pub struct ThaiInput {
    text: String,
    lost: bool,
}

impl ThaiInput {
    /// Everything the terminal sends to the program.
    pub fn feed(&mut self, data: &str) {
        if data == "\x1b[I" || data == "\x1b[O" {
            return;
        }
        if data.contains(['\r', '\n', '\x03', '\x04', '\x15']) {
            self.text.clear();
            self.lost = false;
        } else if data == "\x7f" {
            match cluster_tail(&self.text) {
                Some(at) => self.text.truncate(at),
                None => {
                    self.text.pop();
                }
            }
        } else if data.chars().any(char::is_control) {
            self.lost = true;
        } else {
            self.text.push_str(data);
            // only the end is ever looked at
            if self.text.len() > 4096 {
                let mut cut = self.text.len() - 1024;
                while !self.text.is_char_boundary(cut) {
                    cut += 1;
                }
                self.text.drain(..cut);
            }
        }
    }

    /// The text to send after the Backspace; `None` when Backspace should pass as it is.
    pub fn backspace(&mut self) -> Option<String> {
        if self.lost {
            return None;
        }
        let at = cluster_tail(&self.text)?;
        let keeps = cluster_keeps(&self.text[at..])?;
        self.text.truncate(at);
        self.text.push_str(&keeps);
        Some(keeps)
    }
}

/// Whether output holds OSC 9 (a message, not the `9;4` progress report) or OSC 777 `notify`.
pub fn asks_attention(output: &str) -> bool {
    let message = |rest: &str| {
        let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        !(digits > 0 && rest[digits..].starts_with([';', '\x07', '\x1b']))
    };
    output
        .split("\x1b]")
        .skip(1)
        .any(|osc| osc.starts_with("777;notify;") || osc.strip_prefix("9;").is_some_and(message))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backspace_takes_one_mark_of_a_thai_cluster() {
        let mut input = ThaiInput::default();
        input.feed("ที่");
        assert_eq!(input.backspace().as_deref(), Some("ที"));
        input.feed("\x7f"); // the Backspace that was sent in front of the retyped text
        input.feed("ที");
        assert_eq!(input.backspace().as_deref(), Some("ท"));
    }

    #[test]
    fn it_stays_quiet_after_the_caret_moved_until_the_line_is_sent() {
        let mut input = ThaiInput::default();
        input.feed("กิ");
        input.feed("\x1b[D");
        assert_eq!(input.backspace(), None);
        input.feed("\r");
        input.feed("กิ");
        assert_eq!(input.backspace().as_deref(), Some("ก"));
    }

    #[test]
    fn only_messages_ask_for_attention() {
        assert!(asks_attention("a\x1b]9;done\x07"));
        assert!(asks_attention("\x1b]777;notify;t;b\x1b\\"));
        assert!(!asks_attention("\x1b]9;4;1;50\x07"));
        assert!(!asks_attention("\x1b]0;title\x07"));
    }
}
