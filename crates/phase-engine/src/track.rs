//! Is the thing the agent pointed at still where it was? (v1.5)
//!
//! An x,y (or a nameless icon) is only as good as the picture it was read from. "Dört sekmeyi
//! kapat" came as four middle clicks at four places of one view; closing the first tab moved the
//! others and the next three clicks closed the wrong ones. UI Automation often has nothing to
//! say there (Opera, games), but the pixels do: the small piece of the old picture around the
//! point is looked for in the picture of this moment — at its old place, else along the row and
//! the column it was in (tabs slide sideways, lists slide up and down).

use phase_types::Frame;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Follow {
    /// still there
    Same,
    /// the same picture, now at this distance from its old place
    Moved(i32, i32),
    /// something else is there now and the old thing is nowhere near
    Gone,
    /// nothing to recognise (an empty area, a canvas): cannot tell
    Blank,
}

/// How far the old thing is looked for.
const REACH: i32 = 460;
/// Correlation from which two pieces are the same thing (a hover or a selection colour behind it
/// does not lower it much, another word does).
const SAME: f32 = 0.86;
const MOVED: f32 = 0.90;

struct Gray {
    w: i32,
    h: i32,
    px: Vec<f32>,
}

fn gray(f: &Frame, x0: i32, y0: i32, w: i32, h: i32) -> Option<Gray> {
    let (fw, fh) = (f.width as i32, f.height as i32);
    if w <= 0 || h <= 0 || x0 < 0 || y0 < 0 || x0 + w > fw || y0 + h > fh || f.bgra.len() < (fw * fh * 4) as usize {
        return None;
    }
    let mut px = Vec::with_capacity((w * h) as usize);
    for y in y0..y0 + h {
        let row = ((y * fw + x0) * 4) as usize;
        for p in f.bgra[row..row + (w * 4) as usize].chunks_exact(4) {
            px.push(p[0] as f32 * 0.114 + p[1] as f32 * 0.587 + p[2] as f32 * 0.299);
        }
    }
    Some(Gray { w, h, px })
}

/// The old piece: brightness around its mean, and its strength.
struct Patch {
    w: i32,
    h: i32,
    v: Vec<f32>,
    norm: f32,
}

impl Patch {
    fn of(g: Gray) -> Patch {
        let n = g.px.len().max(1) as f32;
        let m = g.px.iter().sum::<f32>() / n;
        let v: Vec<f32> = g.px.iter().map(|p| p - m).collect();
        let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        Patch { w: g.w, h: g.h, v, norm }
    }

    /// Spread of its brightness (standard deviation).
    fn spread(&self) -> f32 {
        self.norm / (self.v.len().max(1) as f32).sqrt()
    }

    /// Normalised correlation with the piece of `g` at (x,y); `step` 2 looks at every other pixel.
    fn score(&self, g: &Gray, x: i32, y: i32, step: i32) -> f32 {
        if x < 0 || y < 0 || x + self.w > g.w || y + self.h > g.h {
            return -1.0;
        }
        let (mut sg, mut sgg, mut sp, mut spp, mut spg, mut n) = (0f32, 0f32, 0f32, 0f32, 0f32, 0f32);
        let mut j = 0;
        while j < self.h {
            let (a, b) = ((j * self.w) as usize, ((y + j) * g.w + x) as usize);
            let mut i = 0usize;
            while i < self.w as usize {
                let (p, q) = (self.v[a + i], g.px[b + i]);
                sg += q;
                sgg += q * q;
                sp += p;
                spp += p * p;
                spg += p * q;
                n += 1.0;
                i += step as usize;
            }
            j += step;
        }
        let (vg, vp) = (sgg - sg * sg / n, spp - sp * sp / n);
        if vg <= n * 2.0 || vp <= n * 2.0 {
            return 0.0; // a flat area is not a match for anything
        }
        (spg - sp * sg / n) / (vg * vp).sqrt()
    }
}

/// Does everything around a piece look as it did? Each of its four sides is compared on its own
/// (in a row of tabs the page below never changes — the neighbours do); at least two of them must
/// have something to see.
fn surroundings_stand(old: &Frame, new: &Frame, (x, y, w, h): (i32, i32, i32, i32)) -> bool {
    let (fw, fh) = (old.width as i32, old.height as i32);
    let (x0, y0) = ((x - 2 * w).max(0), (y - 2 * h).max(0));
    let (x1, y1) = ((x + 3 * w).min(fw), (y + 3 * h).min(fh));
    let sides = [(x0, y - 2, x - 2, y + h + 2), (x + w + 2, y - 2, x1, y + h + 2), (x0, y0, x1, y - 2), (x0, y + h + 2, x1, y1)];
    let mut seen = 0;
    for (a, b, c, d) in sides {
        let (b, d) = (b.max(0), d.min(fh));
        let (Some(p), Some(q)) = (gray(old, a, b, c - a, d - b), gray(new, a, b, c - a, d - b)) else { continue };
        let p = Patch::of(p);
        if p.spread() < 5.0 {
            // nothing there before: something there now?
            if Patch::of(q).spread() >= 12.0 {
                return false;
            }
            continue;
        }
        if p.score(&q, 0, 0, 1) < 0.9 {
            return false;
        }
        seen += 1;
    }
    seen >= 2
}

