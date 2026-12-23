//! Platform-independent sprite rendering for the agent cursor and its action feedback (v0.6 "warm").
//!
//! Look: the charcoal pointer of [`crate::pointer`]; labels are light pills with a hairline border and a terracotta verb icon; feedback (target
//! lock, click pulse, caret glow, scroll chevrons, drag path) is terracotta, calm, never neon.
//!
//! Everything is drawn with tiny-skia (anti-aliased paths) into premultiplied RGBA pixmaps;
//! shadows use a fast 3-pass box blur on small sprites only. Text uses fontdue with a font loaded
//! at runtime (Segoe UI Semibold on Windows). The Windows overlay converts pixmaps with
//! [`to_premul_bgra`] and hands them to UpdateLayeredWindow.

use phase_types::{CursorKind, Dir, NoteShape};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tiny_skia::{
    Color, FillRule, GradientStop, LineCap, LineJoin, LinearGradient, Mask, MaskType, Paint, Path as SkPath,
    PathBuilder, Pixmap, PixmapPaint, Point, SpreadMode, Stroke, Transform,
};

pub type Rgb = (u8, u8, u8);
/// #2B2522 — cursor body, primary text.
pub const CHARCOAL: Rgb = (43, 37, 34);
/// #6E625A — secondary text.
pub const TEXT2: Rgb = (110, 98, 90);
/// #C3653C — the accent.
pub const TERRA: Rgb = (195, 101, 60);
/// #D2906C — lighter accent (gradients, halos).
pub const TERRA_LIGHT: Rgb = (210, 144, 108);
/// #F6F1EC — label pill.
pub const PILL: Rgb = (246, 241, 236);
/// Warm white outline.
pub const WARM_WHITE: Rgb = (255, 251, 246);
/// Warm dark for shadows / hairlines (#4A3628).
pub const SHADOW: Rgb = (58, 40, 28);
pub const HAIR: Rgb = (74, 54, 40);

/// A rendered sprite and its anchor: the pixel inside the pixmap that must sit on the target point
/// (the cursor tip, a pulse centre, a box's top-left corner, a path's start).
pub struct Sprite {
    pub pixmap: Pixmap,
    pub hot: (i32, i32),
}

// ───────────────────────────── fonts & text ─────────────────────────────

/// Fonts loaded at runtime. Text is skipped silently when no font could be loaded.
type Glyph = Arc<(fontdue::Metrics, Vec<u8>)>;

pub struct Fonts {
    pub semibold: Option<fontdue::Font>,
    /// v0.6.6: regular weight for answer-card body text (falls back to `semibold`).
    pub regular: Option<fontdue::Font>,
    cache: parking_lot::Mutex<HashMap<(char, u32, u8), Glyph>>,
}

impl Fonts {
    /// Candidate font files, most preferred first.
    pub fn candidates() -> Vec<PathBuf> {
        let mut v = Vec::new();
        let windir = std::env::var_os("WINDIR").or_else(|| std::env::var_os("SystemRoot"));
        if let Some(w) = windir {
            let f = Path::new(&w).join("Fonts");
            for n in ["seguisb.ttf", "SegUIVar.ttf", "segoeuib.ttf", "segoeui.ttf", "arialbd.ttf", "arial.ttf", "tahomabd.ttf", "tahoma.ttf"] {
                v.push(f.join(n));
            }
        }
        if cfg!(windows) {
            for n in ["seguisb.ttf", "segoeuib.ttf", "segoeui.ttf", "arial.ttf", "tahoma.ttf"] {
                v.push(PathBuf::from(r"C:\Windows\Fonts").join(n));
            }
        }
        for p in [
            "/System/Library/Fonts/SFNS.ttf",
            "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
            "/usr/share/fonts/opentype/inter/Inter-SemiBold.otf",
            "/usr/share/fonts/truetype/inter/Inter-SemiBold.ttf",
            "/usr/share/fonts/truetype/ubuntu/Ubuntu-M.ttf",
            "/usr/share/fonts/google-noto-vf/NotoSans[wght].ttf",
            "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf",
            "/usr/share/fonts/noto/NotoSans-SemiBold.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
            "/usr/share/fonts/liberation-sans-fonts/LiberationSans-Bold.ttf",
            "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/wine/fonts/tahomabd.ttf",
            "/usr/share/wine/fonts/tahoma.ttf",
        ] {
            v.push(PathBuf::from(p));
        }
        v
    }

    /// Regular-weight candidates (answer cards).
    pub fn regular_candidates() -> Vec<PathBuf> {
        let mut v = Vec::new();
        let windir = std::env::var_os("WINDIR").or_else(|| std::env::var_os("SystemRoot"));
        if let Some(w) = windir {
            let f = Path::new(&w).join("Fonts");
            for n in ["segoeui.ttf", "SegUIVar.ttf", "arial.ttf", "tahoma.ttf"] {
                v.push(f.join(n));
            }
        }
        if cfg!(windows) {
            for n in ["segoeui.ttf", "arial.ttf", "tahoma.ttf"] {
                v.push(PathBuf::from(r"C:\Windows\Fonts").join(n));
            }
        }
        for p in [
            "/System/Library/Fonts/Supplemental/Arial.ttf",
            "/usr/share/fonts/opentype/inter/Inter-Regular.otf",
            "/usr/share/fonts/truetype/inter/Inter-Regular.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/wine/fonts/tahoma.ttf",
        ] {
            v.push(PathBuf::from(p));
        }
        v
    }

    fn first_font(list: Vec<PathBuf>) -> Option<fontdue::Font> {
        for p in list {
            if let Ok(bytes) = std::fs::read(&p) {
                if let Some(f) = Self::parse(&bytes) {
                    log::debug!("overlay font: {}", p.display());
                    return Some(f);
                }
            }
        }
        None
    }

    pub fn load() -> Fonts {
        let semibold = Self::first_font(Self::candidates());
        if semibold.is_none() {
            log::warn!("no font found for the agent cursor labels; labels will show icons only");
        }
        let regular = Self::first_font(Self::regular_candidates());
        Fonts { semibold, regular, cache: Default::default() }
    }

    pub fn from_bytes(bytes: &[u8]) -> Fonts {
        Fonts { semibold: Self::parse(bytes), regular: None, cache: Default::default() }
    }

    pub fn none() -> Fonts {
        Fonts { semibold: None, regular: None, cache: Default::default() }
    }

    fn face(&self, body: bool) -> Option<&fontdue::Font> {
        if body {
            self.regular.as_ref().or(self.semibold.as_ref())
        } else {
            self.semibold.as_ref()
        }
    }

    fn parse(bytes: &[u8]) -> Option<fontdue::Font> {
        let settings = fontdue::FontSettings { scale: 40.0, ..Default::default() };
        let font = fontdue::Font::from_bytes(bytes, settings).ok()?;
        // must at least have Latin + Turkish letters
        (font.lookup_glyph_index('a') != 0).then_some(font)
    }

    fn glyph(&self, c: char, px: f32, body: bool) -> Option<Glyph> {
        let f = self.face(body)?;
        let key = (c, (px * 4.0).round() as u32, body as u8);
        if let Some(g) = self.cache.lock().get(&key) {
            return Some(g.clone());
        }
        let g = Arc::new(f.rasterize(c, px));
        let mut cache = self.cache.lock();
        if cache.len() > 4096 {
            cache.clear();
        }
        cache.insert(key, g.clone());
        Some(g)
    }

    /// (width, ascent, descent) in pixels; descent is negative.
    pub fn measure(&self, text: &str, px: f32) -> (f32, f32, f32) {
        self.measure_face(text, px, false)
    }


