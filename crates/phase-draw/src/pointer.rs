//! The agent's pointer (v1.5): its shape, how it moves and how one frame of it is drawn.
//!
//! 1.4 slid one fixed picture of a classic arrow from place to place, 8 ms at a time, whatever
//! the display was doing. At the end of a fast move that is a handful of jumps of 60–80 px — it
//! looked like it stuttered — and the arrow with its orange dot looked like clip art. Now:
//!
//! * a soft-cornered pointer without a tail, charcoal with a warm-white rim;
//! * every frame is drawn for its moment: sub-pixel position, a lean into the direction of
//!   travel, a press that springs back, and real motion blur (the picture is the sum of where the
//!   pointer was while the shutter was open), so 60 Hz looks continuous;
//! * moves are minimum-jerk curves that can be redirected on the way without a kink.

use crate::render::{Rgb, CHARCOAL, SHADOW, WARM_WHITE};
use phase_types::motion::{min_jerk, ARC};
use tiny_skia::{FillRule, Paint, Path as SkPath, PathBuilder, Pixmap, PixmapPaint, Stroke, Transform};

/// One coordinate from (position, velocity, acceleration) to rest at `x1` in `t` seconds: the
/// minimum-jerk quintic.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Quintic {
    c: [f64; 6],
    t: f64,
}

impl Quintic {
    fn new(x0: f64, v0: f64, a0: f64, x1: f64, t: f64) -> Quintic {
        let t = t.max(1e-3);
        let (t2, t3) = (t * t, t * t * t);
        let d = x1 - x0;
        let c3 = (20.0 * d - 12.0 * v0 * t - 3.0 * a0 * t2) / (2.0 * t3);
        let c4 = (-30.0 * d + 16.0 * v0 * t + 3.0 * a0 * t2) / (2.0 * t3 * t);
        let c5 = (12.0 * d - 6.0 * v0 * t - a0 * t2) / (2.0 * t3 * t2);
        Quintic { c: [x0, v0, a0 / 2.0, c3, c4, c5], t }
    }
    fn at(&self, s: f64) -> (f64, f64, f64) {
        let s = s.clamp(0.0, self.t);
        let c = &self.c;
        (
            c[0] + s * (c[1] + s * (c[2] + s * (c[3] + s * (c[4] + s * c[5])))),
            c[1] + s * (2.0 * c[2] + s * (3.0 * c[3] + s * (4.0 * c[4] + s * 5.0 * c[5]))),
            2.0 * c[2] + s * (6.0 * c[3] + s * (12.0 * c[4] + s * 20.0 * c[5])),
        )
    }
}

/// A move of the pointer.
#[derive(Debug, Clone, Copy)]
pub struct Travel {
    x: Quintic,
    y: Quintic,
    /// sideways bow (px) at the middle of a move that starts from rest, like a wrist
    bow: (f64, f64),
    to: (f64, f64),
}

impl Travel {
    /// From `pos` (moving with `vel`, `acc`) to rest at `to` in `secs`.
    pub fn new(pos: (f64, f64), vel: (f64, f64), acc: (f64, f64), to: (f64, f64), secs: f64) -> Travel {
        let (dx, dy) = (to.0 - pos.0, to.1 - pos.1);
        let d = dx.hypot(dy);
        let still = vel.0.hypot(vel.1) < 40.0;
        let k = if still && d > 1.0 { ARC / 2.0 * (1.0 - (d / 2400.0).min(0.6)) } else { 0.0 };
        Travel {
            x: Quintic::new(pos.0, vel.0, acc.0, to.0, secs),
            y: Quintic::new(pos.1, vel.1, acc.1, to.1, secs),
            bow: (-dy * k, dx * k),
            to,
        }
    }
    pub fn secs(&self) -> f64 {
        self.x.t
    }
    pub fn target(&self) -> (f64, f64) {
        self.to
    }
    /// Position, velocity (px/s) and acceleration `s` seconds after the start.
    pub fn at(&self, s: f64) -> ((f64, f64), (f64, f64), (f64, f64)) {
        let ((px, vx, ax), (py, vy, ay)) = (self.x.at(s), self.y.at(s));
        let u = (s / self.x.t).clamp(0.0, 1.0);
        // the bow of [`phase_types::motion::path_point`]: with the real mouse along, both take
        // exactly the same way
        let e = min_jerk(u);
        let b = 4.0 * e * (1.0 - e);
        ((px + self.bow.0 * b, py + self.bow.1 * b), (vx, vy), (ax, ay))
    }
}

