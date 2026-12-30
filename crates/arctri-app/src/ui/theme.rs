//! The design tokens of the Figma file "Arctri — Redesign (Monochrome Rounded)".
use gpui::{rems, rgb, App, Global, Hsla, Rems, WindowAppearance};
use gpui_component::theme::{Theme, ThemeMode};

/// A length of the design (pixels at 100%), scaled with the interface size. Use it for every UI dimension.
pub fn sz(design_px: f32) -> Rems {
    rems(design_px / 16.0)
}

pub const RADIUS_XS: f32 = 6.0;
pub const RADIUS_SM: f32 = 10.0;
pub const RADIUS_MD: f32 = 12.0;
pub const RADIUS_LG: f32 = 16.0;
pub const RADIUS_XL: f32 = 24.0;

pub const FONT: &str = "Roboto";
pub const FONT_MEDIUM: &str = "Roboto Medium";
pub const FONT_MONO: &str = "Roboto Mono";
pub const FONT_MONO_MEDIUM: &str = "Roboto Mono Medium";

#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub bg: Hsla,
    pub panel: Hsla,
    pub surface: Hsla,
    pub hover: Hsla,
    pub border: Hsla,
    pub border_strong: Hsla,
    pub fg: Hsla,
    pub muted: Hsla,
    pub subtle: Hsla,
    pub accent: Hsla,
    pub accent_fg: Hsla,
    pub ok: Hsla,
    pub danger: Hsla,
    pub warn: Hsla,
    /// One colour per workspace, away from the green, amber and red of the status dots.
    pub spaces: [Hsla; 8],
}

impl Global for Palette {}

fn hex(v: u32) -> Hsla {
    rgb(v).into()
}

impl Palette {
    pub fn dark() -> Self {
        Self {
            dark: true,
            bg: hex(0x0a0a0a),
            panel: hex(0x121212),
            surface: hex(0x1a1a1a),
            hover: hex(0x222222),
            border: hex(0x262626),
            border_strong: hex(0x383838),
            fg: hex(0xededed),
            muted: hex(0x8e8e8e),
            subtle: hex(0x5a5a5a),
            accent: hex(0xf2f2f2),
            accent_fg: hex(0x0a0a0a),
            ok: hex(0x7bc68f),
            danger: hex(0xe5736b),
            warn: hex(0xd9b36a),
            spaces: [
                0x6ea8fe, 0xb197fc, 0xf28cc0, 0xff9f6b, 0x4fd1d9, 0x8c9eff, 0xda8cf0, 0xd4a888,
            ]
            .map(hex),
        }
    }

    pub fn light() -> Self {
        Self {
            dark: false,
            bg: hex(0xededed),
            panel: hex(0xffffff),
            surface: hex(0xf5f5f5),
            hover: hex(0xebebeb),
            border: hex(0xe3e3e3),
            border_strong: hex(0xcfcfcf),
            fg: hex(0x111111),
            muted: hex(0x6b6b6b),
            subtle: hex(0xa6a6a6),
            accent: hex(0x111111),
            accent_fg: hex(0xffffff),
            ok: hex(0x2e8b57),
            danger: hex(0xd64545),
            warn: hex(0xb7791f),
            spaces: [
                0x2563eb, 0x7c3aed, 0xdb2777, 0xea580c, 0x0891b2, 0x4f46e5, 0xa21caf, 0x92552f,
            ]
            .map(hex),
        }
    }
}

pub fn palette(cx: &App) -> Palette {
    *cx.global::<Palette>()
}

/// `pref` is `dark`, `light` or `auto`; `system` decides for `auto`. The component library follows.
pub fn apply(pref: &str, system: WindowAppearance, cx: &mut App) {
    let dark = match pref {
        "light" => false,
        "auto" => matches!(
            system,
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ),
        _ => true,
    };
    let p = if dark {
        Palette::dark()
    } else {
        Palette::light()
    };
    cx.set_global(p);
    Theme::change(
        if dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        },
        None,
        cx,
    );
    // `update` also carries these to the copy the Markdown, tooltip and scrollbar styles read.
    Theme::update(cx, |theme| {
        theme.font_family = FONT.into();
        theme.mono_font_family = FONT_MONO.into();
        let c = &mut theme.colors;
        c.background = p.panel;
        c.foreground = p.fg;
        c.border = p.border;
        c.input = p.border_strong;
        c.ring = p.border_strong;
        c.muted = p.surface;
        c.muted_foreground = p.muted;
        c.primary = p.accent;
        c.primary_foreground = p.accent_fg;
        c.popover = p.panel;
        c.popover_foreground = p.fg;
        c.accent = p.hover;
        c.accent_foreground = p.fg;
        c.caret = p.fg;
        c.table = p.panel;
        c.table_head = p.surface;
        c.table_head_foreground = p.fg;
        c.table_row_border = p.border;
        // The editor and the diff sit on the panel, gutter included.
        let style = &mut std::sync::Arc::make_mut(&mut theme.highlight_theme).style;
        style.editor_background = Some(p.panel);
        style.editor_gutter_background = Some(p.panel);
    });
}
