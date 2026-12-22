//! GUI-free logic of the phase.exe window (geometry, prefs, page↔shell bridge, origins).
#![allow(dead_code)] // shared with the tests / kept for the v0.3 bridge vocabulary
//!
//! Everything here is plain Rust with no Win32, GTK or WebView dependency so that it can be
//! unit-tested on any host (`cargo test` on Linux). The Windows front-end in `app/` calls into it.
//!
//! Paths are handled with Windows semantics where it matters (PATH is split on `;`, executable
//! names carry `.exe`), because the shell only ships for Windows.

use serde::{Deserialize, Serialize};
use std::path::Path;

// ───────────────────────────── window geometry ─────────────────────────────

/// Logical (CSS px) size of the bar-only window (840×76 pill + ~18 px painted shadow margin).
pub const COMPACT_SIZE: (f64, f64) = (880.0, 116.0);
/// Logical size of the `set_mode('expanded')` alias (bar + panel above it).
pub const EXPANDED_SIZE: (f64, f64) = (880.0, 560.0);
/// Logical gap between the window's bottom edge and the bottom of the work area (taskbar).
pub const BOTTOM_MARGIN: f64 = 24.0;
/// Kept for the v0.4 vocabulary (top placement); v0.5 anchors the bar at the bottom.
pub const TOP_MARGIN: f64 = 24.0;
/// Version written to shell.json; older files (440-wide top-anchored layout) are ignored.
pub const PREFS_VERSION: u32 = 2;
/// At most this many rounded rects per `set_shape`.
pub const MAX_SHAPE_RECTS: usize = 16;
/// Bounds accepted for `set_size` (logical px).
pub const MIN_SIZE: (f64, f64) = (280.0, 96.0);
pub const MAX_SIZE: (f64, f64) = (1600.0, 1400.0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Compact,
    Expanded,
}

impl Mode {
    /// The window shape `set_mode` stands for (v0.4 pages / old callers).
    pub fn shape(self) -> Shape {
        let (w, h) = self.logical_size();
        let r = match self {
            Mode::Compact => h / 2.0,
            Mode::Expanded => 20.0,
        };
        Shape::full(w, h, r)
    }
    pub fn parse(s: &str) -> Option<Mode> {
        match s.trim().to_ascii_lowercase().as_str() {
            "compact" | "bar" | "collapsed" => Some(Mode::Compact),
            "expanded" | "panel" | "full" => Some(Mode::Expanded),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Compact => "compact",
            Mode::Expanded => "expanded",
        }
    }
    pub fn logical_size(self) -> (f64, f64) {
        match self {
            Mode::Compact => COMPACT_SIZE,
            Mode::Expanded => EXPANDED_SIZE,
        }
    }
}

/// A rectangle in physical (device) pixels, virtual-screen coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x, y, w, h }
    }
    pub fn right(&self) -> i32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }
    /// Area of the intersection with `other` (0 if disjoint).
    pub fn intersection_area(&self, other: &Rect) -> i64 {
        let l = self.x.max(other.x);
        let t = self.y.max(other.y);
        let r = self.right().min(other.right());
        let b = self.bottom().min(other.bottom());
        if r <= l || b <= t {
            0
        } else {
            (r - l) as i64 * (b - t) as i64
        }
    }
    fn center(&self) -> (i64, i64) {
        (
            self.x as i64 + self.w as i64 / 2,
            self.y as i64 + self.h as i64 / 2,
        )
    }
}

/// Converts a logical size to physical pixels for the given scale factor.
pub fn to_physical(size: (f64, f64), scale: f64) -> (i32, i32) {
    let s = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    ((size.0 * s).round() as i32, (size.1 * s).round() as i32)
}

/// Clamps a requested logical size into the accepted range.
pub fn clamp_logical_size(w: f64, h: f64) -> Option<(f64, f64)> {
    if !w.is_finite() || !h.is_finite() {
        return None;
    }
    Some((w.clamp(MIN_SIZE.0, MAX_SIZE.0), h.clamp(MIN_SIZE.1, MAX_SIZE.1)))
}

/// First-launch placement: horizontally centred, `top_margin` below the top of the work area.
pub fn initial_rect(work: Rect, size: (i32, i32), top_margin: i32) -> Rect {
    let w = size.0.min(work.w.max(1));
    let h = size.1.min(work.h.max(1));
    let x = work.x + (work.w - w) / 2;
    let y = work.y + top_margin.clamp(0, (work.h - h).max(0));
    Rect::new(x, y, w, h)
}

/// Moves `r` (keeping its size where possible) so that it lies fully inside `work`.
pub fn clamp_into(r: Rect, work: Rect) -> Rect {
    let w = r.w.min(work.w.max(1));
    let h = r.h.min(work.h.max(1));
    let x = r.x.clamp(work.x, work.right() - w);
    let y = r.y.clamp(work.y, work.bottom() - h);
    Rect::new(x, y, w, h)
}

/// Resize keeping the top-left corner fixed; if the new rectangle would leave the work area it
/// is shifted up/left just enough (never above/left of the work area).
pub fn resize_keep_top(cur: Rect, new_size: (i32, i32), work: Rect) -> Rect {
    clamp_into(Rect::new(cur.x, cur.y, new_size.0, new_size.1), work)
}

/// Work area that best contains `r`: largest intersection, otherwise the one whose centre is
/// nearest, otherwise `None` (no monitors).
pub fn pick_work_area(r: &Rect, works: &[Rect]) -> Option<Rect> {
    if works.is_empty() {
        return None;
    }
    let best = works
        .iter()
        .max_by_key(|w| w.intersection_area(r))
        .copied()
        .unwrap();
    if best.intersection_area(r) > 0 {
        return Some(best);
    }
    let (cx, cy) = r.center();
    works
        .iter()
        .min_by_key(|w| {
            let (wx, wy) = w.center();
            (wx - cx).pow(2) + (wy - cy).pow(2)
        })
        .copied()
}

/// Where to put the window at start-up: the saved top-left if at least a 48×24 px grab area of
/// the bar is visible on some monitor (then clamped fully into that monitor), else first-launch
/// placement on `primary`.
pub fn restore_rect(
    saved: Option<(i32, i32)>,
    size: (i32, i32),
    works: &[Rect],
    primary: Rect,
    top_margin: i32,
) -> Rect {
    if let Some((x, y)) = saved {
        let r = Rect::new(x, y, size.0, size.1);
        // the top strip of the bar (where the user grabs it) must be on screen
        let grab = Rect::new(x, y, size.0, 24.min(size.1));
        let visible = works
            .iter()
            .map(|w| w.intersection_area(&grab))
            .max()
            .unwrap_or(0);
        if visible >= 48 * 24.min(size.1) as i64 {
            if let Some(work) = pick_work_area(&r, works) {
                return clamp_into(r, work);
            }
        }
    }
    initial_rect(primary, size, top_margin)
}