/// How the pointer looks at one moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub x: f64,
    pub y: f64,
    /// radians, around the tip
    pub tilt: f64,
    pub size: f64,
    pub alpha: f64,
}

/// How strong the streak behind a fast move is.
const STREAK: f64 = 0.62;
/// Oversampling of the master picture.
const K: f32 = 2.0;
/// Space around the tip in the master (1x px): the shadow and the rim.
const PAD: f32 = 12.0;
const BOX: f32 = 48.0;

pub struct Pointer {
    /// premultiplied RGBA, `K` times the size on screen
    master: Vec<f32>,
    side: usize,
    pub scale: f32,
}

/// Tip at (0,0), 1x px: the left edge runs down to the foot, the notch, the right wing.
const SHAPE: [(f32, f32); 4] = [(0.0, 0.0), (5.8, 21.4), (10.1, 12.6), (19.2, 9.0)];
/// Corner radii.
const ROUND: [f32; 4] = [1.5, 2.6, 1.4, 2.6];

/// A closed polygon with rounded corners.
fn soft_polygon(pts: &[(f32, f32)], round: &[f32]) -> Option<SkPath> {
    let n = pts.len();
    let mut pb = PathBuilder::new();
    for i in 0..n {
        let (p, a, b) = (pts[i], pts[(i + n - 1) % n], pts[(i + 1) % n]);
        let to = |q: (f32, f32)| {
            let (dx, dy) = (q.0 - p.0, q.1 - p.1);
            let l = dx.hypot(dy).max(1e-3);
            let r = round[i].min(l * 0.45);
            (p.0 + dx / l * r, p.1 + dy / l * r)
        };
        let (s, e) = (to(a), to(b));
        if i == 0 {
            pb.move_to(s.0, s.1);
        } else {
            pb.line_to(s.0, s.1);
        }
        pb.quad_to(p.0, p.1, e.0, e.1);
    }
    pb.close();
    pb.finish()
}

fn paint(c: Rgb, a: f32) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(tiny_skia::Color::from_rgba8(c.0, c.1, c.2, (a * 255.0).round() as u8));
    p.anti_alias = true;
    p
}

fn shade(dst: &mut Pixmap, path: &SkPath, t: Transform, opacity: f32, sigma: f32, dy: f32, widen: f32) {
    let Some(mut l) = Pixmap::new(dst.width(), dst.height()) else { return };
    let ink = paint(SHADOW, 1.0);
    let t = t.post_translate(0.0, dy);
    l.fill_path(path, &ink, FillRule::Winding, t, None);
    l.stroke_path(path, &ink, &Stroke { width: widen, line_join: tiny_skia::LineJoin::Round, ..Default::default() }, t, None);
    crate::render::blur(&mut l, sigma);
    dst.draw_pixmap(0, 0, l.as_ref(), &PixmapPaint { opacity, ..Default::default() }, Transform::identity(), None);
}

impl Pointer {
    pub fn new(scale: f32) -> Pointer {
        let scale = scale.clamp(0.5, 4.0);
        let k = K * scale;
        let side = (BOX * k).ceil() as u32;
        let mut pix = Pixmap::new(side, side).expect("pointer master");
        if let Some(p) = soft_polygon(&SHAPE, &ROUND) {
            let t = Transform::from_scale(k, k).post_translate(PAD * k, PAD * k);
            shade(&mut pix, &p, t, 0.30, 3.2 * k, 2.6 * k, 1.6);
            shade(&mut pix, &p, t, 0.24, 0.9 * k, 0.8 * k, 2.0);
            let rim = Stroke { width: 3.4, line_join: tiny_skia::LineJoin::Round, ..Default::default() };
            pix.stroke_path(&p, &paint(WARM_WHITE, 1.0), &rim, t, None);
            // charcoal, a breath lighter towards the tip
            let body = tiny_skia::LinearGradient::new(
                tiny_skia::Point::from_xy(1.0, 0.0),
                tiny_skia::Point::from_xy(8.0, 16.0),
                vec![
                    tiny_skia::GradientStop::new(0.0, tiny_skia::Color::from_rgba8(74, 65, 59, 255)),
                    tiny_skia::GradientStop::new(1.0, tiny_skia::Color::from_rgba8(CHARCOAL.0, CHARCOAL.1, CHARCOAL.2, 255)),
                ],
                tiny_skia::SpreadMode::Pad,
                Transform::identity(),
            );
            let fill = match body {
                Some(shader) => Paint { shader, anti_alias: true, ..Default::default() },
                None => paint(CHARCOAL, 1.0),
            };
            pix.fill_path(&p, &fill, FillRule::Winding, t, None);
        }
        Pointer { master: pix.data().iter().map(|v| *v as f32).collect(), side: side as usize, scale }
    }