    fn measure_face(&self, text: &str, px: f32, body: bool) -> (f32, f32, f32) {
        let Some(f) = self.face(body) else { return (0.0, px * 0.8, -px * 0.2) };
        let lm = f.horizontal_line_metrics(px);
        let (asc, desc) = lm.map(|m| (m.ascent, m.descent)).unwrap_or((px * 0.8, -px * 0.2));
        let mut w = 0.0;
        let mut prev: Option<char> = None;
        for c in text.chars() {
            if let Some(p) = prev {
                w += f.horizontal_kern(p, c, px).unwrap_or(0.0);
            }
            w += f.metrics(c, px).advance_width;
            prev = Some(c);
        }
        (w, asc, desc)
    }

    /// Draw `text` with its baseline at (x, baseline) in `rgba` (straight alpha).
    pub fn draw(&self, pix: &mut Pixmap, text: &str, x: f32, baseline: f32, px: f32, rgba: (u8, u8, u8, u8)) {
        self.draw_face(pix, text, x, baseline, px, rgba, false)
    }


    #[allow(clippy::too_many_arguments)]
    fn draw_face(&self, pix: &mut Pixmap, text: &str, x: f32, baseline: f32, px: f32, rgba: (u8, u8, u8, u8), body: bool) {
        let Some(f) = self.face(body) else { return };
        let (pw, ph) = (pix.width() as i32, pix.height() as i32);
        let mut pen = x;
        let mut prev: Option<char> = None;
        let pixels = pix.data_mut();
        for c in text.chars() {
            if let Some(p) = prev {
                pen += f.horizontal_kern(p, c, px).unwrap_or(0.0);
            }
            prev = Some(c);
            let Some(g) = self.glyph(c, px, body) else { continue };
            let (m, cov) = (&g.0, &g.1);
            let gx = (pen + m.xmin as f32).round() as i32;
            let gy = (baseline - m.height as f32 - m.ymin as f32).round() as i32;
            for row in 0..m.height as i32 {
                let y = gy + row;
                if y < 0 || y >= ph {
                    continue;
                }
                for col in 0..m.width as i32 {
                    let xx = gx + col;
                    if xx < 0 || xx >= pw {
                        continue;
                    }
                    let a = cov[(row * m.width as i32 + col) as usize] as u32 * rgba.3 as u32 / 255;
                    if a == 0 {
                        continue;
                    }
                    let i = ((y * pw + xx) * 4) as usize;
                    let inv = 255 - a;
                    pixels[i] = ((rgba.0 as u32 * a + pixels[i] as u32 * inv + 127) / 255) as u8;
                    pixels[i + 1] = ((rgba.1 as u32 * a + pixels[i + 1] as u32 * inv + 127) / 255) as u8;
                    pixels[i + 2] = ((rgba.2 as u32 * a + pixels[i + 2] as u32 * inv + 127) / 255) as u8;
                    pixels[i + 3] = ((255 * a + pixels[i + 3] as u32 * inv + 127) / 255) as u8;
                }
            }
            pen += m.advance_width;
        }
    }
}

/// Shorten to `max` chars with an ellipsis, collapse whitespace.
pub fn ellipsize(text: &str, max: usize) -> String {
    let t = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.chars().count() <= max {
        t
    } else {
        let mut s: String = t.chars().take(max.saturating_sub(1)).collect();
        s.push('…');
        s
    }
}

// ───────────────────────────── drawing helpers ─────────────────────────────

fn color(c: Rgb, a: f32) -> Color {
    Color::from_rgba8(c.0, c.1, c.2, (a.clamp(0.0, 1.0) * 255.0).round() as u8)
}

fn solid(c: Rgb, a: f32) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(color(c, a));
    p.anti_alias = true;
    p
}

pub(crate) fn new_pixmap(w: u32, h: u32) -> Pixmap {
    Pixmap::new(w.max(1), h.max(1)).expect("non-zero pixmap")
}