// ───────────────────────────── v0.5 window shape (bottom-anchored, region-clipped) ─────────────────────────────

/// One rounded rectangle of the visible window shape, CSS px relative to the window's top-left.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
pub struct ShapeRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    #[serde(default)]
    pub r: f64,
}

/// What the page paints: window size + the rounded rects whose union is the clickable region.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Shape {
    pub w: f64,
    pub h: f64,
    pub rects: Vec<ShapeRect>,
    /// v1.4: the bar is at the top of the window and the cards hang below it (the bar sits in
    /// the upper half of the screen, where cards above it would be off the screen).
    #[serde(default)]
    pub flip: bool,
}

impl Shape {
    /// A single rect covering the whole window.
    pub fn full(w: f64, h: f64, r: f64) -> Shape {
        let r = r.max(0.0).min(w.min(h) / 2.0);
        Shape { w, h, rects: vec![ShapeRect { x: 0.0, y: 0.0, w, h, r }], flip: false }
    }

    /// Validates and clamps a `set_shape` payload: size into [MIN_SIZE, MAX_SIZE], every rect
    /// clipped to the window, radius ≤ half the shorter side, empty rects dropped. No rects →
    /// one full-window rect (never an empty, invisible window).
    pub fn sanitize(w: f64, h: f64, rects: &[ShapeRect]) -> Option<Shape> {
        let (w, h) = clamp_logical_size(w, h)?;
        let mut out = Vec::new();
        for r in rects.iter().take(MAX_SHAPE_RECTS) {
            if ![r.x, r.y, r.w, r.h, r.r].iter().all(|v| v.is_finite()) {
                continue;
            }
            let x0 = r.x.clamp(0.0, w);
            let y0 = r.y.clamp(0.0, h);
            let x1 = (r.x + r.w).clamp(0.0, w);
            let y1 = (r.y + r.h).clamp(0.0, h);
            let (rw, rh) = (x1 - x0, y1 - y0);
            if rw < 1.0 || rh < 1.0 {
                continue;
            }
            out.push(ShapeRect { x: x0, y: y0, w: rw, h: rh, r: r.r.max(0.0).min(rw.min(rh) / 2.0) });
        }
        if out.is_empty() {
            return Some(Shape::full(w, h, 14.0));
        }
        Some(Shape { w, h, rects: out, flip: false })
    }

    pub fn physical_size(&self, scale: f64) -> (i32, i32) {
        to_physical((self.w, self.h), scale)
    }

    /// "compact" while only the bar is shown, "expanded" once something grows above it.
    pub fn mode_name(&self) -> &'static str {
        if self.h <= COMPACT_SIZE.1 + 24.0 {
            "compact"
        } else {
            "expanded"
        }
    }
}

/// A region rect in physical pixels relative to the window's outer top-left, ready for
/// `CreateRoundRectRgn(left, top, right, bottom, ellipse, ellipse)` (right/bottom exclusive, so +1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RegionRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    /// Ellipse width/height = 2 × radius (0 = square corners).
    pub ellipse: i32,
}

/// Physical region rects for a shape at `scale`, offset by the window's non-client insets.
pub fn region_rects(shape: &Shape, scale: f64, ins: Insets) -> Vec<RegionRect> {
    let s = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    let (pw, ph) = shape.physical_size(s);
    shape
        .rects
        .iter()
        .filter_map(|r| {
            let l = (r.x * s).round() as i32;
            let t = (r.y * s).round() as i32;
            let rr = ((r.x + r.w) * s).round().min(pw as f64) as i32;
            let b = ((r.y + r.h) * s).round().min(ph as f64) as i32;
            if rr <= l || b <= t {
                return None;
            }
            let ellipse = ((r.r * s).round() as i32 * 2).min((rr - l).min(b - t));
            Some(RegionRect {
                left: ins.left + l,
                top: ins.top + t,
                right: ins.left + rr + 1,
                bottom: ins.top + b + 1,
                ellipse,
            })
        })
        .collect()
}

/// Shadow margin the page includes in every rect (`SH` in shape.ts).
const SHADOW: f64 = 18.0;
/// Free space kept between the bar / a card and the edge of the screen.
pub const EDGE_GAP: f64 = 10.0;
/// The folded bar: the logo's circle, centred in the bar band.
const ORB: f64 = 76.0;

/// A box in CSS px relative to the window: left, top, right, bottom.
type Extent = (f64, f64, f64, f64);

impl Shape {
    /// What is visible, without the shadows: everything, or only the bar / the logo.
    pub fn extent(&self, all: bool) -> Extent {
        let band = if self.flip { (0.0, COMPACT_SIZE.1) } else { (self.h - COMPACT_SIZE.1, self.h) };
        let mut e: Option<Extent> = None;
        for r in &self.rects {
            let cy = r.y + r.h / 2.0;
            if !all && !(band.0..=band.1).contains(&cy) {
                continue;
            }
            let m = SHADOW.min(r.w / 3.0).min(r.h / 3.0);
            let b = (r.x + m, r.y + m, r.x + r.w - m, r.y + r.h - m);
            e = Some(match e {
                Some(o) => (o.0.min(b.0), o.1.min(b.1), o.2.max(b.2), o.3.max(b.3)),
                None => b,
            });
        }
        e.unwrap_or((0.0, band.0, self.w, band.1))
    }

    fn orb(&self) -> Extent {
        let top = if self.flip { 0.0 } else { self.h - COMPACT_SIZE.1 };
        let (cx, cy) = (self.w / 2.0, top + COMPACT_SIZE.1 / 2.0);
        (cx - ORB / 2.0, cy - ORB / 2.0, cx + ORB / 2.0, cy + ORB / 2.0)
    }
}

/// Shift `pos` so that `pos+lo .. pos+hi` lies in `a..b`; too long: the side `keep_hi` says stays in.
fn fit(pos: i32, lo: i32, hi: i32, a: i32, b: i32, keep_hi: bool) -> i32 {
    if hi - lo > b - a {
        return if keep_hi { b - hi } else { a - lo };
    }
    pos.clamp(a - lo, b - hi)
}