    /// Add the picture at `p`, `wa` strong, to `acc` (w×h premultiplied RGBA, its corner at x0,y0).
    #[allow(clippy::too_many_arguments)]
    fn add(&self, p: &Pose, wa: f32, grid: &[(f64, f64)], acc: &mut [f32], (x0, y0): (f64, f64), (w, h): (usize, usize)) {
        let s = self.scale as f64;
        let (before, after) = (PAD as f64 * s + 3.0, (BOX - PAD) as f64 * s + 3.0);
        let side = self.side as f64;
        let origin = (PAD * K * self.scale) as f64 - 0.5;
        let (sin, cos) = p.tilt.sin_cos();
        let inv = K as f64 / p.size.max(0.2); // master px per screen px
        let (ax, ay) = ((p.x - before - x0).floor().max(0.0) as usize, (p.y - before - y0).floor().max(0.0) as usize);
        let (bx, by) = (((p.x + after - x0).ceil().max(0.0) as usize).min(w), ((p.y + after - y0).ceil().max(0.0) as usize).min(h));
        let m = &self.master;
        for (gx, gy) in grid {
            for y in ay..by {
                let dy = y0 + y as f64 + gy - p.y;
                // the position in the master moves by a constant step along the row
                let dx0 = x0 + ax as f64 + gx - p.x;
                let mut u = (dx0 * cos + dy * sin) * inv + origin;
                let mut v = (-dx0 * sin + dy * cos) * inv + origin;
                let (du, dv) = (cos * inv, -sin * inv);
                let mut o = (y * w + ax) * 4;
                for _ in ax..bx {
                    if u >= 0.0 && v >= 0.0 && u < side - 1.0 && v < side - 1.0 {
                        let (ui, vi) = (u as usize, v as usize);
                        let (fu, fv) = ((u - ui as f64) as f32, (v - vi as f64) as f32);
                        let i = (vi * self.side + ui) * 4;
                        let j = i + self.side * 4;
                        if m[i + 3] + m[i + 7] + m[j + 3] + m[j + 7] > 0.0 {
                            let (a, b, c, d) = ((1.0 - fu) * (1.0 - fv) * wa, fu * (1.0 - fv) * wa, (1.0 - fu) * fv * wa, fu * fv * wa);
                            for n in 0..4 {
                                acc[o + n] += m[i + n] * a + m[i + 4 + n] * b + m[j + n] * c + m[j + 4 + n] * d;
                            }
                        }
                    }
                    u += du;
                    v += dv;
                    o += 4;
                }
            }
        }
    }

