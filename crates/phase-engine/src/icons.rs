//! v1.2: icons without a name — the targets UI Automation cannot see (a web page in a browser
//! that hides its accessibility tree, a game, Blender's toolbars). Small, compact shapes on a
//! calm background are found in the screenshot and get element ids (`role: "icon"`), drawn on
//! the screenshot like every other id, so the agent clicks `{"id": 71}` instead of guessing x,y
//! from a downscaled picture (1.1 missed Instagram's left-menu icons that way).
//!
//! Cheap by design (half resolution, one pass each): gradient → dilate → connected components →
//! keep icon-sized, roughly square blobs whose surroundings are quiet (text inside a line and
//! photos are busy around every piece, so they drop out).

/// screen-pixel boxes (x1, y1, x2, y2)
pub type BBox = (i32, i32, i32, i32);

const EDGE: i32 = 26; // gray-level step that counts as an edge
const MIN_PX: i32 = 12; // full-resolution size range of an icon
const MAX_PX: i32 = 64;
const MAX_ICONS: usize = 60;

/// Icon candidates inside `region` (screen px) of a top-down BGRA frame `w`×`h`, not overlapping
/// the `known` boxes (elements UI Automation already reported), in reading order.
pub fn find_icons(bgra: &[u8], w: usize, h: usize, region: BBox, known: &[BBox]) -> Vec<BBox> {
    if w < 64 || h < 64 || bgra.len() < w * h * 4 {
        return vec![];
    }
    let (rx1, ry1) = (region.0.clamp(0, w as i32 - 1), region.1.clamp(0, h as i32 - 1));
    let (rx2, ry2) = (region.2.clamp(0, w as i32), region.3.clamp(0, h as i32));
    if rx2 - rx1 < 64 || ry2 - ry1 < 64 {
        return vec![];
    }
    // half-resolution gray of the region
    let (gw, gh) = (((rx2 - rx1) / 2) as usize, ((ry2 - ry1) / 2) as usize);
    let mut gray = vec![0u8; gw * gh];
    for y in 0..gh {
        let sy = ry1 as usize + y * 2;
        for x in 0..gw {
            let sx = rx1 as usize + x * 2;
            let mut acc = 0u32;
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let i = ((sy + dy) * w + sx + dx) * 4;
                acc += (bgra[i + 2] as u32 * 77 + bgra[i + 1] as u32 * 150 + bgra[i] as u32 * 29) >> 8;
            }
            gray[y * gw + x] = (acc / 4) as u8;
        }
    }
    // edges
    let mut edge = vec![false; gw * gh];
    for y in 0..gh.saturating_sub(1) {
        for x in 0..gw.saturating_sub(1) {
            let g = gray[y * gw + x] as i32;
            let dx = (gray[y * gw + x + 1] as i32 - g).abs();
            let dy = (gray[(y + 1) * gw + x] as i32 - g).abs();
            if dx.max(dy) >= EDGE {
                edge[y * gw + x] = true;
            }
        }
    }
    // dilate by one (≈ 2 px at full size): the strokes of one icon join up
    let mut dil = vec![false; gw * gh];
    for y in 0..gh {
        for x in 0..gw {
            if !edge[y * gw + x] {
                continue;
            }
            for yy in y.saturating_sub(1)..(y + 2).min(gh) {
                for xx in x.saturating_sub(1)..(x + 2).min(gw) {
                    dil[yy * gw + xx] = true;
                }
            }
        }
    }
    // connected components (8-neighbour flood fill)
    let mut seen = vec![false; gw * gh];
    let mut stack: Vec<usize> = Vec::new();
    let mut blobs: Vec<(usize, usize, usize, usize)> = Vec::new();
    for start in 0..gw * gh {
        if !dil[start] || seen[start] {
            continue;
        }
        seen[start] = true;
        stack.push(start);
        let (mut x1, mut y1, mut x2, mut y2) = (usize::MAX, usize::MAX, 0usize, 0usize);
        let mut big = false;
        while let Some(p) = stack.pop() {
            let (x, y) = (p % gw, p / gw);
            x1 = x1.min(x);
            y1 = y1.min(y);
            x2 = x2.max(x);
            y2 = y2.max(y);
            if x2 - x1 > (MAX_PX as usize) || y2 - y1 > (MAX_PX as usize) {
                big = true; // keep flooding (to mark it seen) but it is no icon
            }
            for yy in y.saturating_sub(1)..(y + 2).min(gh) {
                for xx in x.saturating_sub(1)..(x + 2).min(gw) {
                    let q = yy * gw + xx;
                    if dil[q] && !seen[q] {
                        seen[q] = true;
                        stack.push(q);
                    }
                }
            }
        }
        if !big {
            blobs.push((x1, y1, x2, y2));
        }
    }
    // keep icon-like ones
    let count = |x1: usize, y1: usize, x2: usize, y2: usize| -> usize {
        let mut n = 0;
        for y in y1..=y2.min(gh - 1) {
            for x in x1..=x2.min(gw - 1) {
                n += edge[y * gw + x] as usize;
            }
        }
        n
    };
    let mut out: Vec<BBox> = Vec::new();
    for (x1, y1, x2, y2) in blobs {
        // the dilation grew every blob by one half-pixel on each side
        if x2 < x1 + 2 || y2 < y1 + 2 {
            continue;
        }
        let (x1, y1, x2, y2) = (x1 + 1, y1 + 1, x2 - 1, y2 - 1);
        let (bw, bh) = ((x2 - x1 + 1) as i32 * 2, (y2 - y1 + 1) as i32 * 2);
        if !(MIN_PX..=MAX_PX).contains(&bw) || !(MIN_PX..=MAX_PX).contains(&bh) {
            continue;
        }
        let aspect = bw as f32 / bh as f32;
        if !(0.55..=1.8).contains(&aspect) {
            continue;
        }
        // touching the region's border: part of a frame or a cut-off thing
        if x1 <= 1 || y1 <= 1 || x2 + 2 >= gw || y2 + 2 >= gh {
            continue;
        }
        let inner = count(x1, y1, x2, y2);
        let area = (x2 - x1 + 1) * (y2 - y1 + 1);
        let fill = inner as f32 / area as f32;
        if !(0.06..=0.8).contains(&fill) {
            continue;
        }
        // a quiet ring around it (5 half-px): icons sit on a calm background; letters in a
        // line of text and bits of a photo do not
        let m = 5usize;
        let (ox1, oy1) = (x1.saturating_sub(m), y1.saturating_sub(m));
        let (ox2, oy2) = ((x2 + m).min(gw - 1), (y2 + m).min(gh - 1));
        let outer = count(ox1, oy1, ox2, oy2) - inner;
        let ring = ((ox2 - ox1 + 1) * (oy2 - oy1 + 1)).saturating_sub(area).max(1);
        if outer as f32 / ring as f32 > 0.025 {
            continue;
        }
        let bb = (rx1 + x1 as i32 * 2, ry1 + y1 as i32 * 2, rx1 + (x2 as i32 + 1) * 2, ry1 + (y2 as i32 + 1) * 2);
        // already an element (UI Automation saw it)
        if known.iter().any(|k| overlap(k, &bb) > 0.5) {
            continue;
        }
        out.push(bb);
    }
    // reading order: rows of ~14 px, then left to right
    out.sort_by_key(|b| ((b.1 + b.3) / 2 / 14, b.0));
    out.truncate(MAX_ICONS);
    out
}

