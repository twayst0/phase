//! Frame processing: fingerprint, difference, downscale, JPEG, Set-of-Marks, tiny bitmap text,
//! and the "has the screen settled?" waiter (port of phase/core/frames.py).
//!
//! Speed note: instead of a fixed `sleep(1)` after an action we wait until the screen actually
//! changes and settles. That is 60–300 ms after most actions.

use crate::elements::{CoordSpace, El};
use phase_types::{Frame, Rect};
use std::time::{Duration, Instant};

pub const FP_SUB: usize = 2;
pub const FP_BLOCK: usize = 4;

/// Block-average summary of the green channel (≈ 8×8 screen-pixel blocks).
#[derive(Debug, Clone, PartialEq)]
pub struct Fingerprint {
    /// the monitor it is of (its top-left on the desktop): two monitors are never alike
    pub at: (i32, i32),
    pub w: usize,
    pub h: usize,
    pub data: Vec<u8>,
}

pub fn fingerprint(f: &Frame) -> Fingerprint {
    Fingerprint { at: f.at, ..fingerprint_bgra(&f.bgra, f.width as usize, f.height as usize) }
}

impl Fingerprint {
    /// Can the two be compared block by block?
    pub fn like(&self, o: &Fingerprint) -> bool {
        self.w == o.w && self.h == o.h && self.at == o.at
    }
}

pub fn fingerprint_bgra(px: &[u8], w: usize, h: usize) -> Fingerprint {
    let gw = w.div_ceil(FP_SUB);
    let gh = h.div_ceil(FP_SUB);
    let stride = w * 4;
    let g = |gx: usize, gy: usize| -> u8 {
        let i = (gy * FP_SUB) * stride + (gx * FP_SUB) * 4 + 1;
        *px.get(i).unwrap_or(&0)
    };
    if gw < FP_BLOCK || gh < FP_BLOCK {
        let mut data = Vec::with_capacity(gw * gh);
        for y in 0..gh {
            for x in 0..gw {
                data.push(g(x, y));
            }
        }
        return Fingerprint { at: (0, 0), w: gw, h: gh, data };
    }
    let bw = gw / FP_BLOCK;
    let bh = gh / FP_BLOCK;
    let mut data = vec![0u8; bw * bh];
    for by in 0..bh {
        for bx in 0..bw {
            let mut s: u32 = 0;
            for dy in 0..FP_BLOCK {
                let row = ((by * FP_BLOCK + dy) * FP_SUB) * stride;
                for dx in 0..FP_BLOCK {
                    let i = row + ((bx * FP_BLOCK + dx) * FP_SUB) * 4 + 1;
                    s += *px.get(i).unwrap_or(&0) as u32;
                }
            }
            data[by * bw + bx] = (s / (FP_BLOCK * FP_BLOCK) as u32) as u8;
        }
    }
    Fingerprint { at: (0, 0), w: bw, h: bh, data }
}

/// Number of blocks that differ by more than `thr` (1<<30 when shapes differ).
pub fn changed_blocks(a: Option<&Fingerprint>, b: Option<&Fingerprint>, thr: u8) -> usize {
    match (a, b) {
        (Some(a), Some(b)) if a.like(b) => {
            a.data.iter().zip(&b.data).filter(|(x, y)| x.abs_diff(**y) > thr).count()
        }
        _ => 1 << 30,
    }
}

pub fn diff_fraction(a: Option<&Fingerprint>, b: Option<&Fingerprint>, thr: u8) -> f64 {
    match (a, b) {
        (Some(a), Some(_)) if !a.data.is_empty() => {
            let c = changed_blocks(a.into(), b, thr);
            if c >= 1 << 30 {
                1.0
            } else {
                c as f64 / a.data.len() as f64
            }
        }
        _ => 1.0,
    }
}

