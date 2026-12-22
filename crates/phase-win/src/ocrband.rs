//! Getting a picture ready for OCR (v1.4), platform independent.
//!
//! 1.3 gave Windows' OCR the screen as it is: at 100 % scale a menu's letters are 7–9 px high and
//! came out as "An*zlg" for "Analizler". The engine reads best at two to three times that, so the
//! region is enlarged (bilinear, in grey: no ClearType colour fringes) and, because that is four
//! times the pixels, cut into horizontal bands that are read at the same time on several cores.
//! Bands overlap by more than a line of text; every word belongs to the band its middle lies in.

use phase_types::Rect;

/// One slice of the region, in source px relative to its top.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Band {
    /// what is read
    pub y0: i32,
    pub y1: i32,
    /// whose words count
    pub own0: i32,
    pub own1: i32,
}

/// Overlap on each side of a cut: higher than a line of text.
const OVERLAP: i32 = 56;
/// A band thinner than this is not worth a thread.
const MIN_BAND: i32 = 200;

pub fn bands(h: i32, n: usize) -> Vec<Band> {
    let n = (n as i32).clamp(1, (h / MIN_BAND).max(1));
    (0..n)
        .map(|i| {
            let (own0, own1) = (h * i / n, h * (i + 1) / n);
            Band { y0: (own0 - OVERLAP).max(0), y1: (own1 + OVERLAP).min(h), own0: if i == 0 { 0 } else { own0 }, own1: if i == n - 1 { h + 1 } else { own1 } }
        })
        .collect()
}

/// How much to enlarge a `w`×`h` region: 2× on a normal screen, less when the text is big already
/// (display scaling), when the engine's limit is near, or when this machine is too slow for it
/// (`ms_per_mpx` = what the last readings cost, 0 = not known yet).
pub fn enlarge(w: i32, h: i32, display_scale: f64, limit: u32, ms_per_mpx: f64) -> f64 {
    let want: f64 = if display_scale >= 1.9 { 1.0 } else if display_scale >= 1.4 { 1.5 } else { 2.0 };
    let longest = w.max(h).max(1) as f64;
    let mut s = want.min(limit as f64 / longest);
    if ms_per_mpx > 0.0 {
        let mpx = w as f64 * h as f64 / 1e6;
        // the reading may take 650 ms at most
        while s > 1.0 && mpx * s * s * ms_per_mpx > 650.0 {
            s -= 0.25;
        }
    }
    if s >= 1.0 { s } else { limit as f64 / longest }
}

/// `region` rows `y0..y1` of a BGRA frame, enlarged by `s`, in grey (still BGRA: what the engine
/// takes everywhere). Returns (pixels, width, height).
pub fn cut(bgra: &[u8], fw: usize, fh: usize, region: Rect, y0: i32, y1: i32, s: f64) -> (Vec<u8>, u32, u32) {
    let x0 = region.x.max(0) as usize;
    let x1 = ((region.x + region.w).max(0) as usize).min(fw);
    let top = ((region.y + y0).max(0) as usize).min(fh);
    let bottom = ((region.y + y1).max(0) as usize).min(fh);
    if x1 <= x0 + 1 || bottom <= top + 1 {
        return (vec![], 0, 0);
    }
    let (sw, sh) = (x1 - x0, bottom - top);
    // grey first (one byte per px), then bilinear in fixed point
    let mut grey = vec![0u8; sw * sh];
    for y in 0..sh {
        let row = &bgra[((top + y) * fw + x0) * 4..((top + y) * fw + x1) * 4];
        for (g, p) in grey[y * sw..(y + 1) * sw].iter_mut().zip(row.chunks_exact(4)) {
            *g = ((p[0] as u32 * 29 + p[1] as u32 * 150 + p[2] as u32 * 77) >> 8) as u8;
        }
    }
    let (w, h) = (((sw as f64 * s) as usize).max(1), ((sh as f64 * s) as usize).max(1));
    let pos = |i: usize, max: usize| {
        let p = ((i as f64 + 0.5) / s - 0.5).clamp(0.0, (max - 1) as f64);
        let a = p as usize;
        (a, (a + 1).min(max - 1), ((p - a as f64) * 256.0) as u32)
    };
    let xs: Vec<(usize, usize, u32)> = (0..w).map(|x| pos(x, sw)).collect();
    let mut out = vec![255u8; w * h * 4];
    for y in 0..h {
        let (a, b, f) = pos(y, sh);
        let (ra, rb) = (&grey[a * sw..(a + 1) * sw], &grey[b * sw..(b + 1) * sw]);
        for (o, &(l, r, g)) in out[y * w * 4..(y + 1) * w * 4].chunks_exact_mut(4).zip(&xs) {
            let t = ra[l] as u32 * (256 - g) + ra[r] as u32 * g;
            let u = rb[l] as u32 * (256 - g) + rb[r] as u32 * g;
            let v = ((t * (256 - f) + u * f) >> 16) as u8;
            o[0] = v;
            o[1] = v;
            o[2] = v;
        }
    }
    (out, w as u32, h as u32)
}

