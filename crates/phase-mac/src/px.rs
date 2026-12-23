//! Points and pixels. macOS counts in points from the main display's corner, AppKit even from the
//! bottom up; phase counts in pixels of the main display from its top left corner.

use phase_types::Rect;

/// Points → pixels.
pub fn px(v: f64, scale: f64) -> i32 {
    (v * scale).round() as i32
}

/// Pixels → points.
pub fn pt(v: i32, scale: f64) -> f64 {
    v as f64 / scale.max(0.1)
}

/// The middle of a pixel in points: a click there can not land on its neighbour.
pub fn mid(v: i32, scale: f64) -> f64 {
    (v as f64 + 0.5) / scale.max(0.1)
}

/// A rectangle in points (top-left origin) → pixels. Its edges are rounded, not its size, so that
/// neighbours still touch.
pub fn rect(x: f64, y: f64, w: f64, h: f64, scale: f64) -> Rect {
    let (l, t) = (px(x, scale), px(y, scale));
    Rect::new(l, t, px(x + w, scale) - l, px(y + h, scale) - t)
}

/// AppKit's y of a rectangle's lower edge ↔ the y of its upper edge from the top of the main
/// display (`main_h` high). The same formula goes both ways.
pub fn flip(y: f64, h: f64, main_h: f64) -> f64 {
    main_h - y - h
}

/// One rounded rectangle of a window's visible part, in pixels from the window's corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Shape {
    pub rect: Rect,
    /// the corners' radius
    pub r: i32,
}

impl Shape {
    pub fn holds(&self, x: i32, y: i32) -> bool {
        if !self.rect.contains(x, y) {
            return false;
        }
        let r = self.r.min(self.rect.w / 2).min(self.rect.h / 2);
        // how deep the pixel's middle is in a corner's square, on each axis
        let deep = |v: i32, from: i32, len: i32| {
            let v = v as f64 + 0.5;
            ((from + r) as f64 - v).max(v - (from + len - r) as f64).max(0.0)
        };
        let (dx, dy) = (deep(x, self.rect.x, self.rect.w), deep(y, self.rect.y, self.rect.h));
        dx * dx + dy * dy <= (r * r) as f64 || dx == 0.0 || dy == 0.0
    }
}

/// The box around all shapes, or None without any.
pub fn around(shapes: &[Shape]) -> Option<Rect> {
    let first = shapes.first()?.rect;
    Some(shapes[1..].iter().fold(first, |a, s| {
        let (x, y) = (a.x.min(s.rect.x), a.y.min(s.rect.y));
        Rect::new(x, y, (a.x + a.w).max(s.rect.x + s.rect.w) - x, (a.y + a.h).max(s.rect.y + s.rect.h) - y)
    }))
}

/// A box of Vision's (0..1, from the bottom left) in a picture of `w` × `h` px that shows `region`.
pub fn from_unit(x: f64, y: f64, bw: f64, bh: f64, region: Rect) -> Rect {
    let (w, h) = (region.w as f64, region.h as f64);
    let (l, t) = ((x * w).round() as i32, ((1.0 - y - bh) * h).round() as i32);
    Rect::new(region.x + l, region.y + t, ((bw * w).round() as i32).max(1), ((bh * h).round() as i32).max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_and_pixels() {
        assert_eq!((px(10.5, 2.0), px(-3.0, 2.0), px(10.4, 1.0)), (21, -6, 10));
        assert_eq!(pt(21, 2.0), 10.5);
        // whatever pixel is aimed at is the one that is hit
        for s in [1.0, 2.0] {
            for v in [0, 1, 7, 1511] {
                assert_eq!((mid(v, s) * s).floor() as i32, v);
            }
        }
        // neighbours touch, however they are rounded
        let (a, b) = (rect(0.3, 0.0, 10.3, 5.0, 1.0), rect(10.6, 0.0, 4.0, 5.0, 1.0));
        assert_eq!(a.x + a.w, b.x);
        assert_eq!(rect(10.0, 20.0, 100.0, 50.0, 2.0), Rect::new(20, 40, 200, 100));
    }

    #[test]
    fn up_and_down() {
        // a window 80 high whose lower edge is 100 above the bottom of a 900 point display
        assert_eq!(flip(100.0, 80.0, 900.0), 720.0);
        assert_eq!(flip(720.0, 80.0, 900.0), 100.0);
        // on a display above the main one y gets negative
        assert_eq!(flip(900.0, 1080.0, 900.0), -1080.0);
    }

    #[test]
    fn rounded_shapes() {
        let s = Shape { rect: Rect::new(10, 10, 100, 40), r: 20 };
        assert!(s.holds(60, 30) && s.holds(60, 10) && s.holds(10, 30));
        assert!(!s.holds(10, 10) && !s.holds(109, 49) && !s.holds(9, 30) && !s.holds(110, 30));
        assert!(Shape { rect: Rect::new(0, 0, 10, 10), r: 0 }.holds(0, 0));
        assert_eq!(around(&[s, Shape { rect: Rect::new(0, 60, 30, 10), r: 4 }]), Some(Rect::new(0, 10, 110, 60)));
        assert_eq!(around(&[]), None);
    }

    #[test]
    fn boxes_of_vision() {
        let region = Rect::new(100, 200, 400, 100);
        // the upper left quarter: y counts from the bottom
        assert_eq!(from_unit(0.0, 0.5, 0.5, 0.5, region), Rect::new(100, 200, 200, 50));
        assert_eq!(from_unit(0.5, 0.0, 0.5, 0.5, region), Rect::new(300, 250, 200, 50));
    }
}