/// v2.0: has the page gone while the next one is not there yet? Much of what was drawn in `r`
/// (screen px) is flat now, and little has come in its place. (Spotify's search leaves its pane
/// empty for half a second; the agent got that view, opened the picture, and waited for words.)
pub fn emptied(was: &Fingerprint, now: &Fingerprint, r: Rect, screen: (u32, u32)) -> bool {
    if !was.like(now) || was.w < 2 || was.h < 2 {
        return false;
    }
    let r = r.shift(-was.at.0, -was.at.1);
    let (sx, sy) = (screen.0.max(1) as f64 / was.w as f64, screen.1.max(1) as f64 / was.h as f64);
    let (x0, y0) = ((r.x.max(0) as f64 / sx) as usize, (r.y.max(0) as f64 / sy) as usize);
    let (x1, y1) = ((((r.x + r.w) as f64 / sx) as usize).min(was.w - 1), (((r.y + r.h) as f64 / sy) as usize).min(was.h - 1));
    let drawn = |f: &Fingerprint, i: usize| f.data[i].abs_diff(f.data[i + 1]) > 6 || f.data[i].abs_diff(f.data[i + f.w]) > 6;
    let (mut had, mut gone, mut come) = (0usize, 0usize, 0usize);
    for y in y0..y1 {
        for x in x0..x1 {
            let i = y * was.w + x;
            match (drawn(was, i), drawn(now, i)) {
                (true, true) => had += 1,
                (true, false) => {
                    had += 1;
                    gone += 1;
                }
                (false, true) => come += 1,
                _ => {}
            }
        }
    }
    had >= 60 && gone * 10 >= had * 4 && come * 4 < gone
}

/// RGB image (3 bytes per pixel).
#[derive(Debug, Clone)]
pub struct Rgb {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
}

/// BGRA frame → RGB at (tw, th) with area averaging (box filter). Same size = plain conversion.
pub fn downscale_bgra(src: &[u8], sw: usize, sh: usize, tw: usize, th: usize) -> Rgb {
    let tw = tw.max(1);
    let th = th.max(1);
    let mut out = vec![0u8; tw * th * 3];
    let stride = sw * 4;
    if tw == sw && th == sh {
        for y in 0..sh {
            for x in 0..sw {
                let i = y * stride + x * 4;
                let o = (y * tw + x) * 3;
                out[o] = src[i + 2];
                out[o + 1] = src[i + 1];
                out[o + 2] = src[i];
            }
        }
        return Rgb { w: tw, h: th, px: out };
    }
    let xr: Vec<(usize, usize)> = (0..tw)
        .map(|x| {
            let a = x * sw / tw;
            let b = ((x + 1) * sw / tw).max(a + 1).min(sw);
            (a, b)
        })
        .collect();
    let mut acc = vec![0u32; tw * 3];
    for y in 0..th {
        let y0 = y * sh / th;
        let y1 = ((y + 1) * sh / th).max(y0 + 1).min(sh);
        acc.iter_mut().for_each(|v| *v = 0);
        for sy in y0..y1 {
            let row = &src[sy * stride..sy * stride + stride];
            for (x, &(a, b)) in xr.iter().enumerate() {
                let (mut r, mut g, mut bl) = (0u32, 0u32, 0u32);
                for sx in a..b {
                    let i = sx * 4;
                    bl += row[i] as u32;
                    g += row[i + 1] as u32;
                    r += row[i + 2] as u32;
                }
                acc[x * 3] += r;
                acc[x * 3 + 1] += g;
                acc[x * 3 + 2] += bl;
            }
        }
        let rows = (y1 - y0) as u32;
        for (x, &(a, b)) in xr.iter().enumerate() {
            let n = rows * (b - a) as u32;
            let o = (y * tw + x) * 3;
            out[o] = ((acc[x * 3] + n / 2) / n) as u8;
            out[o + 1] = ((acc[x * 3 + 1] + n / 2) / n) as u8;
            out[o + 2] = ((acc[x * 3 + 2] + n / 2) / n) as u8;
        }
    }
    Rgb { w: tw, h: th, px: out }
}

pub fn downscale_rgb(src: &Rgb, max_w: usize) -> Rgb {
    if src.w <= max_w {
        return src.clone();
    }
    let th = ((src.h as f64 * max_w as f64 / src.w as f64).round() as usize).max(1);
    // reuse the BGRA path by expanding (thumbnails are small; simplicity wins)
    let mut bgra = vec![0u8; src.w * src.h * 4];
    for i in 0..src.w * src.h {
        bgra[i * 4] = src.px[i * 3 + 2];
        bgra[i * 4 + 1] = src.px[i * 3 + 1];
        bgra[i * 4 + 2] = src.px[i * 3];
    }
    downscale_bgra(&bgra, src.w, src.h, max_w, th)
}

pub fn encode_jpeg(img: &Rgb, quality: u8) -> Vec<u8> {
    let mut out = Vec::with_capacity(img.w * img.h / 4);
    let enc = jpeg_encoder::Encoder::new(&mut out, quality.clamp(1, 100));
    if enc.encode(&img.px, img.w as u16, img.h as u16, jpeg_encoder::ColorType::Rgb).is_err() {
        return Vec::new();
    }
    out
}

