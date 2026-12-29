//! Keys that are not text, encoded as xterm does. Text (Thai, dead keys, IME) arrives through the platform's input handler.
use alacritty_terminal::term::TermMode;
use gpui::Keystroke;

/// The bytes for a key press, or `None` when the platform's text input should produce the text.
pub fn encode(k: &Keystroke, mode: TermMode) -> Option<Vec<u8>> {
    let m = k.modifiers;
    if m.platform {
        return None; // Cmd chords belong to the app
    }
    // xterm's modifier parameter
    let param = 1 + u8::from(m.shift) + 2 * u8::from(m.alt) + 4 * u8::from(m.control);
    let cursor = |end: char| {
        if param > 1 {
            format!("\x1b[1;{param}{end}")
        } else if mode.contains(TermMode::APP_CURSOR) {
            format!("\x1bO{end}")
        } else {
            format!("\x1b[{end}")
        }
    };
    let tilde = |code: u8| {
        if param > 1 {
            format!("\x1b[{code};{param}~")
        } else {
            format!("\x1b[{code}~")
        }
    };
    let function = |end: char| {
        if param > 1 {
            format!("\x1b[1;{param}{end}")
        } else {
            format!("\x1bO{end}")
        }
    };
    let esc = |s: &str| {
        if m.alt {
            format!("\x1b{s}")
        } else {
            s.to_string()
        }
    };
    let out = match k.key.as_str() {
        "enter" => esc("\r"),
        "backspace" => esc(if m.control { "\x08" } else { "\x7f" }),
        "tab" if m.shift => "\x1b[Z".into(),
        "tab" => "\t".into(),
        "escape" => esc("\x1b"),
        "up" => cursor('A'),
        "down" => cursor('B'),
        "right" => cursor('C'),
        "left" => cursor('D'),
        "home" => cursor('H'),
        "end" => cursor('F'),
        "insert" => tilde(2),
        "delete" => tilde(3),
        "pageup" => tilde(5),
        "pagedown" => tilde(6),
        "f1" => function('P'),
        "f2" => function('Q'),
        "f3" => function('R'),
        "f4" => function('S'),
        "f5" => tilde(15),
        "f6" => tilde(17),
        "f7" => tilde(18),
        "f8" => tilde(19),
        "f9" => tilde(20),
        "f10" => tilde(21),
        "f11" => tilde(23),
        "f12" => tilde(24),
        // `key` is the ASCII key even on a Thai layout, so Ctrl+C works there too
        key if m.control => {
            let byte = match key.as_bytes() {
                [c @ (b'a'..=b'z' | b'[' | b'\\' | b']')] => c & 0x1f,
                _ if key == "space" => 0,
                _ => return None,
            };
            return Some(if m.alt { vec![0x1b, byte] } else { vec![byte] });
        }
        _ => return None,
    };
    Some(out.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enc(chord: &'static str, mode: TermMode) -> Option<String> {
        encode(&Keystroke::parse(chord).unwrap(), mode).map(|b| String::from_utf8(b).unwrap())
    }

    #[test]
    fn special_keys_and_control_chords() {
        let n = TermMode::empty();
        assert_eq!(enc("enter", n).as_deref(), Some("\r"));
        assert_eq!(enc("backspace", n).as_deref(), Some("\x7f"));
        assert_eq!(enc("alt-backspace", n).as_deref(), Some("\x1b\x7f"));
        assert_eq!(enc("up", n).as_deref(), Some("\x1b[A"));
        assert_eq!(enc("up", TermMode::APP_CURSOR).as_deref(), Some("\x1bOA"));
        assert_eq!(enc("ctrl-right", n).as_deref(), Some("\x1b[1;5C"));
        assert_eq!(enc("shift-tab", n).as_deref(), Some("\x1b[Z"));
        assert_eq!(enc("ctrl-c", n).as_deref(), Some("\x03"));
        assert_eq!(enc("cmd-c", n), None);
        assert_eq!(enc("a", n), None);
    }
}
