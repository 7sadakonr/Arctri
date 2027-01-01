//! Rows of styled cells and how they are drawn: the live grid and the output in command blocks share this.
use std::borrow::Cow;

use super::boxdraw;
use super::theme::TermTheme;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, NamedColor};
use gpui::{
    fill, point, px, rgb, size, App, Bounds, ContentMask, Font, FontStyle, Pixels, Point,
    SharedString, Size, StrikethroughStyle, TextAlign, TextRun, UnderlineStyle, Window,
};

/// How a cell looks, in the program's terms: the theme is applied when drawing, so output follows a theme change.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Style {
    pub fg: Color,
    pub bg: Color,
    pub flags: Flags,
    pub selected: bool,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            fg: Color::Named(NamedColor::Foreground),
            bg: Color::Named(NamedColor::Background),
            flags: Flags::empty(),
            selected: false,
        }
    }
}

/// The flags that change how a cell is drawn.
pub const DRAWN: Flags = Flags::BOLD
    .union(Flags::DIM)
    .union(Flags::ITALIC)
    .union(Flags::INVERSE)
    .union(Flags::HIDDEN)
    .union(Flags::STRIKEOUT)
    .union(Flags::ALL_UNDERLINES);

impl Style {
    /// Whether the cell shows a background of its own.
    pub fn filled(&self) -> bool {
        self.selected
            || self.flags.contains(Flags::INVERSE)
            || self.bg != Color::Named(NamedColor::Background)
    }

    fn lined(&self) -> bool {
        self.flags
            .intersects(Flags::ALL_UNDERLINES | Flags::STRIKEOUT)
    }

    /// (text colour, background colour)
    fn colors(&self, theme: &TermTheme, overrides: &Colors) -> (u32, u32) {
        let bold = self.flags.contains(Flags::BOLD);
        let mut fg = theme.resolve(self.fg, overrides, bold);
        let mut bg = theme.resolve(self.bg, overrides, false);
        if self.flags.contains(Flags::DIM) {
            fg = theme.dim(fg);
        }
        if self.flags.contains(Flags::INVERSE) {
            std::mem::swap(&mut fg, &mut bg);
        }
        if self.selected {
            bg = theme.selection;
        }
        (fg, bg)
    }
}

/// The characters of one cell that are shaped. Written text stacks a few marks; a program can send any number, and
/// every frame would shape all of them.
const MAX_SHAPED: usize = 16;

/// What is drawn of a cell's text. The row keeps all of it, so that a selection copies what was printed.
fn shaped(text: &str) -> Cow<'_, str> {
    let Some((end, _)) = text.char_indices().nth(MAX_SHAPED) else {
        return Cow::Borrowed(text);
    };
    let mut kept = text[..end].to_string();
    // a SARA AM drawn with its consonant comes after the marks
    if text.ends_with('\u{e33}') {
        kept.push('\u{e33}');
    }
    Cow::Owned(kept)
}

/// Text drawn with one shaping call: a stretch of ASCII, or a single other cell with its combining marks.
#[derive(Clone, Debug)]
pub struct Piece {
    pub col: usize,
    pub text: String,
    pub style: Style,
    pub ascii: bool,
    /// How many cells the text covers.
    pub cells: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Row {
    /// (col, cells, style) of the cells that have a background.
    pub backgrounds: Vec<(usize, usize, Style)>,
    pub pieces: Vec<Piece>,
}

impl Row {
    /// The pieces that can put ink in the cell at `col`: its own, and a neighbour that reaches over, as the ring
    /// of SARA AM does into the cell of its consonant.
    fn touching(&self, col: usize) -> impl Iterator<Item = &Piece> {
        self.pieces
            .iter()
            .filter(move |p| p.col <= col + 1 && col <= p.col + p.cells)
    }