// ── drawing (RGB) ──────────────────────────────────────────────────────────────────────────────

pub fn fill_rect(img: &mut Rgb, x0: i32, y0: i32, x1: i32, y1: i32, c: [u8; 3]) {
    let (x0, y0) = (x0.max(0) as usize, y0.max(0) as usize);
    let (x1, y1) = ((x1.max(0) as usize).min(img.w), (y1.max(0) as usize).min(img.h));
    for y in y0..y1 {
        for x in x0..x1 {
            let o = (y * img.w + x) * 3;
            img.px[o..o + 3].copy_from_slice(&c);
        }
    }
}

pub fn outline_rect(img: &mut Rgb, x0: i32, y0: i32, x1: i32, y1: i32, c: [u8; 3]) {
    fill_rect(img, x0, y0, x1 + 1, y0 + 1, c);
    fill_rect(img, x0, y1, x1 + 1, y1 + 1, c);
    fill_rect(img, x0, y0, x0 + 1, y1 + 1, c);
    fill_rect(img, x1, y0, x1 + 1, y1 + 1, c);
}

/// 8×8 glyph for a char (ASCII + Latin-1; Turkish letters folded to their base letter).
pub fn glyph(c: char) -> [u8; 8] {
    let c = match c {
        'ş' => 's',
        'Ş' => 'S',
        'ğ' => 'g',
        'Ğ' => 'G',
        'ı' => 'i',
        'İ' => 'I',
        '“' | '”' => '"',
        '‘' | '’' => '\'',
        '…' => '~',
        '✓' => 'v',
        c => c,
    };
    let u = c as u32;
    if u < 128 {
        font8x8::legacy::BASIC_LEGACY[u as usize]
    } else if (0xA0..=0xFF).contains(&u) {
        font8x8::legacy::LATIN_LEGACY[(u - 0xA0) as usize]
    } else {
        font8x8::legacy::BASIC_LEGACY['?' as usize]
    }
}

pub fn text_width(s: &str, scale: usize) -> usize {
    s.chars().count() * 8 * scale
}

/// Draw text with the 8×8 font into an RGB image (bit 0 = leftmost pixel). `bold` doubles strokes.
pub fn draw_text(img: &mut Rgb, x: i32, y: i32, s: &str, scale: usize, c: [u8; 3], bold: bool) {
    let mut cx = x;
    for ch in s.chars() {
        let g = glyph(ch);
        for (row, bits) in g.iter().enumerate() {
            for col in 0..8 {
                if bits >> col & 1 == 1 {
                    let px = cx + (col * scale) as i32;
                    let py = y + (row * scale) as i32;
                    let w = scale as i32 + if bold { 1 } else { 0 };
                    fill_rect(img, px, py, px + w, py + scale as i32, c);
                }
            }
        }
        cx += (8 * scale) as i32;
    }
}

const PALETTE: [[u8; 3]; 6] = [[230, 25, 75], [60, 140, 230], [0, 150, 70], [245, 130, 48], [145, 30, 180], [0, 128, 128]];

/// Numbered boxes on the scaled screenshot (interactive elements only).
pub fn draw_som(img: &mut Rgb, elements: &[El], space: &CoordSpace) {
    let sx = space.iw as f64 / space.sw as f64;
    let sy = space.ih as f64 / space.sh as f64;
    for e in elements.iter().filter(|e| e.interactive()) {
        let (x1, y1, x2, y2) = e.bbox;
        let (x1, y1, x2, y2) = (x1 - space.ox, y1 - space.oy, x2 - space.ox, y2 - space.oy);
        let b = ((x1 as f64 * sx) as i32, (y1 as f64 * sy) as i32, (x2 as f64 * sx) as i32, (y2 as f64 * sy) as i32);
        let color = PALETTE[e.id as usize % PALETTE.len()];
        outline_rect(img, b.0, b.1, b.2, b.3, color);
        let label = e.id.to_string();
        let tw = text_width(&label, 1) as i32 + 1;
        let fs = 9;
        let tx = b.0;
        let ty = (b.1 - fs - 2).max(0);
        fill_rect(img, tx, ty, tx + tw + 4, ty + fs + 2, color);
        draw_text(img, tx + 2, ty + 2, &label, 1, [255, 255, 255], true);
    }
}