/// Rounded rectangle path (cubic corner arcs).
pub fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<SkPath> {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    let k = 0.552_284_8 * r;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

fn circle(cx: f32, cy: f32, r: f32) -> Option<SkPath> {
    PathBuilder::from_circle(cx, cy, r.max(0.1))
}

fn stroke(width: f32) -> Stroke {
    Stroke { width, line_join: LineJoin::Round, line_cap: LineCap::Round, ..Default::default() }
}

/// 3-pass box blur approximating a Gaussian with standard deviation `sigma` (premultiplied data).
pub fn blur(pix: &mut Pixmap, sigma: f32) {
    if sigma < 0.4 {
        return;
    }
    let (w, h) = (pix.width() as usize, pix.height() as usize);
    let boxes = box_sizes(sigma, 3);
    let mut tmp = vec![0u8; w * h * 4];
    let data = pix.data_mut();
    for b in boxes {
        let r = (b - 1) / 2;
        box_pass(data, &mut tmp, w, h, r, true);
        box_pass(&tmp, data, w, h, r, false);
    }
}

fn box_sizes(sigma: f32, n: usize) -> Vec<usize> {
    let w_ideal = ((12.0 * sigma * sigma / n as f32) + 1.0).sqrt();
    let mut wl = w_ideal.floor() as usize;
    if wl.is_multiple_of(2) {
        wl = wl.saturating_sub(1);
    }
    let wl = wl.max(1);
    let wu = wl + 2;
    let m_ideal = (12.0 * sigma * sigma - (n * wl * wl) as f32 - 4.0 * (n * wl) as f32 - 3.0 * n as f32)
        / (-4.0 * wl as f32 - 4.0);
    let m = m_ideal.round().max(0.0) as usize;
    (0..n).map(|i| if i < m { wl } else { wu }).collect()
}

/// One horizontal (or vertical) running-sum box pass from `src` into `dst`.
fn box_pass(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize, horizontal: bool) {
    if r == 0 {
        dst.copy_from_slice(src);
        return;
    }
    let (len, lines) = if horizontal { (w, h) } else { (h, w) };
    let idx = |line: usize, i: usize| -> usize { if horizontal { (line * w + i) * 4 } else { (i * w + line) * 4 } };
    let div = (2 * r + 1) as u32;
    for line in 0..lines {
        let mut acc = [0u32; 4];
        // window [-r, r] around i=0, edges clamped to transparent (0)
        for k in 0..=r.min(len - 1) {
            let j = idx(line, k);
            for c in 0..4 {
                acc[c] += src[j + c] as u32;
            }
        }
        for i in 0..len {
            let o = idx(line, i);
            for c in 0..4 {
                dst[o + c] = ((acc[c] + div / 2) / div).min(255) as u8;
            }
            // slide: add i+r+1, remove i-r
            let add = i + r + 1;
            if add < len {
                let j = idx(line, add);
                for c in 0..4 {
                    acc[c] += src[j + c] as u32;
                }
            }
            if i >= r {
                let j = idx(line, i - r);
                for c in 0..4 {
                    acc[c] -= src[j + c] as u32;
                }
            }
        }
    }
}

/// Fill `path` into a fresh full-size layer, blur it and composite it under/over `dst`.
fn glow(dst: &mut Pixmap, path: &SkPath, c: Rgb, opacity: f32, sigma: f32, offset: (f32, f32), widen: f32) {
    let mut layer = new_pixmap(dst.width(), dst.height());
    let paint = solid(c, 1.0);
    let t = Transform::from_translate(offset.0, offset.1);
    layer.fill_path(path, &paint, FillRule::Winding, t, None);
    if widen > 0.0 {
        layer.stroke_path(path, &paint, &stroke(widen), t, None);
    }
    blur(&mut layer, sigma);
    dst.draw_pixmap(0, 0, layer.as_ref(), &PixmapPaint { opacity, ..Default::default() }, Transform::identity(), None);
}

/// Convert a tiny-skia pixmap (premultiplied RGBA) to premultiplied BGRA rows for UpdateLayeredWindow.
pub fn to_premul_bgra(p: &Pixmap) -> Vec<u8> {
    let mut out = p.data().to_vec();
    for px in out.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    out
}

// ───────────────────────────── cursor ─────────────────────────────

/// The agent's pointer standing still (for previews); `pressed` = a little smaller.
pub fn render_cursor(scale: f32, pressed: bool) -> Sprite {
    use crate::pointer::{Pointer, Pose};
    let (mut out, mut acc) = (Vec::new(), Vec::new());
    let head = Pose { x: 0.0, y: 0.0, tilt: 0.0, size: if pressed { 0.86 } else { 1.0 }, alpha: 1.0 };
    let ((x, y), (w, h)) = Pointer::new(scale.max(0.5)).draw(head, &[], &mut out, &mut acc);
    let mut pix = new_pixmap(w as u32, h as u32);
    for (d, s) in pix.data_mut().chunks_exact_mut(4).zip(out.chunks_exact(4)) {
        d.copy_from_slice(&[s[2].min(s[3]), s[1].min(s[3]), s[0].min(s[3]), s[3]]);
    }
    Sprite { pixmap: pix, hot: (-x, -y) }
}

// ───────────────────────────── label pill ─────────────────────────────

fn pill(pix: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, s: f32) {
    let r = h / 2.0;
    let Some(body) = rounded_rect(x, y, w, h, r) else { return };
    glow(pix, &body, SHADOW, 0.16, 5.0 * s, (0.0, 3.0 * s), 0.0);
    glow(pix, &body, SHADOW, 0.08, 0.9 * s, (0.0, 0.6 * s), 0.0);
    pix.fill_path(&body, &solid(PILL, 0.98), FillRule::Winding, Transform::identity(), None);
    // top sheen: white fading out over the upper half
    if let Some(top) = rounded_rect(x + 1.0, y + 1.0, w - 2.0, h * 0.55, (r - 1.0).max(0.0)) {
        let shader = LinearGradient::new(
            Point::from_xy(x, y),
            Point::from_xy(x, y + h * 0.55),
            vec![GradientStop::new(0.0, color((255, 255, 255), 0.55)), GradientStop::new(1.0, color((255, 255, 255), 0.0))],
            SpreadMode::Pad,
            Transform::identity(),
        );
        if let Some(shader) = shader {
            let paint = Paint { shader, anti_alias: true, ..Default::default() };
            pix.fill_path(&top, &paint, FillRule::Winding, Transform::identity(), None);
        }
    }
    if let Some(ring) = rounded_rect(x + 0.5, y + 0.5, w - 1.0, h - 1.0, r - 0.5) {
        pix.stroke_path(&ring, &solid(HAIR, 0.15), &stroke(1.0 * s.max(1.0)), Transform::identity(), None);
    }
}

/// Small terracotta line icon for a verb.
fn draw_icon(pix: &mut Pixmap, kind: Option<CursorKind>, cx: f32, cy: f32, r: f32) {
    let w = (r * 0.24).max(1.3);
    let ink = solid(TERRA, 1.0);
    let st = stroke(w);
    let id = Transform::identity();
    let mut pb = PathBuilder::new();
    match kind {
        Some(CursorKind::Click) | Some(CursorKind::Point) => {
            if let Some(c) = circle(cx, cy, r * 0.62) {
                pix.stroke_path(&c, &ink, &st, id, None);
            }
            if let Some(c) = circle(cx, cy, r * 0.22) {
                pix.fill_path(&c, &ink, FillRule::Winding, id, None);
            }
            return;
        }
        Some(CursorKind::DoubleClick) => {
            for rr in [0.7, 0.38] {
                if let Some(c) = circle(cx, cy, r * rr) {
                    pix.stroke_path(&c, &ink, &stroke(w * 0.9), id, None);
                }
            }
            if let Some(c) = circle(cx, cy, r * 0.13) {
                pix.fill_path(&c, &ink, FillRule::Winding, id, None);
            }
            return;
        }
        Some(CursorKind::RightClick) => {
            // a little context menu: three lines
            for (i, k) in [0.55f32, 0.8, 0.4].iter().enumerate() {
                let y = cy - r * 0.45 + i as f32 * r * 0.45;
                pb.move_to(cx - r * 0.6, y);
                pb.line_to(cx - r * 0.6 + r * 1.2 * k, y);
            }
        }
        Some(CursorKind::Type) => {
            pb.move_to(cx - r * 0.35, cy - r * 0.62);
            pb.line_to(cx + r * 0.35, cy - r * 0.62);
            pb.move_to(cx, cy - r * 0.62);
            pb.line_to(cx, cy + r * 0.62);
            pb.move_to(cx - r * 0.35, cy + r * 0.62);
            pb.line_to(cx + r * 0.35, cy + r * 0.62);
        }
        Some(CursorKind::Key) => {
            if let Some(k) = rounded_rect(cx - r * 0.66, cy - r * 0.5, r * 1.32, r * 1.0, r * 0.24) {
                pix.stroke_path(&k, &ink, &st, id, None);
            }
            pb.move_to(cx - r * 0.28, cy + r * 0.12);
            pb.line_to(cx + r * 0.28, cy + r * 0.12);
        }
        Some(CursorKind::Scroll) => {
            for sgn in [-1.0f32, 1.0] {
                let y0 = cy + sgn * r * 0.16;
                pb.move_to(cx - r * 0.42, y0);
                pb.line_to(cx, y0 + sgn * r * 0.4);
                pb.line_to(cx + r * 0.42, y0);
            }
        }
        Some(CursorKind::Drag) => {
            // four-way move arrow
            pb.move_to(cx - r * 0.7, cy);
            pb.line_to(cx + r * 0.7, cy);
            pb.move_to(cx, cy - r * 0.7);
            pb.line_to(cx, cy + r * 0.7);
            for (dx, dy) in [(1.0f32, 0.0f32), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
                let (tx, ty) = (cx + dx * r * 0.7, cy + dy * r * 0.7);
                pb.move_to(tx - dx * r * 0.25 - dy * r * 0.22, ty - dy * r * 0.25 - dx * r * 0.22);
                pb.line_to(tx, ty);
                pb.line_to(tx - dx * r * 0.25 + dy * r * 0.22, ty - dy * r * 0.25 + dx * r * 0.22);
            }
        }
        Some(CursorKind::Open) => {
            // a window with a title bar
            if let Some(k) = rounded_rect(cx - r * 0.7, cy - r * 0.58, r * 1.4, r * 1.16, r * 0.22) {
                pix.stroke_path(&k, &ink, &st, id, None);
            }
            pb.move_to(cx - r * 0.7, cy - r * 0.18);
            pb.line_to(cx + r * 0.7, cy - r * 0.18);
        }
        None => {
            // highlight: a four-point sparkle
            if let Some(sp) = sparkle(cx, cy, r * 0.75) {
                pix.fill_path(&sp, &ink, FillRule::Winding, id, None);
            }
            return;
        }
    }
    if let Some(p) = pb.finish() {
        pix.stroke_path(&p, &ink, &st, id, None);
    }
}

fn sparkle(cx: f32, cy: f32, r: f32) -> Option<SkPath> {
    let k = r * 0.22;
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy - r);
    pb.quad_to(cx + k, cy - k, cx + r, cy);
    pb.quad_to(cx + k, cy + k, cx, cy + r);
    pb.quad_to(cx - k, cy + k, cx - r, cy);
    pb.quad_to(cx - k, cy - k, cx, cy - r);
    pb.close();
    pb.finish()
}

