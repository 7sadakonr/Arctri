//! Colours of `src/renderer/features/terminal/theme.ts`, both variants; the pane takes the panel colour as background.
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};
use gpui::Hsla;

const ANSI_DARK: [u32; 16] = [
    0x2b2e3b, 0xf2777a, 0x8fcf8f, 0xe5c07b, 0x6fa8f0, 0xc792ea, 0x5fc9d6, 0xc9ccd6, 0x5b6073,
    0xff9296, 0xa9e4a9, 0xf0d28f, 0x8dbcf7, 0xd9aef4, 0x85dbe6, 0xeef0f6,
];
const ANSI_LIGHT: [u32; 16] = [
    0x2b2e3b, 0xc7372f, 0x2f8a3a, 0xa06a00, 0x2358c4, 0x8a3fb5, 0x13808f, 0xa9adbb, 0x5b6073,
    0xe0554c, 0x3fa24c, 0xb8800d, 0x3a73e0, 0xa259cc, 0x2a98a8, 0xf3f4f8,
];

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct TermTheme {
    pub bg: u32,
    pub fg: u32,
    pub cursor: u32,
    pub selection: u32,
    ansi: [u32; 16],
}

impl TermTheme {
    pub fn new(dark: bool, panel: Hsla) -> Self {
        let c = gpui::Rgba::from(panel);
        let byte = |v: f32| (v * 255.0).round() as u32;
        Self {
            bg: rgb(byte(c.r), byte(c.g), byte(c.b)),
            fg: if dark { 0xededed } else { 0x111111 },
            cursor: if dark { 0xf2f2f2 } else { 0x111111 },
            selection: if dark { 0x383838 } else { 0xcfcfcf },
            ansi: if dark { ANSI_DARK } else { ANSI_LIGHT },
        }
    }

    /// The xterm 256 colour table: 16 theme colours, a 6x6x6 cube and 24 greys.
    pub fn indexed(&self, n: u8) -> u32 {
        let n = n as u32;
        match n {
            0..=15 => self.ansi[n as usize],
            16..=231 => {
                let i = n - 16;
                let level = |v: u32| if v == 0 { 0 } else { 55 + v * 40 };
                rgb(level(i / 36), level(i / 6 % 6), level(i % 6))
            }
            _ => {
                let g = 8 + (n - 232) * 10;
                rgb(g, g, g)
            }
        }
    }

    /// Halfway to the background, as xterm draws SGR 2.
    pub fn dim(&self, c: u32) -> u32 {
        let mix = |shift: u32| (((c >> shift) & 0xff) + ((self.bg >> shift) & 0xff)) / 2;
        rgb(mix(16), mix(8), mix(0))
    }

    /// Colour of a palette slot as alacritty numbers them (0-255, then the named ones).
    pub fn slot(&self, i: usize, overrides: &Colors) -> u32 {
        if let Some(c) = overrides[i] {
            return from_rgb(c);
        }
        match i {
            0..=255 => self.indexed(i as u8),
            i if i == NamedColor::Background as usize => self.bg,
            i if i == NamedColor::Cursor as usize => self.cursor,
            i if i >= NamedColor::DimBlack as usize && i <= NamedColor::DimWhite as usize => {
                self.dim(self.ansi[i - NamedColor::DimBlack as usize])
            }
            i if i == NamedColor::DimForeground as usize => self.dim(self.fg),
            _ => self.fg,
        }
    }

    /// `bold` brightens the 8 base colours, as xterm's `drawBoldTextInBrightColors` does.
    pub fn resolve(&self, color: Color, overrides: &Colors, bold: bool) -> u32 {
        let brighten = |i: usize| if bold && i < 8 { i + 8 } else { i };
        match color {
            Color::Spec(c) => from_rgb(c),
            Color::Indexed(n) => self.slot(brighten(n as usize), overrides),
            Color::Named(n) => self.slot(brighten(n as usize), overrides),
        }
    }
}

fn rgb(r: u32, g: u32, b: u32) -> u32 {
    r << 16 | g << 8 | b
}

pub fn from_rgb(c: Rgb) -> u32 {
    rgb(c.r as u32, c.g as u32, c.b as u32)
}

pub fn to_rgb(c: u32) -> Rgb {
    Rgb {
        r: (c >> 16) as u8,
        g: (c >> 8) as u8,
        b: c as u8,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cube_greys_and_both_palettes_match_the_renderer() {
        let dark = TermTheme::new(true, gpui::rgb(0x121212).into());
        let light = TermTheme::new(false, gpui::rgb(0xffffff).into());
        assert_eq!(dark.bg, 0x121212);
        assert_eq!(dark.indexed(1), 0xf2777a);
        assert_eq!(light.indexed(1), 0xc7372f);
        assert_eq!(dark.indexed(16), 0x000000);
        assert_eq!(dark.indexed(21), 0x0000ff);
        assert_eq!(dark.indexed(231), 0xffffff);
        assert_eq!(dark.indexed(232), 0x080808);
        assert_eq!(light.dim(0x000000), 0x7f7f7f);
    }
}