// ── settle ─────────────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct SettleResult {
    /// something besides the areas that move on their own (a video) changed
    pub changed: bool,
    /// fraction of blocks that changed vs the baseline (moving areas left out)
    pub change: f64,
    /// something changed right at the action's point (even a small icon or its hover)
    pub touched: bool,
    pub ms: f64,
    pub frames: u32,
}

#[derive(Debug, Clone, Copy)]
pub struct SettleOpts {
    pub stable_ms: f64,
    pub quiet_ms: f64,
    pub max_ms: f64,
    pub poll_ms: f64,
    pub min_blocks: usize,
    /// v1.3: how long movement that started with the action (a spinner, a skeleton page, a video
    /// that began to play) counts as "still loading"
    pub loading_ms: f64,
    /// v1.3: return as soon as anything changed (the action ends the task: nobody needs the
    /// settled view)
    pub first_change: bool,
}

impl Default for SettleOpts {
    fn default() -> Self {
        SettleOpts { stable_ms: 60.0, quiet_ms: 220.0, max_ms: 2500.0, poll_ms: 12.0, min_blocks: 3, loading_ms: 600.0, first_change: false }
    }
}

/// What is known about the picture around an action.
#[derive(Debug, Clone, Copy, Default)]
pub struct Scene<'a> {
    /// areas that were already moving before the action (see [`MotionTracker`])
    pub known: Option<&'a Motion>,
    /// where the action happens, in screen pixels
    pub at: Option<(i32, i32)>,
}

/// Areas of the screen that keep moving on their own: a playing video, a stream, an animated
/// avatar (v1.3).
#[derive(Debug, Clone)]
pub struct Motion {
    /// the monitor it was seen on (see [`Fingerprint::at`])
    pub on: (i32, i32),
    pub w: usize,
    pub h: usize,
    pub area: Vec<bool>,
    pub at: Instant,
}

impl Motion {
    pub fn blocks(&self) -> usize {
        self.area.iter().filter(|a| **a).count()
    }

    pub fn of(&self, f: &Fingerprint) -> bool {
        self.w == f.w && self.h == f.h && self.on == f.at
    }

    /// Does the screen (this large) move by itself at this pixel of the desktop?
    pub fn at_px(&self, x: i32, y: i32, sw: u32, sh: u32) -> bool {
        let (x, y) = (x - self.on.0, y - self.on.1);
        if sw == 0 || sh == 0 || x < 0 || y < 0 {
            return false;
        }
        let (bx, by) = (x as usize * self.w / sw as usize, y as usize * self.h / sh as usize);
        bx < self.w && by < self.h && self.area.get(by * self.w + bx).copied().unwrap_or(false)
    }
}

/// Finds areas that keep moving. Fed with the blocks that changed between *different* frames: a
/// 30-fps video polled every 10 ms shows the same picture three times in a row, so counting
/// frame pairs (v1.2) never recognised it — time does.
#[derive(Default)]
pub struct MotionTracker {
    w: usize,
    h: usize,
    count: Vec<u16>,
    first: Vec<f32>,
    last: Vec<f32>,
}

/// changes a block needs, and the time they must span, to count as moving on its own
const RESTLESS_COUNT: u16 = 4;
const RESTLESS_SPAN_MS: f32 = 170.0;
/// a gap longer than this between two changes starts the count again
const RESTLESS_GAP_MS: f32 = 420.0;

impl MotionTracker {
    pub fn push(&mut self, w: usize, h: usize, moved: &[u32], now_ms: f64) {
        if self.w != w || self.h != h {
            *self = MotionTracker { w, h, count: vec![0; w * h], first: vec![0.0; w * h], last: vec![0.0; w * h] };
        }
        let now = now_ms as f32;
        for &i in moved {
            let i = i as usize;
            if self.count[i] == 0 || now - self.last[i] > RESTLESS_GAP_MS {
                self.count[i] = 0;
                self.first[i] = now;
            }
            self.count[i] = self.count[i].saturating_add(1);
            self.last[i] = now;
        }
    }

