//! Colours of `src/renderer/features/terminal/theme.ts`, dark variant.
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};

pub const BACKGROUND: u32 = 0x0a0a0a;
pub const FOREGROUND: u32 = 0xededed;
pub const CURSOR: u32 = 0xf2f2f2;
pub const SELECTION: u32 = 0x383838;

const ANSI: [u32; 16] = [
    0x2b2e3b, 0xf2777a, 0x8fcf8f, 0xe5c07b, 0x6fa8f0, 0xc792ea, 0x5fc9d6, 0xc9ccd6, 0x5b6073,
    0xff9296, 0xa9e4a9, 0xf0d28f, 0x8dbcf7, 0xd9aef4, 0x85dbe6, 0xeef0f6,
];

/// The xterm 256 colour table: 16 theme colours, a 6x6x6 cube and 24 greys.
pub fn indexed(n: u8) -> u32 {
    let n = n as u32;
    match n {
        0..=15 => ANSI[n as usize],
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

fn rgb(r: u32, g: u32, b: u32) -> u32 {
    r << 16 | g << 8 | b
}

/// Halfway to the background, as xterm draws SGR 2.
pub fn dim(c: u32) -> u32 {
    let mix = |shift: u32| (((c >> shift) & 0xff) + ((BACKGROUND >> shift) & 0xff)) / 2;
    rgb(mix(16), mix(8), mix(0))
}

/// Colour of a palette slot as alacritty numbers them (0-255, then the named ones).
pub fn slot(i: usize, overrides: &Colors) -> u32 {
    if let Some(c) = overrides[i] {
        return from_rgb(c);
    }
    match i {
        0..=255 => indexed(i as u8),
        i if i == NamedColor::Background as usize => BACKGROUND,
        i if i == NamedColor::Cursor as usize => CURSOR,
        i if i >= NamedColor::DimBlack as usize && i <= NamedColor::DimWhite as usize => {
            dim(ANSI[i - NamedColor::DimBlack as usize])
        }
        i if i == NamedColor::DimForeground as usize => dim(FOREGROUND),
        _ => FOREGROUND,
    }
}

/// `bold` brightens the 8 base colours, as xterm's `drawBoldTextInBrightColors` does.
pub fn resolve(color: Color, overrides: &Colors, bold: bool) -> u32 {
    let brighten = |i: usize| if bold && i < 8 { i + 8 } else { i };
    match color {
        Color::Spec(c) => from_rgb(c),
        Color::Indexed(n) => slot(brighten(n as usize), overrides),
        Color::Named(n) => slot(brighten(n as usize), overrides),
    }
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
    fn cube_and_greys_match_the_renderer() {
        assert_eq!(indexed(1), 0xf2777a);
        assert_eq!(indexed(16), 0x000000);
        assert_eq!(indexed(21), 0x0000ff);
        assert_eq!(indexed(231), 0xffffff);
        assert_eq!(indexed(232), 0x080808);
    }
}