fn fit_rect(mut r: Rect, e: Extent, scale: f64, work: Rect, flip: bool) -> Rect {
    let px = |v: f64| (v * scale).round() as i32;
    let g = px(EDGE_GAP);
    r.x = fit(r.x, px(e.0), px(e.2), work.x + g, work.right() - g, false);
    r.y = fit(r.y, px(e.1), px(e.3), work.y + g, work.bottom() - g, !flip);
    r
}

/// v1.4: the window's client rect for `shape` with the bar resting at `anchor` (the middle of the
/// bar, the bottom of its band). Only what is *visible* has to be on the screen: 1.3 kept the
/// whole 880-px window there, so the folded logo could never rest in a corner — it jumped back
/// towards the middle when dropped. A card or the unfolded bar that would stick out moves the
/// window just enough; when it closes, the bar is back at its anchor.
pub fn place(anchor: Anchor, shape: &Shape, scale: f64, work: Rect) -> Rect {
    let (w, h) = shape.physical_size(scale);
    let band = (COMPACT_SIZE.1 * scale).round() as i32;
    let y = if shape.flip { anchor.1 - band } else { anchor.1 - h };
    let r = Rect::new(anchor.0 - w / 2, y, w, h);
    let r = fit_rect(r, shape.extent(true), scale, work, shape.flip);
    fit_rect(r, shape.extent(false), scale, work, shape.flip)
}

/// The anchor of a window that lies at `client`.
pub fn anchor_at(client: Rect, shape: &Shape, scale: f64) -> Anchor {
    let band = (COMPACT_SIZE.1 * scale).round() as i32;
    (client.x + client.w / 2, if shape.flip { client.y + band } else { client.bottom() })
}

/// Where the user let the bar go → its anchor: kept there, moved onto the screen if needed.
pub fn drop_anchor(client: Rect, shape: &Shape, scale: f64, work: Rect) -> Anchor {
    anchor_at(fit_rect(client, shape.extent(false), scale, work, shape.flip), shape, scale)
}

/// The anchor for the bar resting as the logo at `anchor`, moved onto the screen if needed.
pub fn orb_anchor(anchor: Anchor, scale: f64, work: Rect) -> Anchor {
    let s = Shape::full(COMPACT_SIZE.0, COMPACT_SIZE.1, 0.0);
    let (w, h) = s.physical_size(scale);
    let r = Rect::new(anchor.0 - w / 2, anchor.1 - h, w, h);
    anchor_at(fit_rect(r, s.orb(), scale, work, false), &s, scale)
}

/// Do the cards belong below the bar? (More room there than above.)
pub fn wants_flip(anchor: Anchor, scale: f64, work: Rect) -> bool {
    let band = (COMPACT_SIZE.1 * scale).round() as i32;
    work.bottom() - anchor.1 > anchor.1 - band - work.y
}

/// "top-right", "center" … → an anchor in `work` ("default" = bottom centre).
pub fn dock_anchor(place: &str, scale: f64, work: Rect) -> Option<Anchor> {
    let p = place.trim().to_lowercase().replace(['_', ' '], "-");
    if matches!(p.as_str(), "default" | "home" | "reset") {
        return Some(default_anchor(work, (BOTTOM_MARGIN * scale).round() as i32));
    }
    let has = |w: &str| p.split('-').any(|x| x == w);
    let x = if has("left") { work.x } else if has("right") { work.right() } else { work.x + work.w / 2 };
    let half = (COMPACT_SIZE.1 * scale / 2.0).round() as i32;
    let y = if has("top") { work.y } else if has("bottom") { work.bottom() + half } else { work.y + work.h / 2 + half };
    if !["left", "right", "top", "bottom", "center", "middle"].iter().any(|w| has(w)) {
        return None;
    }
    Some(orb_anchor((x, y), scale, work))
}

/// The page's own easing for folding, `cubic-bezier(.32, .72, 0, 1)`: the window glides in step
/// with the bar as it unfolds.
pub fn ease(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    let (x1, y1, x2, y2) = (0.32, 0.72, 0.0, 1.0);
    let b = |u: f64, p1: f64, p2: f64| 3.0 * (1.0 - u).powi(2) * u * p1 + 3.0 * (1.0 - u) * u * u * p2 + u.powi(3);
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..24 {
        let m = (lo + hi) / 2.0;
        if b(m, x1, x2) < t {
            lo = m
        } else {
            hi = m
        }
    }
    b((lo + hi) / 2.0, y1, y2)
}

/// How long the window takes for `dist` px.
pub fn glide_ms(dist: f64) -> u64 {
    if dist < 2.0 {
        return 0;
    }
    (150.0 + dist * 0.9).clamp(160.0, 520.0) as u64
}

/// Where the bar sits: horizontal centre and bottom edge of the client area (physical px).
/// Content grows upward from it.
pub type Anchor = (i32, i32);

/// Default anchor: bottom-centre of the work area, `bottom_margin` above its bottom (the taskbar).
pub fn default_anchor(work: Rect, bottom_margin: i32) -> Anchor {
    (work.x + work.w / 2, work.bottom() - bottom_margin.max(0))
}

/// Start-up anchor: the saved one if the logo there is meaningfully on some monitor, else the
/// default on `primary`.
pub fn restore_anchor(saved: Option<Anchor>, scale: f64, works: &[Rect], primary: Rect) -> Anchor {
    if let Some(a) = saved {
        let half = (COMPACT_SIZE.1 * scale / 2.0).round() as i32;
        let r = Rect::new(a.0 - half, a.1 - 2 * half, 2 * half, 2 * half);
        if works.iter().any(|w| w.intersection_area(&r) >= half as i64 * half as i64) {
            if let Some(work) = pick_work_area(&r, works) {
                return orb_anchor(a, scale, work);
            }
        }
    }
    default_anchor(primary, (BOTTOM_MARGIN * scale).round() as i32)
}

/// Should the bar be hidden from screen capture right now? `policy` = setting
/// `ui.hide_from_capture`: "always" | "never" | "working" (default: only while the agent works).
pub fn capture_excluded(policy: &str, running: bool) -> bool {
    match policy.trim().to_ascii_lowercase().as_str() {
        "always" => true,
        "never" => false,
        _ => running,
    }
}

