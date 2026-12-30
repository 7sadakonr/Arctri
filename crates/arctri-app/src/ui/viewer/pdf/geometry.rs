//! Where a point of a drawn page is in the page's own space (origin bottom left, before rotation), and back.

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// One page: its box in page space and the rotation it is stored with.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct PageBox {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub rotation: u32,
}

impl PageBox {
    /// Rotation as shown, after the viewer's own turns.
    pub fn turn(&self, extra: u32) -> u32 {
        (self.rotation + extra) % 360
    }

    /// Width and height as shown, in points.
    pub fn size(&self, extra: u32) -> (f32, f32) {
        if self.turn(extra).is_multiple_of(180) {
            (self.w, self.h)
        } else {
            (self.h, self.w)
        }
    }

    /// `(u, v)` from the top left of the page as shown, in points.
    pub fn to_page(self, u: f32, v: f32, extra: u32) -> (f32, f32) {
        let (px, py) = match self.turn(extra) {
            90 => (v, u),
            180 => (self.w - u, v),
            270 => (self.w - v, self.h - u),
            _ => (u, self.h - v),
        };
        (self.x + px, self.y + py)
    }

    pub fn to_view(self, x: f32, y: f32, extra: u32) -> (f32, f32) {
        let (px, py) = (x - self.x, y - self.y);
        match self.turn(extra) {
            90 => (py, px),
            180 => (self.w - px, py),
            270 => (self.h - py, self.w - px),
            _ => (px, self.h - py),
        }
    }

    pub fn rect_to_view(&self, r: Rect, extra: u32) -> Rect {
        let (ax, ay) = self.to_view(r.x, r.y, extra);
        let (bx, by) = self.to_view(r.x + r.w, r.y + r.h, extra);
        Rect {
            x: ax.min(bx),
            y: ay.min(by),
            w: (ax - bx).abs(),
            h: (ay - by).abs(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_and_page_points_round_trip() {
        let page = PageBox {
            x: 10.0,
            y: 20.0,
            w: 200.0,
            h: 100.0,
            rotation: 90,
        };
        for extra in [0, 90, 180, 270] {
            let (x, y) = page.to_page(30.0, 40.0, extra);
            assert_eq!(page.to_view(x, y, extra), (30.0, 40.0), "{extra}");
        }
        assert_eq!(page.size(0), (100.0, 200.0));
        // turned a quarter clockwise, the bottom left corner is at the top left
        assert_eq!(page.to_view(10.0, 20.0, 0), (0.0, 0.0));
        let whole = Rect {
            x: 10.0,
            y: 20.0,
            w: 200.0,
            h: 100.0,
        };
        let shown = page.rect_to_view(whole, 90);
        assert_eq!(
            (shown.x, shown.y, shown.w, shown.h),
            (0.0, 0.0, 200.0, 100.0)
        );
    }
}