    /// The moving areas as of `now_ms`: restless blocks grouped (gaps up to 3 blocks); a big
    /// group is a video — its whole rectangle counts, a small one only its neighbourhood.
    pub fn area(&self, now_ms: f64) -> Vec<bool> {
        let (w, h) = (self.w, self.h);
        let mut out = vec![false; w * h];
        let now = now_ms as f32;
        let seed = |i: usize| self.count[i] >= RESTLESS_COUNT && self.last[i] - self.first[i] >= RESTLESS_SPAN_MS && now - self.last[i] < RESTLESS_GAP_MS;
        let seeds: Vec<bool> = (0..w * h).map(seed).collect();
        let mut seen = vec![false; w * h];
        let mut stack: Vec<usize> = Vec::new();
        const REACH: usize = 3;
        for s in 0..w * h {
            if !seeds[s] || seen[s] {
                continue;
            }
            seen[s] = true;
            stack.push(s);
            let mut group = Vec::new();
            while let Some(p) = stack.pop() {
                group.push(p);
                let (x, y) = (p % w, p / w);
                for yy in y.saturating_sub(REACH)..(y + REACH + 1).min(h) {
                    for xx in x.saturating_sub(REACH)..(x + REACH + 1).min(w) {
                        let q = yy * w + xx;
                        if seeds[q] && !seen[q] {
                            seen[q] = true;
                            stack.push(q);
                        }
                    }
                }
            }
            let mut fill = |x1: usize, y1: usize, x2: usize, y2: usize| {
                for yy in y1.saturating_sub(2)..(y2 + 3).min(h) {
                    for xx in x1.saturating_sub(2)..(x2 + 3).min(w) {
                        out[yy * w + xx] = true;
                    }
                }
            };
            if group.len() >= 40 {
                let (mut x1, mut y1, mut x2, mut y2) = (w, h, 0, 0);
                for p in &group {
                    x1 = x1.min(p % w);
                    x2 = x2.max(p % w);
                    y1 = y1.min(p / w);
                    y2 = y2.max(p / w);
                }
                fill(x1, y1, x2, y2);
            } else {
                for p in &group {
                    fill(p % w, p / w, p % w, p / w);
                }
            }
        }
        out
    }
}

/// Watch the screen for a moment (while the model thinks) and report what moves on its own.
/// None when aborted too early to tell.
pub fn watch_motion(mut grab: impl FnMut() -> Option<Fingerprint>, total_ms: f64, step_ms: u64, should_abort: impl Fn() -> bool) -> Option<Motion> {
    let t0 = Instant::now();
    let mut tr = MotionTracker::default();
    let mut prev = grab()?;
    loop {
        std::thread::sleep(Duration::from_millis(step_ms));
        let el = t0.elapsed().as_secs_f64() * 1000.0;
        if should_abort() && el < total_ms * 0.7 {
            return None;
        }
        let fp = grab()?;
        let moved = changed_idx(&fp, Some(&prev), 10)?;
        tr.push(fp.w, fp.h, &moved, el);
        prev = fp;
        if el >= total_ms || should_abort() {
            let area = tr.area(el);
            return Some(Motion { on: prev.at, w: prev.w, h: prev.h, area, at: Instant::now() });
        }
    }
}