/// Converts between the client rectangle (what the user sees) and the outer window rectangle
/// (which on Windows may include invisible resize borders for the drop shadow).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Insets {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Insets {
    pub fn outer_from_client(&self, c: Rect) -> Rect {
        Rect::new(
            c.x - self.left,
            c.y - self.top,
            c.w + self.left + self.right,
            c.h + self.top + self.bottom,
        )
    }
    pub fn client_from_outer(&self, o: Rect) -> Rect {
        Rect::new(
            o.x + self.left,
            o.y + self.top,
            (o.w - self.left - self.right).max(0),
            (o.h - self.top - self.bottom).max(0),
        )
    }
}

// ───────────────────────────── persisted shell state ─────────────────────────────

/// `%APPDATA%\phase\shell.json`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShellPrefs {
    /// v2: the bar's anchor — physical centre-x and bottom-y of the client area.
    /// (v1 stored the top-left of the 440-wide bar; those files are ignored.)
    pub x: Option<i32>,
    pub y: Option<i32>,
    /// Last scale factor, informational.
    pub scale: Option<f64>,
    pub version: u32,
}

impl ShellPrefs {
    /// The saved anchor, only from a v2+ file.
    pub fn position(&self) -> Option<(i32, i32)> {
        if self.version < PREFS_VERSION {
            return None;
        }
        match (self.x, self.y) {
            (Some(x), Some(y)) => Some((x, y)),
            _ => None,
        }
    }
}

/// Tolerant load: a missing or corrupt file yields defaults.
pub fn load_prefs(path: &Path) -> ShellPrefs {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<ShellPrefs>(s.trim_start_matches('\u{feff}')).ok())
        .unwrap_or_default()
}

/// Atomic-ish save (write temp file, then rename over).
pub fn save_prefs(path: &Path, prefs: &ShellPrefs) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut p = prefs.clone();
    p.version = PREFS_VERSION;
    let body = serde_json::to_string_pretty(&p).map_err(std::io::Error::other)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, body)?;
    match std::fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(_) => {
            // rename over an existing file can fail on some Windows setups (AV locks): fall back
            let r = std::fs::copy(&tmp, path).map(|_| ());
            let _ = std::fs::remove_file(&tmp);
            r
        }
    }
}

// ───────────────────────────── engine discovery & launch ─────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ReadyInfo {
    pub port: u16,
    #[serde(default)]
    pub pid: Option<u32>,
}

/// Parses `PHASE_READY {"port":8765,"pid":1234}` (tolerates BOM, CR, surrounding spaces and
/// extra JSON fields). Port 0 is rejected.
pub fn parse_ready_line(line: &str) -> Option<ReadyInfo> {
    let l = line.trim_start_matches('\u{feff}').trim();
    let rest = l.strip_prefix("PHASE_READY")?;
    if !(rest.is_empty() || rest.starts_with(char::is_whitespace)) {
        return None;
    }
    let info: ReadyInfo = serde_json::from_str(rest.trim()).ok()?;
    (info.port != 0).then_some(info)
}

/// Lower-case hex of random bytes (used for the UI token).
pub fn hex(bytes: &[u8]) -> String {
    const D: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(D[(b >> 4) as usize] as char);
        s.push(D[(b & 15) as usize] as char);
    }
    s
}

/// The page the window shows (served by the in-process engine).
pub fn engine_url(port: u16, token: &str, backdrop: &str, os_build: u32) -> String {
    format!("http://127.0.0.1:{port}/?t={token}&host=native&backdrop={backdrop}&os={os_build}")
}

// ───────────────────────────── page ↔ shell bridge ─────────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    SetMode(Mode),
    /// v0.5: window size + visible rounded rects (CSS px); bottom-centre anchored.
    SetShape(Shape),
    SetSize {
        w: f64,
        h: f64,
    },
    StartDrag,
    /// v1.4: move the bar to a named place ("top-right").
    Dock(String),
    Minimize,
    Hide,
    Show,
    Quit,
    /// Kept for compatibility with the v0.3 page: the engine is in-process now, so this reloads the page.
    RestartEngine,
    OpenExternal(String),
    /// Open the logs folder in Explorer (error page / tray).
    OpenLogs,
    /// The page has painted its first frame: show the window and let the intro animation run.
    Ready,
    /// Page asks for shell info (version, backdrop, …); answered via `window.__phaseShell`.
    Hello,
}

#[derive(Deserialize)]
struct RawCommand {
    cmd: String,
    #[serde(default)]
    args: serde_json::Value,
}

/// Accepts `{"cmd":"set_mode","args":{"mode":"expanded"}}`, the same with arguments at top level
/// (`{"cmd":"set_mode","mode":"expanded"}`), or a bare command name (`start_drag`).
pub fn parse_command(body: &str) -> Result<Command, String> {
    let body = body.trim();
    if body.len() > 8192 {
        return Err("message too large".into());
    }
    let (cmd, args) = if body.starts_with('{') {
        let v: serde_json::Value = serde_json::from_str(body).map_err(|e| format!("bad json: {e}"))?;
        let raw: RawCommand = serde_json::from_value(v.clone()).map_err(|e| format!("bad command: {e}"))?;
        let args = if raw.args.is_object() { raw.args } else { v };
        (raw.cmd, args)
    } else {
        (body.trim_matches('"').to_string(), serde_json::Value::Null)
    };
    let s = |k: &str| args.get(k).and_then(|v| v.as_str()).map(str::to_string);
    let f = |k: &str| args.get(k).and_then(|v| v.as_f64());
    match cmd.as_str() {
        "set_mode" => {
            let m = s("mode").ok_or("set_mode: missing mode")?;
            Mode::parse(&m)
                .map(Command::SetMode)
                .ok_or_else(|| format!("set_mode: unknown mode {m:?}"))
        }
        "set_shape" | "shape" => {
            let (w, h) = (f("w").ok_or("set_shape: missing w")?, f("h").ok_or("set_shape: missing h")?);
            // malformed entries are skipped (a partly bad payload still yields a usable shape)
            let rects: Vec<ShapeRect> = match args.get("rects") {
                Some(serde_json::Value::Array(a)) => a
                    .iter()
                    .take(MAX_SHAPE_RECTS)
                    .filter_map(|v| serde_json::from_value::<ShapeRect>(v.clone()).ok())
                    .collect(),
                Some(v) if !v.is_null() => return Err("set_shape: rects must be an array".into()),
                _ => Vec::new(),
            };
            let flip = args.get("flip").and_then(|v| v.as_bool()).unwrap_or(false);
            Shape::sanitize(w, h, &rects).map(|s| Command::SetShape(Shape { flip, ..s })).ok_or_else(|| "set_shape: invalid size".into())
        }
        "set_size" => {
            let (w, h) = (
                f("w").ok_or("set_size: missing w")?,
                f("h").ok_or("set_size: missing h")?,
            );
            let (w, h) = clamp_logical_size(w, h).ok_or("set_size: invalid size")?;
            Ok(Command::SetSize { w, h })
        }
        "start_drag" | "drag" | "drag_window" => Ok(Command::StartDrag),
        "dock" => Ok(Command::Dock(s("place").or_else(|| s("pos")).ok_or("dock: missing place")?)),
        "minimize" => Ok(Command::Minimize),
        "hide" => Ok(Command::Hide),
        // called by its name while hidden: up again, without taking the focus (v1.5)
        "show" => Ok(Command::Show),
        "quit" | "exit" => Ok(Command::Quit),
        "restart_engine" | "retry" => Ok(Command::RestartEngine),
        "open_external" => {
            let url = s("url").ok_or("open_external: missing url")?;
            validate_external_url(&url).map(Command::OpenExternal)
        }
        "open_logs" => Ok(Command::OpenLogs),
        "ready" | "splash_ready" => Ok(Command::Ready),
        "hello" | "shell_info" => Ok(Command::Hello),
        other => Err(format!("unknown command {other:?}")),
    }
}

