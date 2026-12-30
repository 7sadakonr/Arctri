//! Rows of styled cells and how they are drawn: the live grid and the output in command blocks share this.
use super::boxdraw;
use super::theme::TermTheme;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, NamedColor};
use gpui::{
    fill, point, px, rgb, size, App, Bounds, Font, FontStyle, Pixels, Point, SharedString, Size,
    StrikethroughStyle, TextAlign, TextRun, UnderlineStyle, Window,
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
            match piece.text.chars().next() {
                Some(c) if !piece.ascii && boxdraw::is_drawn(c) => {
                    let area = Bounds::new(at(piece.col), cell);
                    boxdraw::draw(c, area, rgb(color).into(), window);
                }
                _ => self.text(
                    &piece.text,
                    piece.style.flags,
                    color,
                    at(piece.col),
                    (!piece.ascii).then_some(piece.cells),
                    window,
                    cx,
                ),
            }
        }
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
        if let Err(e) = line.paint(origin, cell.height, TextAlign::Left, None, window, cx) {
            eprintln!("could not draw text: {e}");
        }
    }
}