// ── reading the doubtful lines once more (v1.6) ─────────────────────────────────────────────
//
// The user's YouTube Studio menu (small, light on dark) came out as "Krxıtrd", "An*zler",
// "Para kazauna", "Wi kikirirn": the agent guessed, or opened the picture (a whole model turn).
// Lines whose words cannot be words are cut out, turned dark on white, stretched to full contrast,
// enlarged until their letters are as high as the engine likes them, and read once more — all in
// one small picture.

/// The text height (px) the engine reads best.
const BEST_LINE: f64 = 44.0;
/// Air around every line in the picture.
const AIR: i32 = 18;

/// How unlikely a word is to be one: 0 = fine … 1+ = no word.
pub fn doubt(word: &str) -> f64 {
    let w: Vec<char> = word.trim_matches(|c: char| !c.is_alphanumeric() && !"*«»".contains(c)).chars().collect();
    let letters = w.iter().filter(|c| c.is_alphabetic()).count();
    if w.len() < 3 || letters < 2 {
        return 0.0;
    }
    let digits = w.iter().filter(|c| c.is_ascii_digit()).count();
    if digits > letters {
        return 0.0;
    }
    // addresses, file names, handles: their own rules
    if word.contains("://") || word.contains('@') || word.contains('_') || word.contains('/') || word.matches('.').count() > 0 && letters > 5 {
        return 0.0;
    }
    let vowel = |c: char| "aeıioöuüâîûAEIİOÖUÜyY".contains(c);
    let mut d = 0.0;
    d += 0.9 * w.iter().filter(|c| "*«»|{}<>~^=\\§¤¬".contains(**c)).count() as f64;
    // a digit in the middle of letters
    d += 0.6 * w.windows(3).filter(|t| t[0].is_alphabetic() && t[1].is_ascii_digit() && t[2].is_alphabetic()).count() as f64;
    // capitals in the middle of a small word ("TihüJi"); "YouTube" has one
    let bumps = w.windows(2).filter(|t| t[0].is_lowercase() && t[1].is_uppercase()).count();
    d += if bumps >= 2 { 0.8 } else { 0.25 * bumps as f64 };
    // too many consonants in a row, too few vowels
    let caps = w.iter().filter(|c| c.is_alphabetic()).all(|c| c.is_uppercase());
    if !caps || letters >= 6 {
        let (mut run, mut most) = (0, 0);
        for c in &w {
            run = if c.is_alphabetic() && !vowel(*c) { run + 1 } else { 0 };
            most = most.max(run);
        }
        if most >= 4 {
            d += 0.35 * (most - 3) as f64;
        }
        let vowels = w.iter().filter(|c| vowel(**c)).count();
        if letters >= 4 && vowels * 5 < letters {
            d += 0.7;
        }
    }
    // letters Turkish does not have, beside letters only Turkish has
    if w.iter().any(|c| "qwxQWX".contains(*c)) && w.iter().any(|c| "ıİşŞğĞçÇöÖüÜ".contains(*c)) {
        d += 0.7;
    }
    d
}