    /// Draw the pointer at `head`, over the streak it leaves (`trail`: where it was while the
    /// shutter was open, oldest first; empty = it stands). Returns the picture's top-left corner
    /// on the screen, its size and premultiplied BGRA rows.
    pub fn draw(&self, head: Pose, trail: &[Pose], out: &mut Vec<u8>, acc: &mut Vec<f32>) -> ((i32, i32), (usize, usize)) {
        let s = self.scale as f64;
        let (before, after) = (PAD as f64 * s + 4.0, (BOX - PAD) as f64 * s + 3.0);
        let all = || trail.iter().chain(std::iter::once(&head));
        let x0 = (all().map(|p| p.x).fold(f64::MAX, f64::min) - before).floor();
        let y0 = (all().map(|p| p.y).fold(f64::MAX, f64::min) - before).floor();
        let x1 = (all().map(|p| p.x).fold(f64::MIN, f64::max) + after).ceil();
        let y1 = (all().map(|p| p.y).fold(f64::MIN, f64::max) + after).ceil();
        let (w, h) = (((x1 - x0) as usize).clamp(1, 900), ((y1 - y0) as usize).clamp(1, 900));
        let n = w * h * 4;
        acc.clear();
        acc.resize(n * 2, 0.0);
        let (under, over) = acc.split_at_mut(n);
        // the streak: thinner the older it is
        let sum: f64 = (1..=trail.len()).map(|i| i as f64).sum::<f64>().max(1.0);
        for (i, p) in trail.iter().enumerate() {
            let wa = (i + 1) as f64 / sum * STREAK * p.alpha.clamp(0.0, 1.0);
            self.add(p, wa as f32, &[(0.5, 0.5)], under, (x0, y0), (w, h));
        }
        // the pointer itself, 2×2 samples a pixel
        const GRID: [(f64, f64); 4] = [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)];
        self.add(&head, (head.alpha.clamp(0.0, 1.0) / 4.0) as f32, &GRID, over, (x0, y0), (w, h));
        out.clear();
        out.reserve(n);
        for (u, o) in under.chunks_exact(4).zip(over.chunks_exact(4)) {
            let keep = 1.0 - o[3] / 255.0;
            let b = |i: usize| (o[i] + u[i] * keep + 0.5).clamp(0.0, 255.0) as u8;
            out.extend_from_slice(&[b(2), b(1), b(0), b(3)]);
        }
        ((x0 as i32, y0 as i32), (w, h))
    }

    /// Where it was on the way to `head`, one picture every 1.6 px, at most 44.
    pub fn trail(from: (f64, f64), head: Pose) -> Vec<Pose> {
        let (dx, dy) = (head.x - from.0, head.y - from.1);
        let d = dx.hypot(dy);
        if d < 5.0 {
            return Vec::new();
        }
        let n = ((d / 1.6) as usize).clamp(3, 44);
        (0..n).map(|i| i as f64 / n as f64).map(|t| Pose { x: from.0 + dx * t, y: from.1 + dy * t, ..head }).collect()
    }
}

/// The lean and the press: two damped springs, advanced once per frame.
#[derive(Debug, Clone, Copy, Default)]
pub struct Feel {
    tilt: (f64, f64),
    press: (f64, f64),
}

impl Feel {
    /// `vel` px/s; `down`: the button is held. Returns (tilt in radians, size).
    pub fn step(&mut self, vel: (f64, f64), down: bool, dt: f64) -> (f64, f64) {
        // leans back from where it is going, never more than ~13°
        let want = -(vel.0 / 2600.0).tanh() * 0.23 + (vel.1 / 2600.0).tanh() * 0.07;
        spring(&mut self.tilt, want, 260.0, 0.82, dt);
        spring(&mut self.press, if down { 1.0 } else { 0.0 }, 900.0, if down { 0.9 } else { 0.55 }, dt);
        (self.tilt.0, 1.0 - 0.15 * self.press.0)
    }
    pub fn at_rest(&self) -> bool {
        self.tilt.0.abs() < 0.002 && self.tilt.1.abs() < 0.03 && self.press.0.abs() < 0.004 && self.press.1.abs() < 0.05
    }
}

