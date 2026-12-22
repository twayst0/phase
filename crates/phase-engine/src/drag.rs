//! Drag & drop the way a hand does it (v1.4).
//!
//! 1.3 pressed the button, waited 60 ms and swept to the target in one go, letting go 40 ms after
//! arriving. Most apps need more than that:
//!
//! * a drag **starts** only after the pointer has moved a few pixels with the button down
//!   (Windows 4 px, web pages 5–10 px), and the app then needs a moment — Explorer and browsers
//!   set the drag up in their own loop and miss everything that happens meanwhile;
//! * a drop **lands** only where the app has seen the pointer *arrive*: web pages accept a drop
//!   after `dragenter`/`dragover` events, Explorer after it has opened its target.
//!
//! So: hover → press → a small nudge towards the target → a pause → the way there → a few pixels
//! of movement over the target → a pause → release. Text selections and pen strokes get the plain
//! exact line instead (`Style::Exact`), without the nudge and the wiggle.

use phase_types::motion::{samples, ARC};

/// One step of the gesture, carried out on the input thread.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    /// Move to a point, then wait this many ms.
    To(i32, i32, u32),
    Down,
    Up,
    Wait(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    /// Pick something up and drop it (files, tabs, cards, list rows, sliders).
    Item,
    /// Select text or draw: the pointer goes exactly along the given points.
    Exact,
}

/// How long the parts take.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// button down → first movement (long-press sensors get more on the second try)
    pub press_ms: u32,
    /// after the nudge: the app starts its drag
    pub start_ms: u32,
    /// the way to the target
    pub travel_ms: f64,
    /// over the target before letting go
    pub drop_ms: u32,
    pub step_ms: f64,
}

impl Timing {
    pub fn total(&self, style: Style) -> u32 {
        let extra = if style == Style::Item { 40 + 80 + self.start_ms + 135 } else { 20 };
        self.press_ms + self.travel_ms as u32 + self.drop_ms + extra
    }
}

fn dist(a: (i32, i32), b: (i32, i32)) -> f64 {
    (((a.0 - b.0) as f64).powi(2) + ((a.1 - b.1) as f64).powi(2)).sqrt()
}

fn towards(a: (i32, i32), b: (i32, i32), px: f64) -> (i32, i32) {
    let d = dist(a, b).max(1.0);
    let k = (px / d).min(1.0);
    ((a.0 as f64 + (b.0 - a.0) as f64 * k).round() as i32, (a.1 as f64 + (b.1 - a.1) as f64 * k).round() as i32)
}

/// Hover, press, and (for an item) the nudge that makes the app start its drag. Returns where
/// the pointer is then.
pub fn lift(a: (i32, i32), towards_: (i32, i32), style: Style, t: &Timing) -> (Vec<Step>, (i32, i32)) {
    let mut v = vec![Step::To(a.0, a.1, if style == Style::Item { 40 } else { 20 }), Step::Down, Step::Wait(t.press_ms)];
    if style == Style::Exact {
        return (v, a);
    }
    // past every app's threshold, never past a third of a short way
    let px = (dist(a, towards_) * 0.34).clamp(5.0, 14.0);
    for k in 1..=4 {
        let p = towards(a, towards_, px * k as f64 / 4.0);
        v.push(Step::To(p.0, p.1, 20));
    }
    v.push(Step::Wait(t.start_ms));
    (v, towards(a, towards_, px))
}

/// From one point to the next in `ms`.
pub fn leg(from: (i32, i32), to: (i32, i32), ms: f64, style: Style, t: &Timing) -> Vec<Step> {
    // a hand bows a little; a stroke or a selection must not
    let arc = if style == Style::Item { ARC * 0.5 } else { 0.0 };
    samples(from, to, ms.max(t.step_ms), t.step_ms, arc).into_iter().map(|q| Step::To(q.0, q.1, t.step_ms as u32)).collect()
}

/// Wait on a point with small moves (a still pointer sends no `dragover`).
pub fn dwell(p: (i32, i32), ms: u32) -> Vec<Step> {
    (0..(ms / 120).max(1)).map(|k| Step::To(p.0 + if k % 2 == 0 { 2 } else { 0 }, p.1, 120)).collect()
}

/// Arrive properly and let go.
pub fn land(b: (i32, i32), style: Style, t: &Timing) -> Vec<Step> {
    let mut v = Vec::new();
    if style == Style::Item {
        for (dx, dy) in [(3, 1), (-2, 2), (0, 0)] {
            v.push(Step::To(b.0 + dx, b.1 + dy, 45));
        }
    }
    v.push(Step::Wait(t.drop_ms));
    v.push(Step::Up);
    v
}