/// Share of `b` covered by `a`.
fn overlap(a: &BBox, b: &BBox) -> f32 {
    let ix = (a.2.min(b.2) - a.0.max(b.0)).max(0) as f32;
    let iy = (a.3.min(b.3) - a.1.max(b.1)).max(0) as f32;
    let area = ((b.2 - b.0).max(1) * (b.3 - b.1).max(1)) as f32;
    ix * iy / area
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Img {
        w: usize,
        h: usize,
        px: Vec<u8>,
    }
    impl Img {
        fn new(w: usize, h: usize, v: u8) -> Self {
            Img { w, h, px: vec![v; w * h * 4] }
        }
        fn set(&mut self, x: usize, y: usize, v: u8) {
            if x < self.w && y < self.h {
                let i = (y * self.w + x) * 4;
                self.px[i] = v;
                self.px[i + 1] = v;
                self.px[i + 2] = v;
            }
        }
        /// an outlined square icon (2 px strokes) with a dot inside
        fn icon(&mut self, x: usize, y: usize, s: usize) {
            for i in 0..s {
                for t in 0..2 {
                    self.set(x + i, y + t, 20);
                    self.set(x + i, y + s - 1 - t, 20);
                    self.set(x + t, y + i, 20);
                    self.set(x + s - 1 - t, y + i, 20);
                }
            }
            for yy in y + s / 2 - 2..y + s / 2 + 2 {
                for xx in x + s / 2 - 2..x + s / 2 + 2 {
                    self.set(xx, yy, 20);
                }
            }
        }
        /// a line of "letters": small blocks 3 px apart
        fn text(&mut self, x: usize, y: usize, n: usize) {
            for k in 0..n {
                for yy in y..y + 12 {
                    for xx in x + k * 10..x + k * 10 + 6 {
                        if (xx + yy) % 3 != 0 {
                            self.set(xx, yy, 30);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn finds_icons_on_a_calm_background() {
        let mut m = Img::new(800, 600, 250);
        m.icon(40, 100, 24); // a left-menu column
        m.icon(40, 160, 24);
        m.icon(40, 220, 24);
        m.icon(400, 300, 28);
        let got = find_icons(&m.px, m.w, m.h, (0, 0, 800, 600), &[]);
        assert_eq!(got.len(), 4, "{got:?}");
        let c = |b: &BBox| ((b.0 + b.2) / 2, (b.1 + b.3) / 2);
        assert!((c(&got[0]).0 - 52).abs() <= 3 && (c(&got[0]).1 - 112).abs() <= 3, "{got:?}");
        // reading order: the menu column top to bottom, then the one further down
        assert!(got[0].1 < got[1].1 && got[1].1 < got[2].1 && got[2].1 < got[3].1, "{got:?}");
    }

    #[test]
    fn skips_text_lines_photos_and_known_elements() {
        let mut m = Img::new(800, 600, 250);
        m.text(200, 50, 20); // a line of text
        // a "photo": noise
        let mut seed = 7u32;
        for y in 300..500 {
            for x in 300..600 {
                seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
                m.set(x, y, (seed >> 24) as u8);
            }
        }
        m.icon(40, 100, 24);
        m.icon(40, 160, 24);
        let known = [(38, 158, 66, 186)]; // the second icon is a UIA element already
        let got = find_icons(&m.px, m.w, m.h, (0, 0, 800, 600), &known);
        assert_eq!(got.len(), 1, "{got:?}");
        assert!(got[0].1 < 130);
    }

    #[test]
    fn tiny_or_huge_shapes_are_not_icons() {
        let mut m = Img::new(800, 600, 250);
        m.icon(100, 100, 8); // too small
        m.icon(300, 100, 120); // a frame, too big
        let got = find_icons(&m.px, m.w, m.h, (0, 0, 800, 600), &[]);
        assert!(got.is_empty(), "{got:?}");
        assert!(find_icons(&[], 0, 0, (0, 0, 10, 10), &[]).is_empty());
    }
}

#[cfg(test)]
mod real {
    /// PHASE_ICON_RAW=/path/img.bgra (1920x1080 BGRA) cargo test -p phase-engine --lib icons::real -- --nocapture
    #[test]
    fn on_a_real_screenshot() {
        let Ok(p) = std::env::var("PHASE_ICON_RAW") else { return };
        let px = std::fs::read(p).unwrap();
        let t = std::time::Instant::now();
        let got = super::find_icons(&px, 1920, 1080, (0, 0, 1920, 1032), &[]);
        eprintln!("{} icons in {:?}", got.len(), t.elapsed());
        for b in got {
            eprintln!("ICON {} {} {} {}", b.0, b.1, b.2, b.3);
        }
    }
}