fn spring(s: &mut (f64, f64), to: f64, stiffness: f64, damping: f64, dt: f64) {
    // small fixed steps: stable at any frame rate
    let mut left = dt.clamp(0.0, 0.05);
    while left > 0.0 {
        let h = left.min(0.004);
        let a = stiffness * (to - s.0) - 2.0 * damping * stiffness.sqrt() * s.1;
        s.1 += a * h;
        s.0 += s.1 * h;
        left -= h;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_move_starts_and_lands_softly_and_can_be_redirected() {
        let t = Travel::new((0.0, 0.0), (0.0, 0.0), (0.0, 0.0), (900.0, 300.0), 0.3);
        assert_eq!(t.at(0.0).0, (0.0, 0.0));
        let (p, v, _) = t.at(0.3);
        assert!((p.0 - 900.0).abs() < 1e-6 && (p.1 - 300.0).abs() < 1e-6 && v.0.abs() < 1e-6);
        assert!(t.at(0.03).0 .0 < 12.0, "slow start");
        for i in 0..=10 {
            let u = i as f64 / 10.0;
            let (p, q) = (t.at(0.3 * u).0, phase_types::motion::path_point(0.0, 0.0, 900.0, 300.0, u, ARC));
            assert!((p.0 - q.0).abs() < 0.01 && (p.1 - q.1).abs() < 0.01, "{p:?} {q:?}");
        }
        // redirected half-way: no jump in place, speed or acceleration
        let (p, v, a) = t.at(0.14);
        let r = Travel::new(p, v, a, (700.0, 500.0), 0.25);
        let (p2, v2, a2) = r.at(0.0);
        assert!((p.0 - p2.0).abs() < 1e-9 && (v.0 - v2.0).abs() < 1e-9 && (a.1 - a2.1).abs() < 1e-6);
        let e = r.at(0.25).0;
        assert!((e.0 - 700.0).abs() < 1e-6 && (e.1 - 500.0).abs() < 1e-6);
        assert_eq!((r.target(), r.secs()), ((700.0, 500.0), 0.25));
    }

    fn alpha(px: &[u8], w: usize, x: usize, y: usize) -> u8 {
        px[(y * w + x) * 4 + 3]
    }

    #[test]
    fn the_tip_is_on_the_point_and_a_fast_move_leaves_a_streak() {
        let p = Pointer::new(1.0);
        let (mut out, mut acc) = (Vec::new(), Vec::new());
        let still = Pose { x: 100.0, y: 80.0, tilt: 0.0, size: 1.0, alpha: 1.0 };
        let ((x, y), (w, _)) = p.draw(still, &[], &mut out, &mut acc);
        // solid just inside the tip, clear a few px outside it
        assert!(alpha(&out, w, (102 - x) as usize, (84 - y) as usize) > 240);
        assert!(alpha(&out, w, (94 - x) as usize, (78 - y) as usize) < 40);
        // the body is dark, the rim light
        let i = ((90 - y) as usize * w + (105 - x) as usize) * 4;
        assert!(out[i] < 90 && out[i + 2] < 90, "{:?}", &out[i..i + 4]);
        // half as visible while it fades
        p.draw(Pose { alpha: 0.5, ..still }, &[], &mut out, &mut acc);
        assert!((120..136).contains(&out[i + 3]), "{}", out[i + 3]);
        // moving 60 px in a frame: as solid at its place, a streak behind it
        assert!(Pointer::trail((98.0, 80.0), still).is_empty());
        let trail = Pointer::trail((40.0, 80.0), still);
        let ((bx, by), (bw, _)) = p.draw(still, &trail, &mut out, &mut acc);
        assert!(bw > w + 40, "{bw} {w}");
        assert!(alpha(&out, bw, (105 - bx) as usize, (90 - by) as usize) > 240);
        let streak = alpha(&out, bw, (85 - bx) as usize, (88 - by) as usize);
        assert!((25..200).contains(&streak), "{streak}");
        // premultiplied: no channel over its alpha
        assert!(out.chunks_exact(4).all(|c| c[0] <= c[3].saturating_add(1) && c[2] <= c[3].saturating_add(1)));
        let t0 = std::time::Instant::now();
        for _ in 0..50 {
            p.draw(still, &trail, &mut out, &mut acc);
        }
        eprintln!("a frame with its streak: {:?}", t0.elapsed() / 50);
    }

    #[test]
    fn it_leans_and_springs_back() {
        let mut f = Feel::default();
        assert!(f.at_rest());
        for _ in 0..12 {
            f.step((4000.0, 0.0), false, 0.016);
        }
        assert!(f.step((4000.0, 0.0), false, 0.016).0 < -0.12);
        let mut size: f64 = 1.0;
        for _ in 0..6 {
            size = f.step((0.0, 0.0), true, 0.016).1;
        }
        assert!(size < 0.9, "{size}");
        for _ in 0..90 {
            f.step((0.0, 0.0), false, 0.016);
        }
        assert!(f.at_rest(), "{f:?}");
    }
}