/// Only plain http(s) URLs without control characters or embedded credentials.
pub fn validate_external_url(url: &str) -> Result<String, String> {
    let u = url.trim();
    if u.len() > 2048 {
        return Err("url too long".into());
    }
    if u.chars()
        .any(|c| c.is_control() || c == '"' || c == '<' || c == '>' || c == '`')
    {
        return Err("url has forbidden characters".into());
    }
    let o = parse_origin(u).ok_or("not an absolute url")?;
    if o.scheme != "http" && o.scheme != "https" {
        return Err("only http/https urls can be opened".into());
    }
    if o.host.is_empty() {
        return Err("url has no host".into());
    }
    let after_scheme = &u[o.scheme.len() + 3..];
    let authority = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
    if authority.contains('@') {
        return Err("urls with credentials are not opened".into());
    }
    Ok(u.to_string())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    pub scheme: String,
    pub host: String,
    pub port: Option<u16>,
}

/// Minimal origin parser for `scheme://host[:port]...` (no userinfo support — rejected upstream).
pub fn parse_origin(url: &str) -> Option<Origin> {
    let (scheme, rest) = url.split_once("://")?;
    if scheme.is_empty()
        || !scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
    {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let authority = authority.rsplit('@').next().unwrap_or("");
    let (host, port) = if let Some(stripped) = authority.strip_prefix('[') {
        // IPv6 literal
        let (h, after) = stripped.split_once(']')?;
        let port = after
            .strip_prefix(':')
            .map(|p| p.parse::<u16>())
            .transpose()
            .ok()?;
        (h.to_string(), port)
    } else {
        match authority.rsplit_once(':') {
            Some((h, p)) if !p.is_empty() => (h.to_string(), Some(p.parse::<u16>().ok()?)),
            Some((h, _)) => (h.to_string(), None),
            None => (authority.to_string(), None),
        }
    };
    Some(Origin {
        scheme: scheme.to_ascii_lowercase(),
        host: host.to_ascii_lowercase(),
        port,
    })
}

/// Origin of the embedded error page on Windows (wry maps the custom protocol `phase` to
/// `http://phase.localhost/`).
pub const SPLASH_URL: &str = "http://phase.localhost/";

pub fn is_splash_origin(url: &str) -> bool {
    matches!(parse_origin(url), Some(o) if o.host == "phase.localhost" && (o.scheme == "http" || o.scheme == "https" || o.scheme == "phase") && o.port.is_none())
}

pub fn is_engine_origin(url: &str, engine_port: Option<u16>) -> bool {
    match (parse_origin(url), engine_port) {
        (Some(o), Some(p)) => o.scheme == "http" && o.host == "127.0.0.1" && o.port == Some(p),
        _ => false,
    }
}

/// May a page at `url` talk to the shell?
pub fn ipc_allowed(url: &str, engine_port: Option<u16>) -> bool {
    is_splash_origin(url) || is_engine_origin(url, engine_port)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavDecision {
    Allow,
    /// Open in the user's default browser instead.
    External,
    Deny,
}

/// Top-level navigation policy for the single webview.
pub fn navigation_decision(url: &str, engine_port: Option<u16>) -> NavDecision {
    let u = url.trim();
    if u == "about:blank" || u.starts_with("data:") && u.len() < 64 * 1024 {
        // data: is used by WebView2 for NavigateToString; harmless (no IPC rights, see ipc_allowed)
        return NavDecision::Allow;
    }
    if is_splash_origin(u) || is_engine_origin(u, engine_port) {
        return NavDecision::Allow;
    }
    match parse_origin(u) {
        Some(o) if (o.scheme == "http" || o.scheme == "https") && validate_external_url(u).is_ok() => {
            NavDecision::External
        }
        _ => NavDecision::Deny,
    }
}

/// Last `max_lines` lines (at most `max_chars` characters) of a log, lossily decoded.
pub fn tail_text(bytes: &[u8], max_lines: usize, max_chars: usize) -> String {
    let s = String::from_utf8_lossy(bytes);
    let lines: Vec<&str> = s.lines().filter(|l| !l.trim().is_empty()).collect();
    let start = lines.len().saturating_sub(max_lines);
    let mut out = lines[start..].join("\n");
    if out.chars().count() > max_chars {
        let skip = out.chars().count() - max_chars;
        out = format!("…{}", out.chars().skip(skip).collect::<String>());
    }
    out
}

// ───────────────────────────── misc ─────────────────────────────

/// `YYYY-MM-DD HH:MM:SSZ` for a Unix timestamp (UTC), no dependencies.
pub fn format_utc(epoch_secs: u64) -> String {
    let days = (epoch_secs / 86_400) as i64;
    let secs = epoch_secs % 86_400;
    // civil_from_days (Howard Hinnant)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}Z",
        secs / 3600,
        (secs % 3600) / 60,
        secs % 60
    )
}

/// v0.5: the page paints everything (warm opaque surfaces + its own shadows); no OS backdrop on
/// any Windows build. `PHASE_BACKDROP` is ignored.
pub fn choose_backdrop(_build: u32, _env_override: Option<&str>) -> &'static str {
    "none"
}

/// Windows 11 rounds frameless windows itself (DWM); older builds need a window region.
pub fn needs_round_region(build: u32) -> bool {
    build < 22000
}