/// Split "Click · Save" into ("Click", "Save").
fn split_label(text: &str) -> (String, String) {
    match text.split_once(" · ") {
        Some((a, b)) => (a.trim().to_string(), b.trim().to_string()),
        None => (text.trim().to_string(), String::new()),
    }
}

/// Layout numbers of a pill (all in pixels, without the shadow margin).
struct PillLayout {
    w: f32,
    h: f32,
    icon_r: f32,
    padl: f32,
    gap: f32,
    px: f32,
    verb_w: f32,
    sep_w: f32,
}

fn pill_layout(verb: &str, rest: &str, scale: f32, fonts: &Fonts) -> PillLayout {
    let s = scale.max(0.5);
    let px = 12.5 * s;
    let (vw, _, _) = fonts.measure(verb, px);
    let (rw, _, _) = fonts.measure(rest, px);
    let has_text = fonts.semibold.is_some() && !(verb.is_empty() && rest.is_empty());
    let icon_r = 7.0 * s;
    let (padl, gap, padr) = (9.0 * s, 7.0 * s, 12.0 * s);
    let sep_w = if rest.is_empty() || !has_text { 0.0 } else { 13.0 * s };
    let text_w = if has_text { vw + sep_w + rw } else { 0.0 };
    let w = padl + icon_r * 2.0 + if has_text { gap + text_w + padr } else { padl };
    PillLayout { w, h: 26.0 * s, icon_r, padl, gap, px, verb_w: vw, sep_w }
}

/// Light label pill: terracotta verb icon, charcoal verb, a terracotta dot, then the object in the
/// secondary colour ("Click · Save"). `kind = None` → highlight label (sparkle icon).
pub fn render_bubble(text: &str, kind: Option<CursorKind>, scale: f32, fonts: &Fonts) -> Pixmap {
    let s = scale.max(0.5);
    let text = ellipsize(text, 46);
    let (verb, rest) = split_label(&text);
    let l = pill_layout(&verb, &rest, scale, fonts);
    let m = 10.0 * s;
    let (w, h) = ((l.w + 2.0 * m).ceil() as u32 + 1, (l.h + 2.0 * m).ceil() as u32 + 1);
    let mut pix = new_pixmap(w, h);
    pill(&mut pix, m, m, l.w, l.h, s);
    let (cx, cy) = (m + l.padl + l.icon_r, m + l.h / 2.0);
    draw_icon(&mut pix, kind, cx, cy, l.icon_r);
    if fonts.semibold.is_some() {
        let (_, asc, desc) = fonts.measure("Ag", l.px);
        let baseline = m + (l.h - (asc - desc)) / 2.0 + asc;
        let x0 = cx + l.icon_r + l.gap;
        fonts.draw(&mut pix, &verb, x0, baseline, l.px, (CHARCOAL.0, CHARCOAL.1, CHARCOAL.2, 255));
        if !rest.is_empty() {
            if let Some(d) = circle(x0 + l.verb_w + l.sep_w / 2.0, cy, 1.6 * s) {
                pix.fill_path(&d, &solid(TERRA, 0.9), FillRule::Winding, Transform::identity(), None);
            }
            fonts.draw(&mut pix, &rest, x0 + l.verb_w + l.sep_w, baseline, l.px, (TEXT2.0, TEXT2.1, TEXT2.2, 255));
        }
    }
    pix
}

/// Where the visible pill sits relative to the cursor tip (scaled px).
const PILL_RIGHT: f32 = 17.0;
const PILL_BELOW: f32 = 24.0;
const PILL_LEFT: f32 = 10.0;
const PILL_ABOVE: f32 = 8.0;