/// … of a line: the mean of its longer words.
pub fn line_doubt(words: &[&str]) -> f64 {
    let v: Vec<f64> = words.iter().filter(|w| w.chars().count() >= 3).map(|w| doubt(w)).collect();
    if v.is_empty() { 0.0 } else { v.iter().sum::<f64>() / v.len() as f64 }
}

/// A line cut out for the second reading: where it came from, where it lies in the picture.
#[derive(Debug, Clone, Copy)]
pub struct Patch {
    /// which of the lines given
    pub line: usize,
    pub from: Rect,
    /// top of its slot in the picture; x starts at `AIR`
    pub top: i32,
    pub height: i32,
    pub s: f64,
}

impl Patch {
    /// A box in the picture → screen px.
    pub fn back(&self, x: f64, y: f64, w: f64, h: f64) -> Rect {
        let at = |v: f64| v / self.s;
        Rect::new(
            self.from.x + at(x - AIR as f64).round() as i32,
            self.from.y + at(y - (self.top + AIR) as f64).round() as i32,
            (at(w).round() as i32).max(1),
            (at(h).round() as i32).max(1),
        )
    }

    pub fn holds(&self, y: f64) -> bool {
        y >= self.top as f64 && y < (self.top + self.height) as f64
    }
}

/// One picture (BGRA, white) of all `lines` (screen px), dark on white, enlarged; at most
/// `max_px` pixels (what does not fit is left out).
pub fn patches(bgra: &[u8], fw: usize, fh: usize, lines: &[Rect], max_px: usize) -> (Vec<u8>, u32, u32, Vec<Patch>) {
    let mut list: Vec<Patch> = Vec::new();
    let (mut width, mut top) = (64i32, 0i32);
    for (line, l) in lines.iter().enumerate() {
        let r = Rect::new(l.x - 5, l.y - 4, l.w + 10, l.h + 8).intersect(&Rect::new(0, 0, fw as i32, fh as i32));
        if r.w < 8 || r.h < 8 || l.h > 40 {
            continue;
        }
        let s = (BEST_LINE / l.h.max(1) as f64).clamp(2.0, 5.0).min(2400.0 / r.w as f64);
        let (w, h) = ((r.w as f64 * s) as i32 + 2 * AIR, (r.h as f64 * s) as i32 + 2 * AIR);
        if (width.max(w) as usize) * ((top + h) as usize) > max_px {
            break;
        }
        width = width.max(w);
        list.push(Patch { line, from: r, top, height: h, s });
        top += h;
    }
    if list.is_empty() {
        return (vec![], 0, 0, list);
    }
    let (w, h) = (width as usize, top as usize);
    let mut out = vec![255u8; w * h * 4];
    for p in &list {
        let r = p.from;
        let (sw, sh) = (r.w as usize, r.h as usize);
        let mut grey = vec![0f32; sw * sh];
        let mut hist = [0u32; 256];
        for y in 0..sh {
            let row = ((r.y as usize + y) * fw + r.x as usize) * 4;
            for x in 0..sw {
                let q = &bgra[row + x * 4..row + x * 4 + 4];
                let g = (q[0] as u32 * 29 + q[1] as u32 * 150 + q[2] as u32 * 77) >> 8;
                hist[g as usize] += 1;
                grey[y * sw + x] = g as f32;
            }
        }
        // the ground is the commonest grey; the letters are what lies farthest from it
        let ground = hist.iter().enumerate().max_by_key(|h| h.1).map(|h| h.0).unwrap_or(255) as f32;
        let edge = |from_top: bool| {
            let (mut n, want) = (0u32, (sw * sh) as u32 / 60 + 1);
            let it: Box<dyn Iterator<Item = usize>> = if from_top { Box::new((0..256).rev()) } else { Box::new(0..256) };
            for i in it {
                n += hist[i];
                if n >= want {
                    return i as f32;
                }
            }
            ground
        };
        let (lo, hi) = (edge(false), edge(true));
        let ink = if ground - lo > hi - ground { lo } else { hi };
        let k = if (ground - ink).abs() < 12.0 { 0.0 } else { 255.0 / (ground - ink) };
        for g in &mut grey {
            *g = ((*g - ink) * k).clamp(0.0, 255.0); // ink → 0, ground → 255
        }
        let at = |x: i32, y: i32| grey[(y.clamp(0, sh as i32 - 1) as usize) * sw + x.clamp(0, sw as i32 - 1) as usize];
        // Catmull-Rom: letters keep their edges at 3–5×
        let cr = |t: f32| [((-0.5 * t + 1.0) * t - 0.5) * t, (1.5 * t - 2.5) * t * t + 1.0, ((-1.5 * t + 2.0) * t + 0.5) * t, (0.5 * t - 0.5) * t * t];
        let (dw, dh) = ((r.w as f64 * p.s) as usize, (r.h as f64 * p.s) as usize);
        let pos = |i: usize| {
            let v = (i as f64 + 0.5) / p.s - 0.5;
            (v.floor() as i32, cr((v - v.floor()) as f32))
        };
        let xs: Vec<(i32, [f32; 4])> = (0..dw).map(pos).collect();
        let mut rows = vec![0f32; 4 * dw];
        let mut have = i32::MIN;
        for y in 0..dh {
            let (y0, wy) = pos(y);
            if have != y0 {
                for (j, row) in rows.chunks_exact_mut(dw).enumerate() {
                    for (o, (x0, wx)) in row.iter_mut().zip(&xs) {
                        *o = (0..4).map(|i| at(x0 - 1 + i as i32, y0 - 1 + j as i32) * wx[i]).sum();
                    }
                }
                have = y0;
            }
            let line = ((p.top + AIR) as usize + y) * w;
            for x in 0..dw {
                let v = (0..4).map(|j| rows[j * dw + x] * wy[j]).sum::<f32>().clamp(0.0, 255.0) as u8;
                let o = (line + AIR as usize + x) * 4;
                out[o..o + 3].fill(v);
            }
        }
    }
    (out, w as u32, h as u32, list)
}