/// The whole gesture through `pts` (first = where to press, last = where to let go).
pub fn plan(pts: &[(i32, i32)], style: Style, t: &Timing) -> Vec<Step> {
    let (Some(&a), Some(&b)) = (pts.first(), pts.last()) else { return Vec::new() };
    if pts.len() < 2 {
        return Vec::new();
    }
    let (mut v, mut from) = lift(a, pts[1], style, t);
    let whole: f64 = pts.windows(2).map(|w| dist(w[0], w[1])).sum::<f64>().max(1.0);
    for (i, p) in pts.iter().enumerate().skip(1) {
        v.extend(leg(from, *p, t.travel_ms * dist(pts[i - 1], *p) / whole, style, t));
        from = *p;
    }
    v.extend(land(b, style, t));
    v
}

/// Where to grab / drop on an element: wide list rows (Explorer's details view, trees) are only
/// "the item" at their icon and name on the left; empty row space starts a selection box instead.
pub fn grip(role: &str, b: (i32, i32, i32, i32)) -> (i32, i32) {
    let (w, h) = (b.2 - b.0, b.3 - b.1);
    let cy = (b.1 + b.3) / 2;
    let row = matches!(role.to_lowercase().as_str(), "listitem" | "dataitem" | "treeitem");
    if row && h > 0 && w > h * 5 {
        return (b.0 + (h * 2).min(w / 2), cy);
    }
    ((b.0 + b.2) / 2, cy)
}

/// `drop: before | after`: next to an item instead of on it (reordering a list, tabs, cards).
/// The items are in a row when source and target sit side by side, else in a column.
pub fn beside(target: (i32, i32, i32, i32), from: (i32, i32), after: bool) -> (i32, i32) {
    let (w, h) = ((target.2 - target.0).max(1), (target.3 - target.1).max(1));
    let (cx, cy) = ((target.0 + target.2) / 2, (target.1 + target.3) / 2);
    let side = (from.1 - cy).abs() <= h / 2 && (from.0 - cx).abs() > w / 2;
    if side {
        let inset = (w / 8).clamp(3, 24);
        (if after { target.2 - inset } else { target.0 + inset }, cy)
    } else {
        let inset = (h / 8).clamp(2, 16);
        (cx, if after { target.3 - inset } else { target.1 + inset })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const T: Timing = Timing { press_ms: 90, start_ms: 130, travel_ms: 300.0, drop_ms: 120, step_ms: 8.0 };

    #[test]
    fn an_item_is_nudged_moved_and_settled() {
        let v = plan(&[(100, 100), (700, 400)], Style::Item, &T);
        let down = v.iter().position(|s| *s == Step::Down).unwrap();
        assert_eq!(v[down - 1], Step::To(100, 100, 40));
        assert_eq!(v[down + 1], Step::Wait(90));
        // the nudge stays small, passes 10 px, and is followed by the pause
        let Step::To(nx, ny, _) = v[down + 5] else { panic!("{:?}", v[down + 5]) };
        let d = dist((100, 100), (nx, ny));
        assert!((10.0..=16.0).contains(&d), "{d}");
        assert_eq!(v[down + 6], Step::Wait(130));
        // arrives, moves a little over the target, ends exactly on it
        let n = v.len();
        assert_eq!(&v[n - 3..], &[Step::To(700, 400, 45), Step::Wait(120), Step::Up]);
        assert!(v.iter().filter(|s| matches!(s, Step::To(x, y, _) if (x - 700).abs() < 5 && (y - 400).abs() < 5)).count() >= 4);
    }

    #[test]
    fn a_short_drag_does_not_overshoot() {
        let v = plan(&[(100, 100), (112, 100)], Style::Item, &T);
        assert!(v.iter().all(|s| !matches!(s, Step::To(x, _, _) if *x > 116)));
        assert!(v.contains(&Step::To(112, 100, 45)));
    }

    #[test]
    fn a_stroke_follows_its_points_exactly() {
        let v = plan(&[(10, 10), (110, 10), (110, 90)], Style::Exact, &T);
        assert!(v.contains(&Step::To(110, 10, 8)));
        assert!(v.iter().all(|s| !matches!(s, Step::To(x, y, _) if !(*y == 10 || *x == 110))), "{v:?}");
    }

    #[test]
    fn waiting_keeps_moving() {
        let v = dwell((500, 700), 900);
        assert_eq!(v.iter().map(|s| if let Step::To(_, _, ms) = s { *ms } else { 0 }).sum::<u32>(), 840);
        assert!(v.windows(2).all(|w| w[0] != w[1]));
    }

    #[test]
    fn where_to_grab_and_drop() {
        assert_eq!(grip("listitem", (200, 100, 1000, 122)), (244, 111));
        assert_eq!(grip("listitem", (200, 100, 300, 200)), (250, 150)); // an icon view tile
        assert_eq!(grip("button", (200, 100, 1000, 122)), (600, 111));
        // a list: above / below; tabs: left / right
        assert_eq!(beside((0, 100, 200, 140), (100, 300), false), (100, 105));
        assert_eq!(beside((0, 100, 200, 140), (100, 300), true), (100, 135));
        assert_eq!(beside((300, 10, 460, 40), (100, 25), true), (440, 25));
    }
}