/// Corner radius of the window region in physical pixels (14 logical px).
pub fn round_region_px(scale: f64) -> i32 {
    let s = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    (14.0 * s).round() as i32
}

/// Global hotkeys tried in order; the first one that registers wins.
/// Show / hide the bar: the first free one wins (Ctrl+Alt+Space is often taken by IME tools).
pub const HOTKEY_CHAIN: [&str; 3] = ["ctrl+shift+space", "ctrl+alt+space", "ctrl+alt+p"];
/// Push-to-talk (hold to speak, release to send): the first free one wins.
pub const PTT_CHAIN: [&str; 3] = ["alt+shift+space", "ctrl+alt+m", "ctrl+shift+f9"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ready_line_parsing() {
        assert_eq!(
            parse_ready_line("PHASE_READY {\"port\":8765,\"pid\":1234}\r"),
            Some(ReadyInfo {
                port: 8765,
                pid: Some(1234)
            })
        );
        assert_eq!(
            parse_ready_line("\u{feff}  PHASE_READY   {\"port\": 50123, \"extra\": true}"),
            Some(ReadyInfo {
                port: 50123,
                pid: None
            })
        );
        assert_eq!(parse_ready_line("PHASE_READY {\"port\":0}"), None);
        assert_eq!(parse_ready_line("PHASE_READYX {\"port\":1}"), None);
        assert_eq!(parse_ready_line("INFO PHASE_READY {\"port\":1}"), None);
        assert_eq!(parse_ready_line("PHASE_READY not json"), None);
        assert_eq!(parse_ready_line("PHASE_READY {\"port\":70000}"), None);
    }

    #[test]
    fn geometry_initial_and_clamp() {
        let work = Rect::new(0, 0, 1920, 1040);
        let r = initial_rect(work, (440, 188), 24);
        assert_eq!(r, Rect::new(740, 24, 440, 188));
        // second monitor to the left with negative coords, scale 1.5
        let work2 = Rect::new(-2560, 0, 2560, 1400);
        let r2 = initial_rect(work2, to_physical((440.0, 188.0), 1.5), 36);
        assert_eq!(r2, Rect::new(-2560 + (2560 - 660) / 2, 36, 660, 282));
        assert_eq!(
            clamp_into(Rect::new(1800, 1000, 440, 188), work),
            Rect::new(1480, 852, 440, 188)
        );
        // larger than work area → shrinks to fit
        assert_eq!(
            clamp_into(Rect::new(0, 0, 3000, 3000), work),
            Rect::new(0, 0, 1920, 1040)
        );
    }

    #[test]
    fn geometry_expand_keeps_top_or_shifts_up() {
        let work = Rect::new(0, 0, 1920, 1040);
        let cur = Rect::new(700, 24, 440, 188);
        assert_eq!(
            resize_keep_top(cur, (440, 680), work),
            Rect::new(700, 24, 440, 680)
        );
        let low = Rect::new(700, 800, 440, 188);
        assert_eq!(
            resize_keep_top(low, (440, 680), work),
            Rect::new(700, 360, 440, 680)
        );
        // taller than the work area: pinned to the top, height clamped
        assert_eq!(
            resize_keep_top(low, (440, 2000), work),
            Rect::new(700, 0, 440, 1040)
        );
    }

    #[test]
    fn geometry_restore() {
        let works = [Rect::new(0, 0, 1920, 1040), Rect::new(1920, 0, 1280, 984)];
        let primary = works[0];
        // saved on second monitor → kept
        assert_eq!(
            restore_rect(Some((2000, 100)), (440, 188), &works, primary, 24),
            Rect::new(2000, 100, 440, 188)
        );
        // partially off the right edge of monitor 2 → clamped inside it
        assert_eq!(
            restore_rect(Some((3100, 100)), (440, 188), &works, primary, 24),
            Rect::new(2760, 100, 440, 188)
        );
        // monitor disconnected → back to first-launch placement
        assert_eq!(
            restore_rect(Some((5000, 100)), (440, 188), &works, primary, 24),
            Rect::new(740, 24, 440, 188)
        );
        assert_eq!(
            restore_rect(None, (440, 188), &works, primary, 24),
            Rect::new(740, 24, 440, 188)
        );
        assert_eq!(
            pick_work_area(&Rect::new(9000, 9000, 10, 10), &works),
            Some(works[1])
        );
        assert_eq!(pick_work_area(&Rect::new(0, 0, 10, 10), &[]), None);
    }

    #[test]
    fn insets_roundtrip() {
        let ins = Insets {
            left: 8,
            top: 1,
            right: 8,
            bottom: 8,
        };
        let c = Rect::new(100, 50, 440, 188);
        let o = ins.outer_from_client(c);
        assert_eq!(o, Rect::new(92, 49, 456, 197));
        assert_eq!(ins.client_from_outer(o), c);
    }

    #[test]
    fn prefs_roundtrip_and_corrupt() {
        let dir = std::env::temp_dir().join(format!("phase-shell-test-{}", std::process::id()));
        let p = dir.join("shell.json");
        let prefs = ShellPrefs {
            x: Some(-1200),
            y: Some(30),
            scale: Some(1.25),
            version: 0,
        };
        save_prefs(&p, &prefs).unwrap();
        let back = load_prefs(&p);
        assert_eq!(back.position(), Some((-1200, 30)));
        assert_eq!(back.version, PREFS_VERSION);
        // a v1 file (top-left of the old 440-wide bar) is ignored
        std::fs::write(&p, r#"{"x":740,"y":24,"version":1}"#).unwrap();
        assert_eq!(load_prefs(&p).position(), None);
        std::fs::write(&p, "{not json").unwrap();
        assert_eq!(load_prefs(&p), ShellPrefs::default());
        std::fs::write(&p, "\u{feff}{\"x\":5}").unwrap();
        assert_eq!(load_prefs(&p).position(), None);
        assert_eq!(load_prefs(&dir.join("missing.json")), ShellPrefs::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn commands() {
        assert_eq!(
            parse_command(r#"{"cmd":"set_mode","args":{"mode":"expanded"}}"#),
            Ok(Command::SetMode(Mode::Expanded))
        );
        assert_eq!(
            parse_command(r#"{"cmd":"set_mode","mode":"compact"}"#),
            Ok(Command::SetMode(Mode::Compact))
        );
        assert_eq!(parse_command("start_drag"), Ok(Command::StartDrag));
        assert_eq!(parse_command(r#"{"cmd":"open_logs"}"#), Ok(Command::OpenLogs));
        assert_eq!(parse_command(r#""quit""#), Ok(Command::Quit));
        assert_eq!(
            parse_command(r#"{"cmd":"set_size","args":{"w":440,"h":5000}}"#),
            Ok(Command::SetSize { w: 440.0, h: 1400.0 })
        );
        assert!(parse_command(r#"{"cmd":"set_size","args":{"w":"x","h":1}}"#).is_err());
        assert!(parse_command(r#"{"cmd":"rm_rf"}"#).is_err());
        assert!(parse_command("{bad").is_err());
        assert_eq!(
            parse_command(r#"{"cmd":"open_external","args":{"url":"https://example.com/a?b=1"}}"#),
            Ok(Command::OpenExternal("https://example.com/a?b=1".into()))
        );
        for bad in [
            "file:///C:/Windows/system32/calc.exe",
            "javascript:alert(1)",
            "https://u:p@evil.com/",
            "http://",
            "ms-settings:privacy",
            "https://a.com/\"x",
        ] {
            assert!(
                parse_command(&format!(
                    r#"{{"cmd":"open_external","args":{{"url":{}}}}}"#,
                    serde_json::to_string(bad).unwrap()
                ))
                .is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn origins() {
        assert!(ipc_allowed(
            "http://127.0.0.1:50123/?t=abc&host=native",
            Some(50123)
        ));
        assert!(!ipc_allowed("http://127.0.0.1:50124/", Some(50123)));
        assert!(!ipc_allowed("http://127.0.0.1:50123/", None));
        assert!(!ipc_allowed("http://localhost:50123/", Some(50123)));
        assert!(!ipc_allowed("https://127.0.0.1:50123/", Some(50123)));
        assert!(ipc_allowed("http://phase.localhost/", None));
        assert!(ipc_allowed("http://phase.localhost/index.html?x=1", Some(1)));
        assert!(!ipc_allowed("http://phase.localhost.evil.com/", None));
        assert!(!ipc_allowed("http://evil.com/#http://phase.localhost/", None));
        assert!(!ipc_allowed("http://user@phase.localhost:80/", None));
        assert_eq!(
            navigation_decision("http://127.0.0.1:9/x", Some(9)),
            NavDecision::Allow
        );
        assert_eq!(
            navigation_decision("https://github.com/x", Some(9)),
            NavDecision::External
        );
        assert_eq!(navigation_decision("file:///c:/x", Some(9)), NavDecision::Deny);
        assert_eq!(navigation_decision("about:blank", None), NavDecision::Allow);
        assert_eq!(
            parse_origin("http://[::1]:80/"),
            Some(Origin {
                scheme: "http".into(),
                host: "::1".into(),
                port: Some(80)
            })
        );
    }

    #[test]
    fn misc_helpers() {
        assert_eq!(hex(&[0, 1, 0xab, 0xff]), "0001abff");
        assert_eq!(
            engine_url(8765, "ff", "blur", 19045),
            "http://127.0.0.1:8765/?t=ff&host=native&backdrop=blur&os=19045"
        );
        assert_eq!(format_utc(0), "1970-01-01 00:00:00Z");
        assert_eq!(format_utc(1_798_243_200 + 3_723), "2026-12-26 01:02:03Z");
        assert_eq!(format_utc(951_782_400), "2000-02-29 00:00:00Z");
        assert_eq!(tail_text(b"a\n\nb\nc\nd\n", 2, 100), "c\nd");
        assert_eq!(tail_text("çok uzun satır".as_bytes(), 5, 5), "…satır");
        assert_eq!(choose_backdrop(22631, None), "none");
        assert_eq!(choose_backdrop(19045, Some("ACRYLIC")), "none");
        assert!(needs_round_region(19045) && !needs_round_region(22631));
        assert_eq!(round_region_px(1.5), 21);
        assert_eq!(parse_command(r#"{"cmd":"ready"}"#), Ok(Command::Ready));
        assert_eq!(parse_command(r#"{"cmd":"show"}"#), Ok(Command::Show));
        assert_eq!(Mode::parse("Expanded"), Some(Mode::Expanded));
        assert_eq!(to_physical((440.0, 188.0), 1.25), (550, 235));
        assert_eq!(to_physical((440.0, 188.0), f64::NAN), (440, 188));
    }

    #[test]
    fn set_shape_parsing_and_sanitizing() {
        let c = parse_command(
            r#"{"cmd":"set_shape","args":{"w":880,"h":250,"rects":[{"x":0,"y":134,"w":880,"h":116,"r":58},{"x":202,"y":0,"w":476,"h":136,"r":38}]}}"#,
        )
        .unwrap();
        let Command::SetShape(sh) = c else { panic!("{c:?}") };
        assert_eq!((sh.w, sh.h, sh.rects.len()), (880.0, 250.0, 2));
        assert_eq!(sh.rects[1], ShapeRect { x: 202.0, y: 0.0, w: 476.0, h: 136.0, r: 38.0 });
        assert_eq!(sh.mode_name(), "expanded");
        // args at top level, rect clipped to the window, radius clamped, junk rects dropped
        let Command::SetShape(sh) = parse_command(
            r#"{"cmd":"set_shape","w":880,"h":116,"rects":[{"x":-10,"y":0,"w":900,"h":116,"r":500},{"x":5,"y":5,"w":0,"h":10},{"x":"a"}]}"#,
        )
        .unwrap_or_else(|e| panic!("{e}")) else { panic!() };
        assert_eq!(sh.rects, vec![ShapeRect { x: 0.0, y: 0.0, w: 880.0, h: 116.0, r: 58.0 }]);
        assert_eq!(sh.mode_name(), "compact");
        // no rects → one full-window rect; size clamped
        let Command::SetShape(sh) = parse_command(r#"{"cmd":"set_shape","args":{"w":99999,"h":10}}"#).unwrap() else { panic!() };
        assert_eq!((sh.w, sh.h), (MAX_SIZE.0, MIN_SIZE.1));
        assert_eq!(sh.rects.len(), 1);
        assert!(parse_command(r#"{"cmd":"set_shape","args":{"w":880}}"#).is_err());
        assert!(parse_command(r#"{"cmd":"set_shape","args":{"w":880,"h":116,"rects":{"x":1}}}"#).is_err());
        // set_mode alias shapes
        assert_eq!(Mode::Compact.shape(), Shape::full(880.0, 116.0, 58.0));
        assert_eq!(Mode::Expanded.shape().h, 560.0);
    }

    fn shape(rects: &[(f64, f64, f64, f64)], flip: bool) -> Shape {
        Shape { w: 880.0, h: 720.0, rects: rects.iter().map(|&(x, y, w, h)| ShapeRect { x, y, w, h, r: 38.0 }).collect(), flip }
    }
    const ORB_R: (f64, f64, f64, f64) = (384.0, 606.0, 112.0, 112.0);
    const BAR_R: (f64, f64, f64, f64) = (2.0, 606.0, 876.0, 112.0);

    /// The complaint: the logo dropped in a corner jumped back towards the middle.
    #[test]
    fn the_logo_rests_in_any_corner() {
        let work = Rect::new(0, 0, 1920, 1040);
        let orb = shape(&[ORB_R], false);
        // dropped at the far right: stays, whole and 10 px off the edge
        let at = Rect::new(1890 - 440, 300, 880, 720);
        let a = drop_anchor(at, &orb, 1.0, work);
        assert_eq!(a, (1920 - 10 - 38, 1020));
        let r = place(a, &orb, 1.0, work);
        assert_eq!((r.x + 440, r.bottom()), a, "it does not move after the drop");
        // the bar unfolds: the whole of it on the screen; folded again: back in the corner
        let bar = place(a, &shape(&[BAR_R], false), 1.0, work);
        assert_eq!(bar.x + 860, 1910);
        assert_eq!(bar.bottom(), r.bottom());
        assert_eq!(place(a, &orb, 1.0, work), r);
        // a card above the logo is on the screen as well
        let card = shape(&[ORB_R, (180.0, 380.0, 520.0, 230.0)], false);
        let c = place(a, &card, 1.0, work);
        assert_eq!(c.x + 700 - 18, 1910);
        // the top of the screen: cards below
        assert!(!wants_flip(a, 1.0, work));
        let top = drop_anchor(Rect::new(1890 - 440, -690, 880, 720), &orb, 1.0, work);
        assert_eq!(top, (1872, 10 + 96));
        assert!(wants_flip(top, 1.0, work));
        let flipped = shape(&[(384.0, 2.0, 112.0, 112.0), (180.0, 98.0, 520.0, 230.0)], true);
        let f = place(top, &flipped, 1.0, work);
        assert_eq!(f.y, 10 - 20);
        assert_eq!(anchor_at(f, &flipped, 1.0).1, top.1, "the logo stays where it was");
        // second monitor at 150 %
        let w2 = Rect::new(-2560, 0, 2560, 1400);
        let a2 = drop_anchor(Rect::new(-2560 - 600, 400, 1320, 1080), &orb, 1.5, w2);
        assert_eq!(a2.0, -2560 + 15 + 57);
    }

    #[test]
    fn docking_by_name() {
        let work = Rect::new(0, 0, 1920, 1040);
        assert_eq!(dock_anchor("top-right", 1.0, work), Some((1872, 106)));
        assert_eq!(dock_anchor("Bottom Left", 1.0, work), Some((48, 1040 - 10 + 20)));
        assert_eq!(dock_anchor("default", 1.0, work), Some((960, 1016)));
        assert_eq!(dock_anchor("center", 1.0, work), Some((960, 578)));
        assert_eq!(dock_anchor("moon", 1.0, work), None);
        assert!((ease(0.0), ease(1.0)) == (ease(0.0), ease(1.0)) && ease(0.0) < 0.01 && ease(1.0) > 0.99);
        assert!(ease(0.3) > 0.6, "fast at first, like the bar: {}", ease(0.3));
        assert_eq!(parse_command(r#"{"cmd":"dock","args":{"place":"top"}}"#), Ok(Command::Dock("top".into())));
    }

    #[test]
    fn restore_anchor_rules() {
        let works = [Rect::new(0, 0, 1920, 1040), Rect::new(1920, 0, 1280, 984)];
        // saved on the second monitor, in its corner → kept there
        assert_eq!(restore_anchor(Some((2560, 900)), 1.0, &works, works[0]), (2560, 900));
        assert_eq!(restore_anchor(Some((3150, 984)), 1.0, &works, works[0]), (3150, 984));
        assert_eq!(restore_anchor(Some((3180, 984)), 1.0, &works, works[0]).0, 1920 + 1280 - 48);
        // monitor gone → default bottom-centre of the primary work area
        assert_eq!(restore_anchor(Some((9000, 900)), 1.0, &works, works[0]), (960, 1016));
        assert_eq!(restore_anchor(None, 1.0, &works, works[0]), (960, 1016));
        // the bar only: hangs from the default anchor
        let bar = place((960, 1016), &shape(&[BAR_R], false), 1.0, works[0]);
        assert_eq!(bar, Rect::new(520, 296, 880, 720));
    }

    #[test]
    fn region_rects_scale_and_insets() {
        let sh = Shape {
            w: 880.0,
            h: 250.0,
            rects: vec![
                ShapeRect { x: 0.0, y: 134.0, w: 880.0, h: 116.0, r: 58.0 },
                ShapeRect { x: 202.0, y: 0.0, w: 476.0, h: 136.0, r: 38.0 },
            ],
            flip: false,
        };
        let none = Insets::default();
        assert_eq!(
            region_rects(&sh, 1.0, none),
            vec![
                RegionRect { left: 0, top: 134, right: 881, bottom: 251, ellipse: 116 },
                RegionRect { left: 202, top: 0, right: 679, bottom: 137, ellipse: 76 },
            ]
        );
        let ins = Insets { left: 8, top: 1, right: 8, bottom: 8 };
        let r = region_rects(&sh, 1.25, ins);
        assert_eq!(r[0], RegionRect { left: 8, top: 1 + 168, right: 8 + 1100 + 1, bottom: 1 + 313 + 1, ellipse: 145 });
        assert_eq!(r[1], RegionRect { left: 8 + 253, top: 1, right: 8 + 848 + 1, bottom: 1 + 170 + 1, ellipse: 96 });
        // ellipse never exceeds the rect
        let pill = Shape::full(100.0, 40.0, 999.0);
        assert_eq!(region_rects(&pill, 1.0, none)[0].ellipse, 40);
    }

    #[test]
    fn capture_policy() {
        assert!(!capture_excluded("working", false));
        assert!(capture_excluded("working", true));
        assert!(capture_excluded("", true));
        assert!(capture_excluded("ALWAYS", false));
        assert!(!capture_excluded("never", true));
    }
}