    /// Adds the cell at `col`, `width` cells wide. Cells must come in order.
    pub fn push(&mut self, col: usize, c: char, zerowidth: &[char], style: Style, width: usize) {
        if style.filled() {
            match self.backgrounds.last_mut() {
                Some((at, n, last)) if *at + *n == col && *last == style => *n += width,
                _ => self.backgrounds.push((col, width, style)),
            }
        }
        if style.flags.contains(Flags::HIDDEN) {
            return;
        }
        if c == ' ' && zerowidth.is_empty() && !style.lined() {
            return;
        }
        let ascii = c.is_ascii() && zerowidth.is_empty();
        if ascii {
            if let Some(last) = self.pieces.last_mut() {
                if last.ascii && last.col + last.cells == col && last.style == style {
                    last.text.push(c);
                    last.cells += 1;
                    return;
                }
            }
        }
        // SARA AM is shaped with its consonant, so that a tone mark there goes above the nikhahit and not under it
        if c == '\u{e33}' {
            if let Some(last) = self.pieces.last_mut() {
                if !last.ascii && last.col + 1 == col && last.style == style {
                    last.text.push(c);
                    last.cells += 1;
                    return;
                }
            }
        }
        let mut text = String::from(if c == '\t' { ' ' } else { c });
        text.extend(zerowidth);
        self.pieces.push(Piece {
            col,
            text,
            style,
            ascii,
            cells: width,
        });
    }
}

/// Columns are fixed and Thai letters are not all one width, so a narrow one leaves room in its cell. This is the
/// share of that room that goes before it; `None` for text that is not Thai. A vowel written before its consonant
/// leans on the consonant to its right, one written after leans left, the rest sit in the middle: the room then
/// falls between syllables.
fn thai_align(text: &str) -> Option<f32> {
    let first = text.chars().next()?;
    if !('\u{e00}'..='\u{e7f}').contains(&first) {
        return None;
    }
    Some(match first {
        // เ แ โ ใ ไ
        '\u{e40}'..='\u{e44}' => 1.0,
        // ะ า ำ ๅ, and a consonant drawn together with its SARA AM
        '\u{e30}' | '\u{e32}' | '\u{e33}' | '\u{e45}' => 0.0,
        _ if text.ends_with('\u{e33}') => 0.0,
        _ => 0.5,
    })
}

/// Where and how rows are drawn.
pub struct Painter<'a> {
    pub theme: TermTheme,
    pub colors: &'a Colors,
    pub cell: Size<Pixels>,
    pub font_size: Pixels,
}