/// Wait until the screen changes and settles (blocking; runs on the screen worker).
/// - no change at all → returns after `quiet_ms`
/// - changed → returns when consecutive frames stay equal for `stable_ms`
/// - always returns after `max_ms`
///
/// Areas that moved before the action (`scene.known`) are ignored altogether: a stream playing in
/// the window neither counts as "changed" nor keeps the step waiting (v1.3).
pub fn wait_settle(
    mut grab: impl FnMut() -> Option<Fingerprint>,
    baseline: Option<Fingerprint>,
    o: SettleOpts,
    scene: Scene<'_>,
    should_abort: impl Fn() -> bool,
) -> SettleResult {
    let t0 = Instant::now();
    let mut base_fp = baseline;
    let mut prev_fp = base_fp.clone();
    let mut stable_since: Option<Instant> = None;
    let mut frames = 0u32;
    let mut tracker = MotionTracker::default();
    // blocks that ever differed from the baseline
    let mut ever: Vec<bool> = Vec::new();
    let mut touched = false;
    let mut changed = false;
    let mut learned: Vec<bool> = Vec::new();
    let mut learned_at = 0.0f64;
    // movement nobody knew about before counts as loading for a while
    let soft_ms = if scene.known.is_some() { o.loading_ms } else { o.loading_ms.min(700.0) };
    let count = |ever: &[bool], known: Option<&Motion>, learned: &[bool]| -> usize {
        ever.iter()
            .enumerate()
            .filter(|(i, e)| **e && !known.is_some_and(|m| m.area[*i]) && !learned.get(*i).copied().unwrap_or(false))
            .count()
    };
    let mut known: Option<&Motion> = None;
    loop {
        let now = Instant::now();
        let el = (now - t0).as_secs_f64() * 1000.0;
        if should_abort() {
            break;
        }
        match grab() {
            Some(fp) => {
                frames += 1;
                if base_fp.as_ref().is_none_or(|b| !b.like(&fp)) {
                    base_fp = Some(fp.clone());
                    prev_fp = Some(fp.clone());
                    ever.clear();
                }
                if ever.len() != fp.data.len() {
                    ever = vec![false; fp.data.len()];
                    known = scene.known.filter(|m| m.of(&fp));
                }
                let moved = changed_idx(&fp, prev_fp.as_ref(), 10).unwrap_or_default();
                let fresh = !moved.is_empty();
                if fresh || frames == 1 {
                    if let Some(b) = base_fp.as_ref() {
                        for (i, (x, y)) in fp.data.iter().zip(&b.data).enumerate() {
                            if x.abs_diff(*y) > 10 {
                                ever[i] = true;
                            }
                        }
                    }
                }
                if let (false, Some((px, py)), Some(b)) = (touched, scene.at, base_fp.as_ref()) {
                    touched = near_changed(&fp, b, px, py);
                }
                if fresh {
                    tracker.push(fp.w, fp.h, &moved, el);
                    if el - learned_at >= 60.0 {
                        learned = tracker.area(el);
                        learned_at = el;
                    }
                }
                let soft = el >= soft_ms;
                let busy = moved
                    .iter()
                    .filter(|&&i| {
                        let i = i as usize;
                        !known.is_some_and(|m| m.area[i]) && !(soft && learned.get(i).copied().unwrap_or(false))
                    })
                    .count()
                    >= o.min_blocks;
                changed = count(&ever, known, &[]) >= o.min_blocks;
                if busy || stable_since.is_none() {
                    stable_since = Some(now);
                }
                if fresh {
                    prev_fp = Some(fp);
                }
            }
            None => {
                if stable_since.is_none() {
                    stable_since = Some(now);
                }
            }
        }
        if o.first_change && (changed || touched) && el >= 30.0 {
            break;
        }
        if changed {
            if let Some(s) = stable_since {
                if (now - s).as_secs_f64() * 1000.0 >= o.stable_ms {
                    break;
                }
            }
        }
        if !changed && el >= o.quiet_ms {
            break;
        }
        if el >= o.max_ms {
            break;
        }
        // quick at first (a click answers in 30–100 ms), then easy on the GPU: every new frame is
        // a full-screen copy, which a running game would feel
        let poll = if el < 300.0 { o.poll_ms } else { o.poll_ms * 2.0 };
        std::thread::sleep(Duration::from_micros((poll * 1000.0) as u64));
    }
    let el = t0.elapsed().as_secs_f64() * 1000.0;
    // nobody watched before the action: what still moves at the end was probably moving before
    let still = if known.is_none() && el >= 250.0 { tracker.area_or_empty(el) } else { vec![] };
    let n = count(&ever, known, &still);
    let changed = if known.is_none() { n >= o.min_blocks } else { changed };
    SettleResult { changed, change: if ever.is_empty() { 0.0 } else { n as f64 / ever.len() as f64 }, touched, ms: el, frames }
}

impl MotionTracker {
    fn area_or_empty(&self, now_ms: f64) -> Vec<bool> {
        if self.w == 0 { vec![] } else { self.area(now_ms) }
    }
}

/// A (small) change within ~24 px of the action's point.
fn near_changed(a: &Fingerprint, b: &Fingerprint, px: i32, py: i32) -> bool {
    if !a.like(b) || a.w == 0 {
        return false;
    }
    let (px, py) = (px - a.at.0, py - a.at.1);
    let step = (FP_SUB * FP_BLOCK) as i32;
    let (cx, cy) = (px / step, py / step);
    for y in (cy - 3).max(0)..(cy + 4).min(a.h as i32) {
        for x in (cx - 3).max(0)..(cx + 4).min(a.w as i32) {
            let i = y as usize * a.w + x as usize;
            if a.data[i].abs_diff(b.data[i]) > 3 {
                return true;
            }
        }
    }
    false
}

