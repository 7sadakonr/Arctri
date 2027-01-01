//! What a terminal shows, kept without a window so it can be drawn again (the headless xterm of Electron's daemon).

/// Lines of history kept per terminal.
pub const SCROLLBACK: usize = 5000;

pub struct Screen(vt100::Parser);

impl Screen {
    pub fn new(rows: u16, cols: u16) -> Self {
        Self(vt100::Parser::new(rows.max(1), cols.max(2), SCROLLBACK))
    }

    pub fn write(&mut self, data: &str) {
        self.0.process(data.as_bytes());
    }

    pub fn resize(&mut self, rows: u16, cols: u16) {
        self.0.screen_mut().set_size(rows.max(1), cols.max(2));
    }

    /// The lines that have scrolled off the top, as they were drawn.
    fn history(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        let (rows, cols) = self.0.screen().size();
        self.0.screen_mut().set_scrollback(usize::MAX);
        let mut left = self.0.screen().scrollback();
        while left > 0 {
            self.0.screen_mut().set_scrollback(left);
            let take = left.min(usize::from(rows));
            let screen = self.0.screen();
            for (i, row) in screen.rows_formatted(0, cols).take(take).enumerate() {
                out.extend_from_slice(b"\x1b[m");
                out.extend(row);
                // a line that wrapped goes on by itself
                if !screen.row_wrapped(i as u16) {
                    out.extend_from_slice(b"\x1b[m\r\n");
                }
            }
            left -= take;
        }
        self.0.screen_mut().set_scrollback(0);
        out
    }

    /// Escape sequences that draw the history, the screen and its input modes on an empty terminal.
    pub fn serialize(&mut self) -> String {
        let alternate = self.0.screen().alternate_screen();
        if alternate {
            // the history belongs to the normal screen: look at it, then come back
            self.0.process(b"\x1b[?47l");
        }
        let mut out = self.history();
        if !out.is_empty() {
            // push all of it above what is drawn next, which clears the screen first
            let rows = self.0.screen().size().0;
            out.extend("\r\n".repeat(usize::from(rows.saturating_sub(1))).bytes());
        }
        if alternate {
            out.extend(self.0.screen().state_formatted());
            out.extend_from_slice(b"\x1b[?1049h");
            self.0.process(b"\x1b[?47h");
        }
        out.extend(self.0.screen().state_formatted());
        String::from_utf8_lossy(&out).into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn redrawn(screen: &mut Screen, rows: u16, cols: u16) -> vt100::Parser {
        let mut other = vt100::Parser::new(rows, cols, SCROLLBACK);
        other.process(screen.serialize().as_bytes());
        other
    }

    fn all_text(p: &mut vt100::Parser) -> Vec<String> {
        let (rows, cols) = p.screen().size();
        p.screen_mut().set_scrollback(usize::MAX);
        let mut left = p.screen().scrollback();
        let mut out = Vec::new();
        while left > 0 {
            p.screen_mut().set_scrollback(left);
            let take = left.min(usize::from(rows));
            out.extend(p.screen().rows(0, cols).take(take));
            left -= take;
        }
        p.screen_mut().set_scrollback(0);
        out.extend(p.screen().rows(0, cols));
        out.retain(|l| !l.is_empty());
        out
    }

    #[test]
    fn draws_history_colours_and_wrapped_lines_again() {
        let mut s = Screen::new(5, 20);
        for i in 0..40 {
            s.write(&format!("\x1b[31mline {i}\x1b[m ภาษาไทย\r\n"));
        }
        s.write(&"w".repeat(50));
        s.write("\r\n$ ");
        let mut again = redrawn(&mut s, 5, 20);
        let mut before = vt100::Parser::new(5, 20, SCROLLBACK);
        std::mem::swap(&mut before, &mut s.0);
        assert_eq!(all_text(&mut again), all_text(&mut before));
        assert_eq!(
            again.screen().cursor_position(),
            before.screen().cursor_position()
        );
    }

    #[test]
    fn keeps_the_alternate_screen_of_a_full_screen_program() {
        let mut s = Screen::new(5, 20);
        for i in 0..10 {
            s.write(&format!("old {i}\r\n"));
        }
        s.write("\x1b[?1049h\x1b[H\x1b[2Jfull screen");
        let mut again = redrawn(&mut s, 5, 20);
        assert!(again.screen().alternate_screen());
        assert_eq!(again.screen().contents(), "full screen");
        again.process(b"\x1b[?1049l");
        assert_eq!(all_text(&mut again)[0], "old 0");
        // and the daemon's own screen is as it was
        assert!(s.0.screen().alternate_screen());
        assert_eq!(s.0.screen().contents(), "full screen");
    }
}