/// Is the second reading of a line the better one?
pub fn better(old: &[&str], new: &[&str]) -> bool {
    let n = |w: &[&str]| w.iter().map(|x| x.chars().filter(|c| c.is_alphanumeric()).count()).sum::<usize>();
    n(new) * 10 >= n(old) * 6 && n(new) >= 2 && line_doubt(new) + 0.12 < line_doubt(old)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bands_cover_everything_once() {
        assert_eq!(bands(180, 4).len(), 1);
        for h in [600, 1040, 1399] {
            let b = bands(h, 4);
            assert!(b.len() >= 2);
            assert_eq!((b[0].own0, b[0].y0), (0, 0));
            assert!(b.last().unwrap().own1 > h - 1 && b.last().unwrap().y1 == h);
            for w in b.windows(2) {
                assert_eq!(w[0].own1, w[1].own0);
                assert!(w[0].y1 >= w[0].own1 + 40 && w[1].y0 <= w[1].own0 - 40, "a line at the cut is whole in both");
            }
        }
    }

    #[test]
    fn how_much_larger() {
        assert_eq!(enlarge(1920, 1040, 1.0, 10_000, 0.0), 2.0);
        assert_eq!(enlarge(2560, 1400, 1.5, 10_000, 0.0), 1.5);
        assert_eq!(enlarge(3840, 2100, 2.0, 10_000, 0.0), 1.0);
        assert_eq!(enlarge(1920, 1040, 1.0, 2600, 0.0), 2600.0 / 1920.0);
        assert!(enlarge(3840, 2100, 1.0, 2600, 0.0) < 1.0);
        assert!(enlarge(1920, 1040, 1.0, 10_000, 150.0) < 1.6, "a slow machine");
        assert_eq!(enlarge(1920, 1040, 1.0, 10_000, 30.0), 2.0);
    }

    #[test]
    fn enlarging_keeps_places_and_shapes() {
        // a black square at 20..30 on white
        let (w, h) = (80usize, 60usize);
        let mut f = vec![255u8; w * h * 4];
        for y in 20..30 {
            for x in 20..30 {
                f[(y * w + x) * 4..(y * w + x) * 4 + 3].fill(0);
            }
        }
        let (px, ow, oh) = cut(&f, w, h, Rect::new(10, 10, 60, 40), 0, 40, 2.0);
        assert_eq!((ow, oh), (120, 80));
        let at = |x: usize, y: usize| px[(y * ow as usize + x) * 4];
        assert_eq!(at(30, 30), 0, "the middle");
        assert_eq!(at(10, 10), 255);
        assert_eq!((at(17, 30), at(22, 30)), (255, 0), "the edge is where it was: (20-10)*2");
        assert_eq!(px[3], 255);
        // off the screen: clipped, nothing left: empty
        assert_eq!(cut(&f, w, h, Rect::new(70, 50, 60, 40), 0, 40, 1.0).1, 10);
        assert_eq!(cut(&f, w, h, Rect::new(200, 50, 60, 40), 0, 40, 1.0).1, 0);
    }

    /// v1.6: readings of real screens: what is looked at twice, and what is not.
    #[test]
    fn words_that_cannot_be_words() {
        for w in ["Krxıtrd", "An*zler", "Sh«ts", "pafmnww", "k«kkhüzi", "HOK7Sa", "İzleyH«in", "Mrtklrz"] {
            assert!(doubt(w) >= 0.3, "{w}: {}", doubt(w));
        }
        for w in ["Kontrol", "Analizler", "YouTube", "Görüntüleme", "strateji", "Abone", "studio.youtube.com/channel", "iPhone", "%72", "23", "Instagram", "HTML", "kartlar", "Türkçe", "@pixelayy", "GX"] {
            assert!(doubt(w) < 0.3, "{w}: {}", doubt(w));
        }
        assert!(better(&["Krxıtrd"], &["Kontrol", "paneli"]));
        assert!(!better(&["Kontrol", "paneli"], &["Kontrol", "paneli"]));
        assert!(!better(&["Krxıtrd"], &["K"]));
    }

    #[test]
    fn doubtful_lines_are_cut_out_dark_on_white() {
        // light "letters" on a dark ground
        let (w, h) = (200usize, 100usize);
        let mut f = vec![40u8; w * h * 4];
        for y in 42..52 {
            for x in [30, 31, 40, 41, 50, 51] {
                f[(y * w + x) * 4..(y * w + x) * 4 + 3].fill(170);
            }
        }
        let line = Rect::new(28, 40, 30, 14);
        let (px, pw, ph, l) = patches(&f, w, h, &[line, Rect::new(0, 80, 60, 12)], 4_000_000);
        assert_eq!(l.len(), 2);
        let p = l[0];
        assert!((3.0..3.3).contains(&p.s), "{}", p.s);
        assert_eq!(px.len(), (pw * ph * 4) as usize);
        let at = |x: f64, y: f64| px[(((y - p.from.y as f64) * p.s) as usize + (p.top + 18) as usize) * pw as usize * 4 + (((x - p.from.x as f64) * p.s) as usize + 18) * 4];
        assert!(at(31.0, 47.0) < 40, "a letter is dark: {}", at(31.0, 47.0));
        assert!(at(36.0, 47.0) > 225, "the ground is white: {}", at(36.0, 47.0));
        // … and back to where it was
        let b = p.back((31.0 - p.from.x as f64) * p.s + 18.0, (42.0 - p.from.y as f64) * p.s + (p.top + 18) as f64, 10.0 * p.s, 10.0 * p.s);
        assert_eq!((b.x, b.y, b.w, b.h), (31, 42, 10, 10));
        assert!(l[1].holds((l[1].top + 5) as f64) && !l[0].holds((l[1].top + 5) as f64));
        // it stays small
        assert!(patches(&f, w, h, &vec![line; 400], 200_000).3.len() < 30);
    }
}