/// Cursor + optional label in one sprite. `flip_x`/`flip_y` open the label to the left/up.
pub fn compose_cursor(scale: f32, label: &str, kind: CursorKind, pressed: bool, flip_x: bool, flip_y: bool, fonts: &Fonts) -> Sprite {
    let cur = render_cursor(scale, pressed);
    if label.trim().is_empty() {
        return cur;
    }
    let s = scale.max(0.5);
    let bub = render_bubble(label, Some(kind), scale, fonts);
    let m = (10.0 * s).round() as i32;
    let (hx, hy) = cur.hot;
    let (bw, bh) = (bub.width() as i32, bub.height() as i32);
    let bx = if flip_x { hx - (PILL_LEFT * s) as i32 - (bw - m) } else { hx + (PILL_RIGHT * s) as i32 - m };
    let by = if flip_y { hy - (PILL_ABOVE * s) as i32 - (bh - m) } else { hy + (PILL_BELOW * s) as i32 - m };
    let x0 = bx.min(0);
    let y0 = by.min(0);
    let w = (cur.pixmap.width() as i32).max(bx + bw) - x0;
    let h = (cur.pixmap.height() as i32).max(by + bh) - y0;
    let mut out = new_pixmap(w as u32, h as u32);
    out.draw_pixmap(bx - x0, by - y0, bub.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    out.draw_pixmap(-x0, -y0, cur.pixmap.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    Sprite { pixmap: out, hot: (hx - x0, hy - y0) }
}

/// The label alone, and where its picture goes relative to the tip (v1.5: its own window).
pub fn label_beside(label: &str, kind: CursorKind, scale: f32, flip_x: bool, flip_y: bool, fonts: &Fonts) -> (Pixmap, (i32, i32)) {
    let s = scale.max(0.5);
    let bub = render_bubble(label, Some(kind), scale, fonts);
    let m = (10.0 * s).round() as i32;
    let (bw, bh) = (bub.width() as i32, bub.height() as i32);
    let x = if flip_x { -(PILL_LEFT * s) as i32 - (bw - m) } else { (PILL_RIGHT * s) as i32 - m };
    let y = if flip_y { -(PILL_ABOVE * s) as i32 - (bh - m) } else { (PILL_BELOW * s) as i32 - m };
    (bub, (x, y))
}

/// Size of the visible label pill (for flip decisions without rendering).
pub fn bubble_size(label: &str, scale: f32, fonts: &Fonts) -> (i32, i32) {
    let s = scale.max(0.5);
    let (verb, rest) = split_label(&ellipsize(label, 46));
    let l = pill_layout(&verb, &rest, scale, fonts);
    ((l.w + PILL_RIGHT * s).ceil() as i32, (l.h + PILL_BELOW * s).ceil() as i32)
}

// ───────────────────────────── click pulse ─────────────────────────────

/// Expanding pulse frames for a click (`hot` = centre): one thin ring that opens and thins out —
/// terracotta, for a right-click charcoal. A light edge keeps it readable on any background.
pub fn pulse_frames(scale: f32, n: usize, kind: CursorKind) -> Vec<Sprite> {
    let s = scale.max(0.5);
    let size = (64.0 * s).ceil() as u32;
    let c = size as f32 / 2.0;
    let ink = if kind == CursorKind::RightClick { CHARCOAL } else { TERRA };
    (0..n.max(1))
        .map(|i| {
            let t = (i + 1) as f32 / n.max(1) as f32;
            let e = 1.0 - (1.0 - t).powi(4);
            let mut pix = new_pixmap(size, size);
            let r = (4.0 + 20.0 * e) * s;
            let a = (1.0 - t).powf(1.6);
            if let Some(ring) = circle(c, c, r) {
                let w = (2.6 - 1.7 * e) * s;
                pix.stroke_path(&ring, &solid(WARM_WHITE, a * 0.5), &stroke(w + 1.8 * s), Transform::identity(), None);
                pix.stroke_path(&ring, &solid(ink, a), &stroke(w), Transform::identity(), None);
            }
            Sprite { pixmap: pix, hot: (c as i32, c as i32) }
        })
        .collect()
}

/// One corner of a viewfinder (0 top-left, 1 top-right, 2 bottom-left, 3 bottom-right).
pub fn render_corner(i: usize, scale: f32) -> Sprite {
    let s = scale.max(0.5);
    let size = (34.0 * s).ceil();
    let (a, b) = (5.0 * s, size - 5.0 * s);
    let mut pb = PathBuilder::new();
    // drawn as the top-left one, mirrored for the others
    let m = |x: f32, y: f32| (if i % 2 == 0 { x } else { size - x }, if i < 2 { y } else { size - y });
    let r = 6.0 * s;
    let (p0, p1, q, p2, p3) = (m(a, b), m(a, a + r), m(a, a), m(a + r, a), m(b, a));
    pb.move_to(p0.0, p0.1);
    pb.line_to(p1.0, p1.1);
    pb.quad_to(q.0, q.1, p2.0, p2.1);
    pb.line_to(p3.0, p3.1);
    let mut pix = new_pixmap(size as u32, size as u32);
    if let Some(p) = pb.finish() {
        let id = Transform::identity();
        pix.stroke_path(&p, &solid(SHADOW, 0.35), &stroke(5.4 * s), id, None);
        pix.stroke_path(&p, &solid(WARM_WHITE, 1.0), &stroke(3.2 * s), id, None);
    }
    Sprite { pixmap: pix, hot: (0, 0) }
}

// ───────────────────────────── target lock ─────────────────────────────

/// A thin outline around a w×h element, `inflate` px outside it, with the faintest tint.
/// `hot` = where the element's top-left corner sits inside the sprite.
pub fn render_lock_rect(w: i32, h: i32, inflate: f32, scale: f32) -> Sprite {
    let s = scale.max(0.5);
    let m = (6.0 * s + inflate).ceil() as i32;
    let (pw, ph) = ((w.max(1) + 2 * m) as u32, (h.max(1) + 2 * m) as u32);
    let mut pix = new_pixmap(pw, ph);
    let (x, y) = (m as f32 - inflate, m as f32 - inflate);
    let (rw, rh) = (w as f32 + 2.0 * inflate, h as f32 + 2.0 * inflate);
    let rad = (7.0 * s).min(rh / 2.0);
    if let Some(ring) = rounded_rect(x, y, rw, rh, rad) {
        let id = Transform::identity();
        pix.fill_path(&ring, &solid(TERRA_LIGHT, 0.06), FillRule::Winding, id, None);
        pix.stroke_path(&ring, &solid(WARM_WHITE, 0.45), &stroke(3.2 * s), id, None);
        pix.stroke_path(&ring, &solid(TERRA, 0.85), &stroke(1.4 * s), id, None);
    }
    Sprite { pixmap: pix, hot: (m, m) }
}

// ───────────────────────────── caret glow ─────────────────────────────

/// A soft terracotta caret, `h` px tall (`hot` = its top centre).
pub fn render_caret(h: i32, scale: f32) -> Sprite {
    let s = scale.max(0.5);
    let h = (h.max(10) as f32).min(60.0 * s);
    let m = 9.0 * s;
    let (w, ph) = ((2.0 * m + 2.0 * s).ceil() as u32, (h + 2.0 * m).ceil() as u32);
    let mut pix = new_pixmap(w, ph);
    let cx = w as f32 / 2.0;
    let id = Transform::identity();
    if let Some(bar) = rounded_rect(cx - 1.1 * s, m, 2.2 * s, h, 1.1 * s) {
        if let Some(halo) = rounded_rect(cx - 4.0 * s, m - 2.0 * s, 8.0 * s, h + 4.0 * s, 4.0 * s) {
            glow(&mut pix, &halo, TERRA_LIGHT, 0.45, 3.0 * s, (0.0, 0.0), 0.0);
        }
        pix.fill_path(&bar, &solid(TERRA, 1.0), FillRule::Winding, id, None);
    }
    Sprite { pixmap: pix, hot: (cx.round() as i32, m.round() as i32) }
}

// ───────────────────────────── scroll chevrons ─────────────────────────────

/// Three chevrons drifting in `dir` (frames; `hot` = centre).
pub fn chevron_frames(dir: Dir, scale: f32, n: usize) -> Vec<Sprite> {
    let s = scale.max(0.5);
    let size = (76.0 * s).ceil() as u32;
    let c = size as f32 / 2.0;
    let (ux, uy) = match dir {
        Dir::Up => (0.0f32, -1.0f32),
        Dir::Down => (0.0, 1.0),
        Dir::Left => (-1.0, 0.0),
        Dir::Right => (1.0, 0.0),
    };
    (0..n.max(1))
        .map(|i| {
            let t = (i + 1) as f32 / n.max(1) as f32;
            let mut pix = new_pixmap(size, size);
            let drift = (t * 10.0 - 5.0) * s;
            for k in 0..3 {
                let off = (k as f32 - 1.0) * 8.5 * s + drift;
                let (px, py) = (c + ux * off, c + uy * off);
                // wing vectors: back along -u, sideways along the normal
                let (nx, ny) = (-uy, ux);
                let (bx, by) = (px - ux * 5.5 * s, py - uy * 5.5 * s);
                let mut pb = PathBuilder::new();
                pb.move_to(bx + nx * 8.0 * s, by + ny * 8.0 * s);
                pb.line_to(px, py);
                pb.line_to(bx - nx * 8.0 * s, by - ny * 8.0 * s);
                let fade = (std::f32::consts::PI * t).sin();
                let a = (fade * (0.5 + 0.25 * k as f32)).min(1.0);
                if let Some(p) = pb.finish() {
                    pix.stroke_path(&p, &solid(WARM_WHITE, a * 0.9), &stroke(5.0 * s), Transform::identity(), None);
                    pix.stroke_path(&p, &solid(TERRA, a), &stroke(2.6 * s), Transform::identity(), None);
                }
            }
            Sprite { pixmap: pix, hot: (c as i32, c as i32) }
        })
        .collect()
}

// ───────────────────────────── drag path ─────────────────────────────

/// The drag path from (x1,y1) to (x2,y2) drawn up to fraction `t` along the agent's curve.
/// `hot` = where (x1,y1) sits inside the sprite.
pub fn render_path(x1: i32, y1: i32, x2: i32, y2: i32, t: f32, scale: f32) -> Sprite {
    use phase_types::motion::{path_point, ARC};
    let s = scale.max(0.5);
    let m = (14.0 * s).ceil() as i32;
    // bounding box of the curve (sampled)
    let pts: Vec<(f64, f64)> = (0..=48)
        .map(|i| path_point(x1 as f64, y1 as f64, x2 as f64, y2 as f64, i as f64 / 48.0, ARC))
        .collect();
    let minx = pts.iter().map(|p| p.0).fold(f64::MAX, f64::min).floor() as i32;
    let miny = pts.iter().map(|p| p.1).fold(f64::MAX, f64::min).floor() as i32;
    let maxx = pts.iter().map(|p| p.0).fold(f64::MIN, f64::max).ceil() as i32;
    let maxy = pts.iter().map(|p| p.1).fold(f64::MIN, f64::max).ceil() as i32;
    let (ox, oy) = (minx - m, miny - m);
    let mut pix = new_pixmap((maxx - minx + 2 * m) as u32, (maxy - miny + 2 * m) as u32);
    let upto = ((t.clamp(0.0, 1.0) * 48.0).round() as usize).max(1);
    let mut pb = PathBuilder::new();
    pb.move_to((pts[0].0 as i32 - ox) as f32, (pts[0].1 as i32 - oy) as f32);
    for p in pts.iter().take(upto + 1).skip(1) {
        pb.line_to((p.0 - ox as f64) as f32, (p.1 - oy as f64) as f32);
    }
    let id = Transform::identity();
    if let Some(p) = pb.finish() {
        pix.stroke_path(&p, &solid(WARM_WHITE, 0.85), &stroke(5.2 * s), id, None);
        pix.stroke_path(&p, &solid(TERRA, 0.8), &stroke(2.4 * s), id, None);
    }
    let start = ((x1 - ox) as f32, (y1 - oy) as f32);
    if let Some(c) = circle(start.0, start.1, 4.6 * s) {
        pix.fill_path(&c, &solid(WARM_WHITE, 1.0), FillRule::Winding, id, None);
        pix.stroke_path(&c, &solid(TERRA, 0.95), &stroke(1.8 * s), id, None);
    }
    let end = pts[upto.min(48)];
    if let Some(c) = circle((end.0 - ox as f64) as f32, (end.1 - oy as f64) as f32, 3.0 * s) {
        pix.fill_path(&c, &solid(TERRA, 0.95), FillRule::Winding, id, None);
    }
    Sprite { pixmap: pix, hot: (x1 - ox, y1 - oy) }
}

// ───────────────────────────── highlight box ─────────────────────────────

/// Calm terracotta frame around a w×h box plus an optional label pill under it.
/// `hot` = where the box's top-left corner sits inside the sprite.
pub fn render_highlight(w: i32, h: i32, label: &str, scale: f32, fonts: &Fonts) -> Sprite {
    let s = scale.max(0.5);
    let m = (20.0 * s).round() as i32;
    let lab = (!label.trim().is_empty()).then(|| render_bubble(label, None, scale, fonts));
    let lab_x = (m - (12.0 * s) as i32).max(0);
    let lab_y = m + h.max(1) + (2.0 * s) as i32;
    let width = (w.max(1) + 2 * m).max(lab.as_ref().map(|l| lab_x + l.width() as i32).unwrap_or(0));
    let height = (h.max(1) + 2 * m).max(lab.as_ref().map(|l| lab_y + l.height() as i32).unwrap_or(0));
    let mut pix = new_pixmap(width as u32, height as u32);
    let g = 4.0 * s;
    if let Some(ring) = rounded_rect(m as f32 - g, m as f32 - g, w as f32 + 2.0 * g, h as f32 + 2.0 * g, 9.0 * s) {
        let id = Transform::identity();
        pix.fill_path(&ring, &solid(TERRA_LIGHT, 0.08), FillRule::Winding, id, None);
        pix.stroke_path(&ring, &solid(TERRA_LIGHT, 0.12), &stroke(10.0 * s), id, None);
        pix.stroke_path(&ring, &solid(TERRA_LIGHT, 0.2), &stroke(5.0 * s), id, None);
        pix.stroke_path(&ring, &solid(TERRA, 0.95), &stroke(2.2 * s), id, None);
    }
    if let Some(l) = lab {
        pix.draw_pixmap(lab_x, lab_y, l.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    }
    Sprite { pixmap: pix, hot: (m, m) }
}

// ───────────────────────────── edge glow ─────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Top,
    Bottom,
    Left,
    Right,
}

/// A thin warm strip along one screen edge fading inwards, softer towards the corners.
pub fn render_edge(length: u32, thickness: u32, side: Side) -> Pixmap {
    let t = thickness.max(4);
    let horiz = matches!(side, Side::Top | Side::Bottom);
    let (w, h) = if horiz { (length.max(1), t) } else { (t, length.max(1)) };
    let mut pix = new_pixmap(w, h);
    let len = length.max(2) as f32;
    let data = pix.data_mut();
    for y in 0..h {
        for x in 0..w {
            let (pos, depth) = if horiz { (x, y) } else { (y, x) };
            let d = match side {
                Side::Top | Side::Left => depth,
                Side::Bottom | Side::Right => t - 1 - depth,
            };
            let k = pos as f32 / (len - 1.0);
            let corner = (k.min(1.0 - k) * 8.0).clamp(0.0, 1.0);
            let a = 0.55 * (-(d as f32) / t as f32 * 3.6).exp() * (0.35 + 0.65 * corner);
            let (r, g, b) = (lerp(TERRA.0, TERRA_LIGHT.0, k), lerp(TERRA.1, TERRA_LIGHT.1, k), lerp(TERRA.2, TERRA_LIGHT.2, k));
            let i = ((y * w + x) * 4) as usize;
            let a8 = (a * 255.0).round() as u32;
            data[i] = (r as u32 * a8 / 255) as u8;
            data[i + 1] = (g as u32 * a8 / 255) as u8;
            data[i + 2] = (b as u32 * a8 / 255) as u8;
            data[i + 3] = a8 as u8;
        }
    }
    pix
}

fn lerp(a: u8, b: u8, t: f32) -> u8 {
    (a as f32 + (b as f32 - a as f32) * t).round().clamp(0.0, 255.0) as u8
}

/// Composite `sprite` onto `dst` with its hot spot at (x, y) (for previews/tests).
pub fn stamp(dst: &mut Pixmap, sprite: &Sprite, x: i32, y: i32) {
    stamp_alpha(dst, sprite, x, y, 1.0);
}

pub fn stamp_alpha(dst: &mut Pixmap, sprite: &Sprite, x: i32, y: i32, opacity: f32) {
    dst.draw_pixmap(x - sprite.hot.0, y - sprite.hot.1, sprite.pixmap.as_ref(), &PixmapPaint { opacity, ..Default::default() }, Transform::identity(), None);
}

/// Alpha mask from a pixmap (exposed for the overlay's hit tests and previews).
pub fn alpha_mask(p: &Pixmap) -> Option<Mask> {
    Some(Mask::from_pixmap(p.as_ref(), MaskType::Alpha))
}


// ───────────────────────────── notes ("show me", v0.6.6) ─────────────────────────────


fn polyline(pts: &[(f32, f32)]) -> Option<SkPath> {
    let (first, rest) = pts.split_first()?;
    let mut pb = PathBuilder::new();
    pb.move_to(first.0, first.1);
    for p in rest {
        pb.line_to(p.0, p.1);
    }
    pb.finish()
}

/// Margin around the noted box inside the sprite (room for the stroke, the arrow and the label).
fn note_margin(shape: NoteShape, s: f32) -> f32 {
    match shape {
        NoteShape::Arrow => 118.0 * s,
        _ => 36.0 * s,
    }
}

/// The marker's points for progress `e` ∈ [0,1] (already eased), box at (bx,by) w×h.
fn note_points(shape: NoteShape, bx: f32, by: f32, w: f32, h: f32, e: f32, s: f32) -> Vec<(f32, f32)> {
    let mut v = Vec::new();
    match shape {
        NoteShape::Circle => {
            // a quick hand-drawn ring: starts upper-left, goes round once and overshoots a little
            let (cx, cy) = (bx + w / 2.0, by + h / 2.0);
            let rx = (w / 2.0 + 16.0 * s).max(22.0 * s);
            let ry = (h / 2.0 + 13.0 * s).max(18.0 * s);
            let n = 110usize;
            let sweep = std::f32::consts::TAU * 1.09;
            let start = -2.25f32;
            let tilt = -0.06f32;
            let upto = ((n as f32) * e).ceil() as usize;
            for i in 0..=upto.min(n) {
                let a = start + sweep * i as f32 / n as f32;
                let wob = 1.0 + 0.035 * (2.0 * a + 0.7).sin() + 0.012 * (5.0 * a).sin();
                // the end of the stroke drifts slightly outward, like a real pen loop
                let drift = 1.0 + 0.05 * (i as f32 / n as f32).powi(3);
                let (x, y) = (rx * wob * drift * a.cos(), ry * wob * drift * a.sin());
                v.push((cx + x * tilt.cos() - y * tilt.sin(), cy + x * tilt.sin() + y * tilt.cos()));
            }
        }
        NoteShape::Box => {
            let g = 9.0 * s;
            let (x0, y0, x1, y1) = (bx - g, by - g, bx + w + g, by + h + g);
            let corners = [(x0, y0), (x1, y0), (x1, y1), (x0, y1), (x0, y0 + 0.0), (x0 + 14.0 * s, y0 - 1.5 * s)];
            let mut segs: Vec<((f32, f32), (f32, f32), f32)> = Vec::new();
            let mut total = 0.0;
            for k in 0..corners.len() - 1 {
                let (a, b) = (corners[k], corners[k + 1]);
                let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
                segs.push((a, b, len));
                total += len;
            }
            let goal = total * e;
            let mut acc = 0.0;
            v.push(corners[0]);
            for (a, b, len) in segs {
                if acc + len <= goal {
                    v.push(b);
                    acc += len;
                } else {
                    let f = ((goal - acc) / len.max(1e-3)).clamp(0.0, 1.0);
                    v.push((a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f));
                    break;
                }
            }
        }
        NoteShape::Underline => {
            let (x0, x1, y) = (bx - 6.0 * s, bx + w + 6.0 * s, by + h + 9.0 * s);
            let n = 60usize;
            let upto = ((n as f32) * e).ceil() as usize;
            for i in 0..=upto.min(n) {
                let f = i as f32 / n as f32;
                let x = x0 + (x1 - x0) * f;
                v.push((x, y + 2.4 * s * (x / (13.0 * s)).sin() + 1.5 * s * f));
            }
        }
        NoteShape::Arrow => {
            // from the lower left towards the box's left edge, gently curved
            let end = (bx - 7.0 * s, by + h * 0.62);
            let start = (end.0 - 92.0 * s, end.1 + 78.0 * s);
            let ctrl = (start.0 + 8.0 * s, end.1 + 6.0 * s);
            let n = 40usize;
            let upto = ((n as f32) * e).ceil() as usize;
            for i in 0..=upto.min(n) {
                let t = i as f32 / n as f32;
                let u = 1.0 - t;
                v.push((u * u * start.0 + 2.0 * u * t * ctrl.0 + t * t * end.0, u * u * start.1 + 2.0 * u * t * ctrl.1 + t * t * end.1));
            }
        }
        NoteShape::Spot => {}
    }
    v
}

/// A pen-like marker around a w×h box; `t` ∈ [0,1] = how much of the stroke is drawn.
/// `hot` = where the box's top-left sits inside the sprite. The sprite size does not depend on `t`.
pub fn render_note(shape: NoteShape, w: i32, h: i32, t: f32, label: &str, scale: f32, fonts: &Fonts) -> Sprite {
    let s = scale.max(0.5);
    let (w, h) = (w.max(6) as f32, h.max(6) as f32);
    let t = t.clamp(0.0, 1.0);
    let e = 1.0 - (1.0 - t).powi(3);
    let m = note_margin(shape, s);
    let lab = (!label.trim().is_empty()).then(|| render_bubble(label, None, scale, fonts));
    let (lw, lh) = lab.as_ref().map(|l| (l.width() as f32, l.height() as f32)).unwrap_or((0.0, 0.0));
    let pw = (w + 2.0 * m).max(m + lw);
    let ph = h + 2.0 * m + lh;
    let mut pix = new_pixmap(pw.ceil() as u32, ph.ceil() as u32);
    let (bx, by) = (m, m);
    let id = Transform::identity();
    if shape == NoteShape::Spot {
        let g = 10.0 * s;
        if let Some(r) = rounded_rect(bx - g, by - g * 0.6, w + 2.0 * g, h + 1.2 * g, (h * 0.5).min(18.0 * s)) {
            pix.fill_path(&r, &solid(TERRA_LIGHT, 0.26 * e), FillRule::Winding, id, None);
            pix.stroke_path(&r, &solid(TERRA, 0.35 * e), &stroke(1.4 * s), id, None);
        }
    } else {
        let pts = note_points(shape, bx, by, w, h, e, s);
        if let Some(p) = polyline(&pts).filter(|_| pts.len() >= 2) {
            pix.stroke_path(&p, &solid(TERRA_LIGHT, 0.20), &stroke(10.0 * s), id, None);
            pix.stroke_path(&p, &solid(TERRA, 0.96), &stroke(3.4 * s), id, None);
            if shape == NoteShape::Arrow && e > 0.88 {
                let n = pts.len();
                let (a, b) = (pts[n.saturating_sub(4)], pts[n - 1]);
                let ang = (b.1 - a.1).atan2(b.0 - a.0);
                let k = ((e - 0.88) / 0.12).clamp(0.0, 1.0);
                let len = 15.0 * s * k;
                for d in [2.55f32, -2.55] {
                    let q = (b.0 + len * (ang + d).cos(), b.1 + len * (ang + d).sin());
                    if let Some(hp) = polyline(&[q, b]) {
                        pix.stroke_path(&hp, &solid(TERRA, 0.96), &stroke(3.4 * s), id, None);
                    }
                }
            }
        }
    }
    if let Some(l) = lab {
        let a = ((t - 0.55) / 0.45).clamp(0.0, 1.0);
        if a > 0.0 {
            // under the shape; for the arrow at its tail (lower left)
            let ly = match shape {
                NoteShape::Underline => by + h + 16.0 * s,
                NoteShape::Arrow => by + h * 0.62 + 84.0 * s,
                _ => by + h + 14.0 * s,
            } - 10.0 * s;
            let lx = match shape {
                NoteShape::Arrow => bx - 7.0 * s - 92.0 * s - 0.5 * lw + 10.0 * s,
                _ => bx - 10.0 * s,
            }
            .max(0.0);
            pix.draw_pixmap(lx as i32, ly as i32, l.as_ref(), &PixmapPaint { opacity: a, ..Default::default() }, id, None);
        }
    }
    Sprite { pixmap: pix, hot: (bx as i32, by as i32) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fonts() -> Fonts {
        Fonts::load()
    }

    fn alpha_at(p: &Pixmap, x: u32, y: u32) -> u8 {
        p.data()[((y * p.width() + x) * 4 + 3) as usize]
    }

    fn rgb_at(p: &Pixmap, x: u32, y: u32) -> (u8, u8, u8, u8) {
        let i = ((y * p.width() + x) * 4) as usize;
        let d = p.data();
        (d[i], d[i + 1], d[i + 2], d[i + 3])
    }

    #[test]
    fn cursor_is_charcoal_with_light_outline() {
        let c = render_cursor(1.0, false);
        let (hx, hy) = c.hot;
        let (r, g, b, a) = rgb_at(&c.pixmap, hx as u32 + 5, hy as u32 + 9);
        assert!(a > 240, "body solid");
        assert!(r < 80 && g < 80 && b < 80, "dark body, got {r},{g},{b}");
        // on the left edge: the warm-white rim
        let (r, _, _, a) = rgb_at(&c.pixmap, hx as u32 + 1, hy as u32 + 9);
        assert!(a > 150 && r as u32 * 255 / a.max(1) as u32 > 200, "light outline");
        assert_eq!(alpha_at(&c.pixmap, c.pixmap.width() - 1, 0), 0, "top-right corner transparent");
        assert!(render_cursor(1.5, true).pixmap.width() > c.pixmap.width());
    }

    #[test]
    fn premultiplied_invariant() {
        let c = compose_cursor(1.25, "Click · Kaydet", CursorKind::Click, false, false, false, &fonts());
        for px in c.pixmap.data().chunks_exact(4) {
            assert!(px[0] <= px[3] && px[1] <= px[3] && px[2] <= px[3]);
        }
        let bgra = to_premul_bgra(&c.pixmap);
        assert_eq!(bgra.len(), c.pixmap.data().len());
        assert_eq!(bgra[2], c.pixmap.data()[0]);
    }

    #[test]
    fn pill_is_light_and_grows_with_text() {
        let f = fonts();
        let short = render_bubble("OK", Some(CursorKind::Click), 1.0, &f);
        let long = render_bubble("Type · “Alışveriş listesi: süt, ekmek”", Some(CursorKind::Type), 1.0, &f);
        if f.semibold.is_some() {
            assert!(long.width() > short.width() + 100);
        }
        // pill body is light (not the old dark glass)
        let (r, g, b, a) = rgb_at(&long, long.width() - 20, long.height() / 2);
        assert!(a > 200 && r > 200 && g > 190 && b > 180, "light pill, got {r},{g},{b},{a}");
        let right = compose_cursor(1.0, "Click · Save", CursorKind::Click, false, false, false, &f);
        let left = compose_cursor(1.0, "Click · Save", CursorKind::Click, false, true, true, &f);
        assert!(left.hot.0 > right.hot.0 && left.hot.1 > right.hot.1);
    }

    #[test]
    fn pulses_fade_and_right_click_differs() {
        let fr = pulse_frames(1.0, 16, CursorKind::Click);
        assert_eq!(fr.len(), 16);
        let sum = |p: &Pixmap| p.data().chunks_exact(4).map(|c| c[3] as u64).sum::<u64>();
        assert!(sum(&fr[2].pixmap) > sum(&fr[15].pixmap));
        let rr = pulse_frames(1.0, 16, CursorKind::RightClick);
        assert_ne!(fr[4].pixmap.data(), rr[4].pixmap.data());
    }

    #[test]
    fn lock_caret_chevrons_path() {
        let l = render_lock_rect(120, 30, 6.0, 1.0);
        assert!(l.pixmap.width() >= 120 + 24);
        // the ring passes 6 px left of the element's left edge (mid-height)
        let y = (l.hot.1 + 15) as u32;
        let x = (l.hot.0 - 6) as u32;
        assert!(alpha_at(&l.pixmap, x, y) > 150);
        // the viewfinder's corners: the bend is in the corner each one stands for
        for (i, (x, y)) in [(6, 6), (28, 6), (6, 28), (28, 28)].iter().enumerate() {
            let k = render_corner(i, 1.0).pixmap;
            let near = |x: u32, y: u32| (0..3).any(|d| alpha_at(&k, x + d - 1, y + d - 1) > 200 || alpha_at(&k, x + d - 1, y + 1 - d) > 200);
            assert!(near(*x, *y), "corner {i}");
            assert!(!near(17, 17), "corner {i} is open in the middle");
        }
        let c = render_caret(18, 1.0);
        assert!(alpha_at(&c.pixmap, c.hot.0 as u32, c.hot.1 as u32 + 9) > 240);
        let ch = chevron_frames(Dir::Down, 1.0, 12);
        assert_eq!(ch.len(), 12);
        let mid: u64 = ch[5].pixmap.data().chunks_exact(4).map(|c| c[3] as u64).sum();
        assert!(mid > 0);
        let path = render_path(100, 100, 400, 260, 1.0, 1.0);
        assert!(alpha_at(&path.pixmap, path.hot.0 as u32, path.hot.1 as u32) > 200, "start dot");
        assert!(path.pixmap.width() >= 300);
    }

    #[test]
    fn highlight_and_edge() {
        let h = render_highlight(120, 40, "Önce burayı kaydet", 1.0, &fonts());
        assert!(h.pixmap.width() >= 120 + 40);
        let e = render_edge(800, 12, Side::Left);
        assert_eq!((e.width(), e.height()), (12, 800));
        assert!(alpha_at(&e, 0, 400) > alpha_at(&e, 11, 400));
        let e = render_edge(800, 12, Side::Bottom);
        assert!(alpha_at(&e, 400, 11) > alpha_at(&e, 400, 0));
        assert!(alpha_at(&e, 400, 11) > alpha_at(&e, 2, 11), "softer at the corners");
    }

    #[test]
    fn blur_spreads_and_keeps_mass() {
        let mut p = new_pixmap(41, 41);
        if let Some(c) = circle(20.0, 20.0, 4.0) {
            p.fill_path(&c, &solid((255, 255, 255), 1.0), FillRule::Winding, Transform::identity(), None);
        }
        let before: u64 = p.data().chunks_exact(4).map(|c| c[3] as u64).sum();
        blur(&mut p, 3.0);
        let after: u64 = p.data().chunks_exact(4).map(|c| c[3] as u64).sum();
        assert!(alpha_at(&p, 20, 28) > 0, "spread outward");
        let ratio = after as f64 / before as f64;
        assert!((0.85..1.15).contains(&ratio), "mass ratio {ratio}");
    }

    #[test]
    fn text_measure_and_ellipsis() {
        assert_eq!(ellipsize("  a   b  ", 10), "a b");
        assert_eq!(ellipsize("abcdefghij", 5), "abcd…");
        assert_eq!(split_label("Click · Save"), ("Click".to_string(), "Save".to_string()));
        assert_eq!(split_label("Typing…"), ("Typing…".to_string(), String::new()));
        let f = fonts();
        if f.semibold.is_some() {
            let (w1, _, _) = f.measure("iiii", 13.0);
            let (w2, _, _) = f.measure("WWWW", 13.0);
            assert!(w2 > w1);
        }
        let n = Fonts::none();
        let b = render_bubble("hello", Some(CursorKind::Key), 1.0, &n);
        assert!(b.width() > 20);
    }

    #[test]
    fn notes() {
        let f = fonts();
        for shape in [NoteShape::Circle, NoteShape::Box, NoteShape::Underline, NoteShape::Arrow, NoteShape::Spot] {
            let a = render_note(shape, 120, 40, 0.2, "Mesajlar", 1.0, &f);
            let b = render_note(shape, 120, 40, 1.0, "Mesajlar", 1.0, &f);
            assert_eq!((a.pixmap.width(), a.pixmap.height()), (b.pixmap.width(), b.pixmap.height()), "{shape:?}: size must not change while drawing");
            let ink = |p: &Pixmap| p.data().chunks(4).filter(|c| c[3] > 40).count();
            assert!(ink(&b.pixmap) > ink(&a.pixmap), "{shape:?}: more ink when fully drawn");
            assert!(b.hot.0 > 0 && b.hot.1 > 0);
        }
    }
}