/// What happened to the piece of `old` around `at` (half size `half`)?
pub(crate) fn follow(old: &Frame, new: &Frame, at: (i32, i32), half: (i32, i32)) -> Follow {
    if old.width != new.width || old.height != new.height || old.at != new.at {
        return Follow::Blank;
    }
    let at = (at.0 - old.at.0, at.1 - old.at.1);
    let (fw, fh) = (old.width as i32, old.height as i32);
    let cut = |half: (i32, i32)| {
        let (hw, hh) = half;
        let x0 = (at.0 - hw).clamp(0, (fw - 2 * hw).max(0));
        let y0 = (at.1 - hh).clamp(0, (fh - 2 * hh).max(0));
        gray(old, x0, y0, (2 * hw).min(fw), (2 * hh).min(fh)).map(|g| (Patch::of(g), x0, y0))
    };
    let Some((mut p, mut x0, mut y0)) = cut(half) else { return Follow::Blank };
    if p.spread() < 5.0 {
        // nothing right there: a wider look, a label or an edge may be near
        match cut((half.0 * 2, half.1 * 2)) {
            Some(q) if q.0.spread() >= 5.0 => (p, x0, y0) = q,
            _ => return Follow::Blank,
        }
    }
    // the row and the column it was in
    let (rx, ry) = ((x0 - REACH).max(0), (y0 - 4).max(0));
    let row = gray(new, rx, ry, (x0 + p.w + REACH).min(fw) - rx, (y0 + p.h + 4).min(fh) - ry);
    let (cx, cy) = ((x0 - 4).max(0), (y0 - REACH).max(0));
    let col = gray(new, cx, cy, (x0 + p.w + 4).min(fw) - cx, (y0 + p.h + REACH).min(fh) - cy);
    let (Some(row), Some(col)) = (row, col) else { return Follow::Blank };
    let mut here = -1f32;
    for dy in -1..=1 {
        for dx in -1..=1 {
            here = here.max(p.score(&row, x0 + dx - rx, y0 + dy - ry, 1));
        }
    }
    if here >= SAME {
        return Follow::Same;
    }
    // everything around it stands where it was: it changed in place (a microphone that became a
    // send button, a box that got its tick) — still the thing that was meant
    if surroundings_stand(old, new, (x0, y0, p.w, p.h)) {
        return Follow::Same;
    }
    // every other place first, the good ones exactly
    let mut hits: Vec<(f32, i32, i32)> = Vec::new();
    for (g, ox, oy) in [(&row, rx, ry), (&col, cx, cy)] {
        let mut rough: Vec<(f32, i32, i32)> = Vec::new();
        let mut y = 0;
        while y + p.h <= g.h {
            let mut x = 0;
            while x + p.w <= g.w {
                let s = p.score(g, x, y, 2);
                if s > 0.6 {
                    rough.push((s, x, y));
                }
                x += 2;
            }
            y += 2;
        }
        rough.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut seen: Vec<(i32, i32)> = Vec::new();
        for (_, x, y) in rough {
            if seen.iter().any(|(a, b)| (a - x).abs() <= 6 && (b - y).abs() <= 6) {
                continue;
            }
            seen.push((x, y));
            let mut best = (-1f32, x, y);
            for dy in -2..=2 {
                for dx in -2..=2 {
                    let s = p.score(g, x + dx, y + dy, 1);
                    if s > best.0 {
                        best = (s, x + dx, y + dy);
                    }
                }
            }
            hits.push((best.0, best.1 + ox - x0, best.2 + oy - y0));
            if seen.len() >= 8 {
                break;
            }
        }
    }
    let top = hits.iter().map(|h| h.0).fold(-1f32, f32::max);
    if top < MOVED {
        return Follow::Gone;
    }
    // several that look the same (four tabs of one name): the nearest
    let near = hits.iter().filter(|h| h.0 >= (top - 0.03).max(MOVED)).min_by_key(|h| h.1.abs() + h.2.abs());
    match near {
        Some((_, dx, dy)) if dx.abs() <= 2 && dy.abs() <= 2 => Follow::Same,
        Some((_, dx, dy)) => Follow::Moved(*dx, *dy),
        None => Follow::Gone,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frames::{draw_text, fill_rect, Rgb};
    use std::sync::Arc;

    fn frame(draw: impl Fn(&mut Rgb)) -> Frame {
        let mut img = Rgb { w: 1000, h: 600, px: vec![40; 1000 * 600 * 3] };
        draw(&mut img);
        let mut bgra = vec![255u8; 1000 * 600 * 4];
        for i in 0..1000 * 600 {
            bgra[i * 4] = img.px[i * 3 + 2];
            bgra[i * 4 + 1] = img.px[i * 3 + 1];
            bgra[i * 4 + 2] = img.px[i * 3];
        }
        Frame { at: (0, 0), width: 1000, height: 600, bgra: Arc::new(bgra), capture_ms: 0 }
    }

    /// (left edge, title, selected)
    fn tabs(list: &[(i32, &str, bool)]) -> Frame {
        let l: Vec<(i32, String, bool)> = list.iter().map(|t| (t.0, t.1.to_string(), t.2)).collect();
        frame(move |img| {
            for (x, t, on) in &l {
                fill_rect(img, *x, 4, x + 128, 34, if *on { [90, 90, 96] } else { [58, 58, 62] });
                fill_rect(img, x + 8, 12, x + 20, 24, [220, 120, 60]);
                draw_text(img, x + 28, 12, t, 2, [230, 230, 230], false);
            }
        })
    }

    const H: (i32, i32) = (44, 13);

    /// Closing the first of the tabs moved the others.
    #[test]
    fn tabs_that_slide_are_followed() {
        let before = tabs(&[(10, "Gmail", true), (140, "Belge", false), (270, "Video", false), (400, "Harita", false)]);
        // "Belge" was closed: the two after it slid left by 130
        let after = tabs(&[(10, "Gmail", true), (140, "Video", false), (270, "Harita", false)]);
        assert_eq!(follow(&before, &after, (330, 18), H), Follow::Moved(-130, 0));
        assert_eq!(follow(&before, &after, (460, 18), H), Follow::Moved(-130, 0));
        assert_eq!(follow(&before, &after, (60, 18), H), Follow::Same);
        // the closed one is nowhere
        assert_eq!(follow(&before, &after, (200, 18), H), Follow::Gone);
        // becoming the selected tab changes its colour, not what it is
        let picked = tabs(&[(10, "Gmail", false), (140, "Belge", true), (270, "Video", false), (400, "Harita", false)]);
        assert_eq!(follow(&before, &picked, (200, 18), H), Follow::Same);
    }

    /// Type a message and the microphone beside the box becomes a send arrow: same place, meant.
    #[test]
    fn a_button_that_changes_in_place_is_still_it() {
        let bar = |icon: &'static str, text: &'static str| {
            frame(move |img| {
                draw_text(img, 300, 470, "Dun aksam geldi mi", 2, [220, 220, 220], false);
                fill_rect(img, 200, 520, 800, 560, [70, 70, 78]);
                draw_text(img, 220, 534, text, 2, [230, 230, 230], false);
                draw_text(img, 700, 534, "GIF", 2, [230, 230, 230], false);
                draw_text(img, 762, 534, icon, 2, [240, 240, 240], true);
                draw_text(img, 830, 534, "Ayar", 2, [200, 200, 200], false);
            })
        };
        assert_eq!(follow(&bar("O", "Mesaj yaz"), &bar(">", "Mesaj yaz"), (770, 541), (13, 12)), Follow::Same);
        assert_eq!(follow(&bar("O", "Mesaj yaz"), &bar(">", "DC gel"), (770, 541), (13, 12)), Follow::Same);
    }

    #[test]
    fn four_tabs_of_one_name() {
        let t = "Erisim";
        let four = tabs(&[(10, t, true), (140, t, false), (270, t, false), (400, t, false)]);
        // the last one is gone and the rest grew by 40 each
        let three = tabs(&[(10, t, true), (180, t, false), (350, t, false)]);
        // each click still lands on one of them — the nearest
        assert_eq!(follow(&four, &three, (330, 18), H), Follow::Moved(80, 0));
        assert_eq!(follow(&four, &three, (200, 18), H), Follow::Moved(40, 0));
    }

    #[test]
    fn rows_scroll_and_empty_areas_stay_unknown() {
        let list = |dy: i32| {
            frame(move |img| {
                for (i, t) in ["Ayse", "Mehmet", "Zeynep", "Volkan", "Deniz"].iter().enumerate() {
                    draw_text(img, 120, 100 + dy + i as i32 * 60, t, 2, [240, 240, 240], false);
                }
            })
        };
        assert_eq!(follow(&list(0), &list(-60), (150, 226), H), Follow::Moved(0, -60));
        assert_eq!(follow(&list(0), &list(0), (150, 226), H), Follow::Same);
        assert_eq!(follow(&list(0), &list(-60), (700, 300), H), Follow::Blank);
        // near an edge of the screen
        assert_ne!(follow(&list(0), &list(0), (2, 2), H), Follow::Gone);
        let t0 = std::time::Instant::now();
        follow(&list(0), &list(-60), (150, 226), H);
        eprintln!("follow: {:?}", t0.elapsed());
    }
}
