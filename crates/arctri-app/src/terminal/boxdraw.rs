//! Box drawing and block elements drawn as shapes, so lines join across cells whatever the font's metrics are
//! (xterm's `customGlyphs`). Double lines, dashes and shades are left to the font.
use gpui::{fill, point, px, size, Bounds, Hsla, PathBuilder, Pixels, Window};

const LIGHT: u8 = 1;
const HEAVY: u8 = 2;

/// Thickness of the arms towards left, right, up and down.
fn arms(c: char) -> Option<[u8; 4]> {
    let (l, h) = (LIGHT, HEAVY);
    Some(match c {
        '─' => [l, l, 0, 0],
        '━' => [h, h, 0, 0],
        '│' => [0, 0, l, l],
        '┃' => [0, 0, h, h],
        '┌' => [0, l, 0, l],
        '┐' => [l, 0, 0, l],
        '└' => [0, l, l, 0],
        '┘' => [l, 0, l, 0],
        '├' => [0, l, l, l],
        '┤' => [l, 0, l, l],
        '┬' => [l, l, 0, l],
        '┴' => [l, l, l, 0],
        '┼' => [l, l, l, l],
        '┏' => [0, h, 0, h],
        '┓' => [h, 0, 0, h],
        '┗' => [0, h, h, 0],
        '┛' => [h, 0, h, 0],
        '┣' => [0, h, h, h],
        '┫' => [h, 0, h, h],
        '┳' => [h, h, 0, h],
        '┻' => [h, h, h, 0],
        '╋' => [h, h, h, h],
        '╴' => [l, 0, 0, 0],
        '╵' => [0, 0, l, 0],
        '╶' => [0, l, 0, 0],
        '╷' => [0, 0, 0, l],
        _ => return None,
    })
}

/// A block element as (left, top, width, height) in eighths of the cell.
fn blocks(c: char) -> Option<&'static [[u8; 4]]> {
    Some(match c {
        '▀' => &[[0, 0, 8, 4]],
        '▁' => &[[0, 7, 8, 1]],
        '▂' => &[[0, 6, 8, 2]],
        '▃' => &[[0, 5, 8, 3]],
        '▄' => &[[0, 4, 8, 4]],
        '▅' => &[[0, 3, 8, 5]],
        '▆' => &[[0, 2, 8, 6]],
        '▇' => &[[0, 1, 8, 7]],
        '█' => &[[0, 0, 8, 8]],
        '▉' => &[[0, 0, 7, 8]],
        '▊' => &[[0, 0, 6, 8]],
        '▋' => &[[0, 0, 5, 8]],
        '▌' => &[[0, 0, 4, 8]],
        '▍' => &[[0, 0, 3, 8]],
        '▎' => &[[0, 0, 2, 8]],
        '▏' => &[[0, 0, 1, 8]],
        '▐' => &[[4, 0, 4, 8]],
        '▔' => &[[0, 0, 8, 1]],
        '▕' => &[[7, 0, 1, 8]],
        '▖' => &[[0, 4, 4, 4]],
        '▗' => &[[4, 4, 4, 4]],
        '▘' => &[[0, 0, 4, 4]],
        '▙' => &[[0, 0, 4, 8], [4, 4, 4, 4]],
        '▚' => &[[0, 0, 4, 4], [4, 4, 4, 4]],
        '▛' => &[[0, 0, 8, 4], [0, 4, 4, 4]],
        '▜' => &[[0, 0, 8, 4], [4, 4, 4, 4]],
        '▝' => &[[4, 0, 4, 4]],
        '▞' => &[[4, 0, 4, 4], [0, 4, 4, 4]],
        '▟' => &[[4, 0, 4, 8], [0, 4, 4, 4]],
        _ => return None,
    })
}

pub fn is_drawn(c: char) -> bool {
    matches!(c, '╭' | '╮' | '╯' | '╰') || arms(c).is_some() || blocks(c).is_some()
}

pub fn draw(c: char, cell: Bounds<Pixels>, color: Hsla, window: &mut Window) {
    let (x, y) = (cell.origin.x, cell.origin.y);
    let (w, h) = (cell.size.width, cell.size.height);
    let mut rect = |left: Pixels, top: Pixels, width: Pixels, height: Pixels| {
        window.paint_quad(fill(
            Bounds::new(point(left, top), size(width, height)),
            color,
        ));
    };
    if let Some(parts) = blocks(c) {
        for &[l, t, bw, bh] in parts {
            rect(
                x + w * f32::from(l) / 8.0,
                y + h * f32::from(t) / 8.0,
                w * f32::from(bw) / 8.0,
                h * f32::from(bh) / 8.0,
            );
        }
        return;
    }
    // the centre lines sit on whole pixels
    let cx = x + (w / 2.0).floor();
    let cy = y + (h / 2.0).floor();
    if let Some([left, right, up, down]) = arms(c) {
        let t = |weight: u8| px(f32::from(weight));
        let across = t(left.max(right));
        let along = t(up.max(down));
        if left > 0 {
            rect(x, cy, cx - x + along.max(px(1.0)), t(left));
        }
        if right > 0 {
            rect(cx, cy, x + w - cx, t(right));
        }
        if up > 0 {
            rect(cx, y, t(up), cy - y + across.max(px(1.0)));
        }
        if down > 0 {
            rect(cx, cy, t(down), y + h - cy);
        }
        return;
    }
    // a rounded corner: a straight part, a quarter curve, a straight part
    let (end_x, end_y) = match c {
        '╭' => (x + w, y + h),
        '╮' => (x, y + h),
        '╯' => (x, y),
        _ => (x + w, y),
    };
    let half = px(0.5);
    let (mx, my) = (cx + half, cy + half);
    let r = (w / 2.0).min(h / 2.0);
    let toward = |from: Pixels, to: Pixels| if to > from { from + r } else { from - r };
    let mut path = PathBuilder::stroke(px(1.0));
    path.move_to(point(mx, end_y));
    path.line_to(point(mx, toward(my, end_y)));
    path.curve_to(point(toward(mx, end_x), my), point(mx, my));
    path.line_to(point(end_x, my));
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}