impl Painter<'_> {
    /// Draws one row with its left end at `origin`.
    pub fn row(&self, row: &Row, origin: Point<Pixels>, window: &mut Window, cx: &mut App) {
        let cell = self.cell;
        let at = |col: usize| origin + point(cell.width * col as f32, px(0.0));
        for &(col, cells, style) in &row.backgrounds {
            let area = size(cell.width * cells as f32, cell.height);
            let color = style.colors(&self.theme, self.colors).1;
            window.paint_quad(fill(Bounds::new(at(col), area), rgb(color)));
        }
        for piece in &row.pieces {
            let color = piece.style.colors(&self.theme, self.colors).0;
            self.piece(piece, color, origin, window, cx);
        }
    }

    fn piece(
        &self,
        piece: &Piece,
        color: u32,
        origin: Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let at = origin + point(self.cell.width * piece.col as f32, px(0.0));
        match piece.text.chars().next() {
            Some(c) if !piece.ascii && boxdraw::is_drawn(c) => {
                let area = Bounds::new(at, self.cell);
                boxdraw::draw(c, area, rgb(color).into(), window);
            }
            _ => self.text(
                &if piece.ascii {
                    Cow::Borrowed(piece.text.as_str())
                } else {
                    shaped(&piece.text)
                },
                piece.style.flags,
                color,
                at,
                (!piece.ascii).then_some(piece.cells),
                window,
                cx,
            ),
        }
    }

    /// Draws again, in `color`, what shows inside the cell at `col` of the row at `origin`: the text of a block
    /// cursor. Whole shapes are drawn and cut to the cell, so that a mark shared with a neighbouring cell stays whole.
    pub fn inside(
        &self,
        row: &Row,
        col: usize,
        color: u32,
        origin: Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let at = origin + point(self.cell.width * col as f32, px(0.0));
        let mask = ContentMask {
            bounds: Bounds::new(at, self.cell),
        };
        window.with_content_mask(Some(mask), |window| {
            for piece in row.touching(col) {
                self.piece(piece, color, origin, window, cx);
            }
        });
    }

    /// `cells`: the room a cluster that is not ASCII must fit into; `None` lays the text out on the cell grid.
    #[allow(clippy::too_many_arguments)]
    pub fn text(
        &self,
        text: &str,
        flags: Flags,
        color: u32,
        origin: Point<Pixels>,
        cells: Option<usize>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let cell = self.cell;
        let mut font: Font = if flags.contains(Flags::BOLD) {
            crate::fonts::bold_font()
        } else {
            crate::fonts::terminal_font()
        };
        if flags.contains(Flags::ITALIC) {
            font.style = FontStyle::Italic;
        }
        let color = rgb(color).into();
        let run = TextRun {
            len: text.len(),
            font,
            color,
            background_color: None,
            underline: flags
                .intersects(Flags::ALL_UNDERLINES)
                .then_some(UnderlineStyle {
                    color: Some(color),
                    thickness: px(1.0),
                    wavy: false,
                }),
            strikethrough: flags
                .contains(Flags::STRIKEOUT)
                .then_some(StrikethroughStyle {
                    color: Some(color),
                    thickness: px(1.0),
                }),
        };
        let text = SharedString::from(text.to_string());
        let shape = |size: Pixels, run: TextRun, window: &mut Window| {
            let grid = cells.is_none().then_some(cell.width);
            window
                .text_system()
                .shape_line(text.clone(), size, &[run], grid)
        };
        let mut size = self.font_size;
        // Thai letters are wider than a cell of the monospace face. They are all drawn at one smaller size, the one
        // at which an ordinary consonant fits, so that a word does not change size from letter to letter.
        if cells.is_some() && text.starts_with(|c| ('\u{e00}'..='\u{e7f}').contains(&c)) {
            let consonant = TextRun {
                len: 'ก'.len_utf8(),
                ..run.clone()
            };
            let width = window
                .text_system()
                .shape_line("ก".into(), size, &[consonant], None)
                .width;
            size *= (cell.width / width).min(1.0);
        }
        let mut line = shape(size, run.clone(), window);
        // what is still much wider than its cells (the widest letters, a symbol from a fallback face) is shrunk
        if let Some(cells) = cells {
            let room = cell.width * cells as f32;
            if line.width > room * 1.25 {
                line = shape(size * (room * 1.25 / line.width), run, window);
            }
        }
        let mut origin = origin;
        if let Some(cells) = cells {
            if let Some(share) = thai_align(&text) {
                let spare = cell.width * cells as f32 - line.width;
                origin.x += spare.max(px(0.0)) * share;
            }
        }
        if let Err(e) = line.paint(origin, cell.height, TextAlign::Left, None, window, cx) {
            eprintln!("could not draw text: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(text: &str) -> Row {
        let mut row = Row::default();
        for (col, c) in text.chars().enumerate() {
            row.push(col, c, &[], Style::default(), 1);
        }
        row
    }

    #[test]
    fn a_cursor_redraws_every_piece_that_reaches_into_its_cell() {
        let texts =
            |row: &Row, col| -> Vec<String> { row.touching(col).map(|p| p.text.clone()).collect() };
        // SARA AM drawn with its consonant: both cells redraw the pair
        let joined = row("นำ");
        assert_eq!(texts(&joined, 0), ["นำ"]);
        assert_eq!(texts(&joined, 1), ["นำ"]);
        // in two colours they are two pieces, and the ring of the second lies over the first
        let mut split = Row::default();
        split.push(0, 'น', &[], Style::default(), 1);
        let red = Style {
            fg: Color::Named(NamedColor::Red),
            ..Style::default()
        };
        split.push(1, 'ำ', &[], red, 1);
        assert_eq!(texts(&split, 0), ["น", "ำ"]);
        assert_eq!(texts(&split, 1), ["น", "ำ"]);
        assert!(texts(&split, 4).is_empty());
    }

    #[test]
    fn marks_piled_on_one_cell_are_not_all_shaped() {
        let mut row = Row::default();
        row.push(0, 'ก', &vec!['\u{e48}'; 100_000], Style::default(), 1);
        row.push(1, '\u{e33}', &[], Style::default(), 1);
        let text = &row.pieces[0].text;
        assert_eq!(text.chars().count(), 100_002, "a selection copies them all");
        let drawn = shaped(text);
        assert_eq!(drawn.chars().count(), MAX_SHAPED + 1);
        assert!(drawn.ends_with('\u{e33}'));
    }

    #[test]
    fn a_narrow_thai_letter_leans_on_the_one_it_belongs_to() {
        assert_eq!(thai_align("เ"), Some(1.0));
        assert_eq!(thai_align("ไ"), Some(1.0));
        assert_eq!(thai_align("า"), Some(0.0));
        assert_eq!(thai_align("น้ำ"), Some(0.0));
        assert_eq!(thai_align("ร"), Some(0.5));
        assert_eq!(thai_align("ดี"), Some(0.5));
        assert_eq!(thai_align("─"), None);
        assert_eq!(thai_align("é"), None);
    }
}