/// Indices of the blocks that differ (None when the shapes differ).
fn changed_idx(a: &Fingerprint, b: Option<&Fingerprint>, thr: u8) -> Option<Vec<u32>> {
    let b = b.filter(|b| b.like(a))?;
    Some(a.data.iter().zip(&b.data).enumerate().filter(|(_, (x, y))| x.abs_diff(**y) > thr).map(|(i, _)| i as u32).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(w: usize, h: usize, paint: impl Fn(usize, usize) -> u8) -> Vec<u8> {
        let mut v = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let g = paint(x, y);
                let i = (y * w + x) * 4;
                v[i] = g;
                v[i + 1] = g;
                v[i + 2] = g;
            }
        }
        v
    }

    /// v2.0: a pane that lost its content, against pages that only look different.
    #[test]
    fn a_page_that_is_empty() {
        let (w, h) = (100usize, 60usize);
        let page = |k: u8, y0: usize, y1: usize| {
            let mut d = vec![20u8; w * h];
            for y in y0..y1 {
                for x in 10..90 {
                    d[y * w + x] = if (x * 7 + y * 3 + k as usize) % 5 < 2 { 180 } else { 20 };
                }
            }
            Fingerprint { at: (0, 0), w, h, data: d }
        };
        let r = Rect::new(0, 0, 800, 480);
        let was = page(0, 5, 55);
        assert!(emptied(&was, &page(0, 5, 15), r, (800, 480)), "only its head is left");
        assert!(!emptied(&was, &was, r, (800, 480)));
        assert!(!emptied(&was, &page(2, 5, 55), r, (800, 480)), "another page is there");
        assert!(!emptied(&was, &page(0, 5, 45), r, (800, 480)), "a little is gone");
        assert!(!emptied(&page(0, 5, 15), &was, r, (800, 480)), "it has filled");
    }

    #[test]
    fn fingerprint_detects_small_changes() {
        let a = frame(256, 128, |_, _| 200);
        let b = frame(256, 128, |x, y| if (40..60).contains(&x) && (40..52).contains(&y) { 20 } else { 200 });
        let fa = fingerprint_bgra(&a, 256, 128);
        let fb = fingerprint_bgra(&b, 256, 128);
        assert_eq!((fa.w, fa.h), (32, 16));
        let c = changed_blocks(Some(&fa), Some(&fb), 10);
        assert!(c >= 3, "a 20×12 change must touch ≥3 blocks, got {c}");
        // a blinking 1-px caret stays under the threshold
        let caret = frame(256, 128, |x, y| if x == 100 && (40..56).contains(&y) { 0 } else { 200 });
        let fc = fingerprint_bgra(&caret, 256, 128);
        assert!(changed_blocks(Some(&fa), Some(&fc), 10) < 3);
        assert!(diff_fraction(Some(&fa), Some(&fb), 10) > 0.0);
    }

    #[test]
    fn downscale_and_jpeg() {
        let a = frame(1920, 1080, |x, _| (x % 256) as u8);
        let r = downscale_bgra(&a, 1920, 1080, 1280, 720);
        assert_eq!((r.w, r.h, r.px.len()), (1280, 720, 1280 * 720 * 3));
        let j = encode_jpeg(&r, 70);
        assert!(j.len() > 1000 && j[0] == 0xFF && j[1] == 0xD8);
        let t = downscale_rgb(&r, 360);
        assert_eq!((t.w, t.h), (360, 203));
    }

    /// A desktop with a stream in it, drawn from the clock at `fps` like the real thing (the
    /// poll sees most frames several times): `ui(t_ms)` paints everything else.
    fn stream(t0: Instant, fps: f64, ui: impl Fn(f64, usize, usize) -> Option<u8>) -> impl FnMut() -> Option<Fingerprint> {
        move || {
            let t = t0.elapsed().as_secs_f64() * 1000.0;
            let n = (t / 1000.0 * fps) as usize;
            let (w, h) = (640usize, 360usize);
            Some(fingerprint_bgra(
                &frame(w, h, |x, y| {
                    if let Some(v) = ui(t, x, y) {
                        return v;
                    }
                    if (240..600).contains(&x) && (60..300).contains(&y) {
                        // big shapes moving through the picture, a calm part in between
                        (((x + n * 23) / 40 + (y + n * 11) / 40) % 5 * 50) as u8
                    } else {
                        40
                    }
                }),
                w,
                h,
            ))
        }
    }

    fn click_opts() -> SettleOpts {
        SettleOpts { stable_ms: 140.0, quiet_ms: 260.0, max_ms: 2600.0, loading_ms: 1200.0, ..Default::default() }
    }

    /// v1.3: a 30-fps Discord stream: 1.2 waited the full 3 s.
    #[test]
    fn a_stream_does_not_hold_a_click() {
        for fps in [15.0, 30.0, 60.0] {
            let t0 = Instant::now();
            let known = watch_motion(stream(t0, fps, |_, _, _| None), 600.0, 45, || false).expect("motion");
            assert!(known.blocks() > 900, "{fps} fps: {} blocks", known.blocks());
            // a menu opens 80 ms after the click, over the calm part of the window
            let t1 = Instant::now();
            let mut g = stream(t1, fps, |t, x, y| (t > 80.0 && (20..150).contains(&x) && (100..300).contains(&y)).then_some(200));
            let base = g();
            let r = wait_settle(&mut g, base, click_opts(), Scene { known: Some(&known), at: Some((60, 90)) }, || false);
            assert!(r.changed && r.change < 0.2, "{fps} fps: {r:?}");
            assert!(r.ms < 700.0, "{fps} fps: {r:?}");
            // a click that did nothing: no change is reported although the stream plays on
            let mut g = stream(Instant::now(), fps, |_, _, _| None);
            let base = g();
            let r = wait_settle(&mut g, base, click_opts(), Scene { known: Some(&known), at: Some((60, 90)) }, || false);
            assert!(!r.changed && !r.touched, "{fps} fps: {r:?}");
            assert!(r.ms < 400.0, "{fps} fps: {r:?}");
        }
    }

    /// Without a look beforehand it takes a little longer, not the whole limit.
    #[test]
    fn an_unknown_stream_is_recognised_on_the_way() {
        let mut g = stream(Instant::now(), 30.0, |_, _, _| None);
        let base = g();
        let r = wait_settle(&mut g, base, click_opts(), Scene::default(), || false);
        assert!(r.ms < 1300.0, "{r:?}");
        assert!(!r.changed, "{r:?}");
    }

    /// A page that is still loading (a new spinner) is waited for; the page then settles.
    #[test]
    fn a_new_spinner_means_loading() {
        let t0 = Instant::now();
        let known = Motion { on: (0, 0), w: 80, h: 45, area: vec![false; 80 * 45], at: t0 };
        let mut g = move || {
            let t = t0.elapsed().as_secs_f64() * 1000.0;
            let n = (t / 33.0) as usize;
            Some(fingerprint_bgra(
                &frame(640, 360, |x, y| {
                    let spin = (300..340).contains(&x) && (160..200).contains(&y);
                    if t < 60.0 { 40 } else if t < 800.0 { if spin { ((x / 8 + y / 8 + n) % 4 * 60) as u8 } else { 250 } } else { ((x / 90 + y / 60) % 2 * 120 + 60) as u8 }
                }),
                640,
                360,
            ))
        };
        let base = g();
        let r = wait_settle(&mut g, base, click_opts(), Scene { known: Some(&known), at: None }, || false);
        if r.ms / r.frames.max(1) as f64 > 42.0 {
            // a spinner is told by how often it changes; this machine is too slow to play the scene
            eprintln!("skipped: {r:?}");
            return;
        }
        assert!(r.ms >= 850.0 && r.ms < 1500.0, "{r:?}");
        assert!(r.changed && r.change > 0.25);
    }

    #[test]
    fn first_change_returns_at_once() {
        let t0 = Instant::now();
        let mut g = stream(t0, 30.0, |t, x, _| (t > 100.0 && x < 200).then_some(((t / 20.0) as usize % 2 * 200) as u8));
        let known = watch_motion(stream(t0, 30.0, |_, _, _| None), 400.0, 45, || false).unwrap();
        let base = Some(fingerprint_bgra(&frame(640, 360, |_, _| 40), 640, 360));
        let r = wait_settle(&mut g, base, SettleOpts { first_change: true, ..click_opts() }, Scene { known: Some(&known), at: None }, || false);
        assert!(r.changed && r.ms < 200.0, "{r:?}");
    }

    #[test]
    fn settle_quiet_and_change() {
        let fa = fingerprint_bgra(&frame(64, 64, |_, _| 0), 64, 64);
        let fb = fingerprint_bgra(&frame(64, 64, |_, _| 255), 64, 64);
        let o = SettleOpts { quiet_ms: 30.0, stable_ms: 20.0, max_ms: 500.0, poll_ms: 2.0, min_blocks: 3, ..Default::default() };
        let r = wait_settle(|| Some(fa.clone()), Some(fa.clone()), o, Scene::default(), || false);
        assert!(!r.changed && r.ms >= 30.0 && r.ms < 200.0);
        let mut n = 0;
        let r = wait_settle(
            || {
                n += 1;
                Some(if n < 3 { fa.clone() } else { fb.clone() })
            },
            Some(fa.clone()),
            o,
            Scene::default(),
            || false,
        );
        assert!(r.changed && r.change > 0.9);
    }
}
