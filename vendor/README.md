# Vendored crates

- `gpui_platform_apple` 0.3.0 (Apache-2.0): `layout_line` in `src/text_system.rs` negates the vertical offset CoreText
  gives a glyph. Published GPUI paints Thai tone marks on top of the upper vowel below them. Drop the copy once a
  GPUI release has the fix.
