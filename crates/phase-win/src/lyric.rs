//! An answer as running words (phase 1): no window, no box. The words stand on the screen and light
//! up as they are spoken, line after line, like the words of a song.
//!
//! This half is plain geometry and pixels (tested and previewed on any host): [`Lyric`] lays a
//! text out in lines and draws the moment `pos` (how many words have been said, with a fraction
//! inside the current one) at the scroll position `top` (in lines). The overlay thread decides both
//! ([`Pace`]).

use crate::render::Fonts;

/// One word as an alpha mask; the pen starts at its left edge, `base` px below its top.
pub struct TextMask {
    pub w: usize,
    pub h: usize,
    /// how far the pen moves on
    pub adv: f32,
    pub base: f32,
    pub a: Vec<u8>,
}

/// (text, size in px) → its mask.
pub type Draw<'a> = &'a dyn Fn(&str, f32) -> TextMask;

struct Word {
    mask: TextMask,
    x: f32,
    line: usize,
    /// where it stands in the text (UTF-16, what a browser's word events count in)
    at: usize,
    /// how long it takes to say, about
    secs: f64,
}

struct Line {
    /// the soft shade behind it: alpha, `pad` px larger than the line on every side
    halo: Vec<u8>,
}

pub struct Lyric {
    words: Vec<Word>,
    lines: Vec<Line>,
    w: usize,
    line_h: usize,
    pad: usize,
    asc: f32,
    /// light words for a dark screen, dark ones for a bright screen
    light: bool,
    rtl: bool,
    soft: f32,
}

/// Lines that can be seen at a time.
const SEEN: usize = 3;

const CREAM: (u8, u8, u8) = (255, 249, 240);
const INK: (u8, u8, u8) = (43, 36, 32);

fn is_rtl(c: char) -> bool {
    matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF)
}

/// Written without spaces: every sign may end a line.
fn is_wide(c: char) -> bool {
    matches!(c as u32, 0x0E00..=0x0E7F | 0x2E80..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF)
}

/// The pieces that light up one after the other: (text, place, a line ends behind it).
fn pieces(text: &str) -> Vec<(String, usize, bool, bool)> {
    let mut out: Vec<(String, usize, bool, bool)> = Vec::new();
    let (mut cur, mut from, mut at) = (String::new(), 0usize, 0usize);
    let push = |cur: &mut String, from: usize, space: bool, out: &mut Vec<(String, usize, bool, bool)>| {
        if !cur.is_empty() {
            out.push((std::mem::take(cur), from, false, space));
        }
    };
    for c in text.chars() {
        let n = c.len_utf16();
        if c == '\n' {
            push(&mut cur, from, true, &mut out);
            if let Some(l) = out.last_mut() {
                l.2 = true;
            }
        } else if c.is_whitespace() {
            push(&mut cur, from, true, &mut out);
        } else {
            let wide = is_wide(c);
            // (Korean is written with spaces)
            let own = wide && !matches!(c as u32, 0xAC00..=0xD7AF) && c.is_alphanumeric();
            if own {
                push(&mut cur, from, false, &mut out);
            }
            if cur.is_empty() {
                from = at;
            }
            cur.push(c);
        }
        at += n;
    }
    push(&mut cur, from, true, &mut out);
    out
}

fn box_blur(a: &mut Vec<u8>, w: usize, h: usize, r: usize) {
    if r == 0 || w == 0 || h == 0 {
        return;
    }
    let n = (2 * r + 1) as u32;
    let mut tmp = vec![0u8; w * h];
    for y in 0..h {
        let row = &a[y * w..(y + 1) * w];
        let mut s: u32 = row.iter().take(r).map(|v| *v as u32).sum();
        for x in 0..w {
            if x + r < w {
                s += row[x + r] as u32;
            }
            if x > r {
                s -= row[x - r - 1] as u32;
            }
            tmp[y * w + x] = (s / n) as u8;
        }
    }
    for x in 0..w {
        let mut s: u32 = (0..r.min(h)).map(|y| tmp[y * w + x] as u32).sum();
        for y in 0..h {
            if y + r < h {
                s += tmp[(y + r) * w + x] as u32;
            }
            if y > r {
                s -= tmp[(y - r - 1) * w + x] as u32;
            }
            a[y * w + x] = (s / n) as u8;
        }
    }
}

impl Lyric {
    /// `max_w`: the widest a line may be (px).
    pub fn new(text: &str, max_w: f32, scale: f32, light: bool, draw: Draw) -> Lyric {
        let s = scale.max(0.5);
        let px = 30.0 * s;
        let rtl = text.chars().find(|c| c.is_alphabetic()).is_some_and(is_rtl);
        let space = (draw("n n", px).adv - draw("nn", px).adv).clamp(px * 0.18, px * 0.45);
        let mut words: Vec<Word> = Vec::new();
        let (mut line, mut x, mut widths) = (0usize, 0f32, vec![0f32]);
        let mut gap = false; // a space belongs in front of the next one
        for (t, at, ends, spaced) in pieces(text) {
            let mask = draw(&t, px);
            let lead = if gap && x > 0.0 { space } else { 0.0 };
            if x > 0.0 && x + lead + mask.adv > max_w {
                line += 1;
                x = 0.0;
                widths.push(0.0);
            } else {
                x += lead;
            }
            let letters = t.chars().filter(|c| c.is_alphanumeric()).count() as f64;
            let wide = t.chars().next().is_some_and(is_wide);
            let pause = match t.chars().last() {
                Some('.' | '!' | '?' | '…' | '。' | '？' | '！') => 0.42,
                Some(',' | ';' | ':' | '،' | '、' | '，') => 0.22,
                _ => 0.0,
            };
            let secs = if wide { 0.17 * letters.max(1.0) } else { 0.12 + 0.056 * letters.max(1.0) } + pause;
            let adv = mask.adv;
            words.push(Word { mask, x, line, at, secs });
            x += adv;
            widths[line] = x;
            gap = spaced;
            if ends {
                line += 1;
                x = 0.0;
                gap = false;
                widths.push(0.0);
            }
        }
        while widths.len() > 1 && widths.last() == Some(&0.0) {
            widths.pop();
        }
        // (an empty line between two paragraphs is not kept)
        let wmax = widths.iter().cloned().fold(1.0, f32::max);
        let asc = words.iter().map(|w| w.mask.base).fold(px * 0.8, f32::max);
        let line_h = (px * 1.42).round() as usize;
        let pad = (20.0 * s).round() as usize;
        let w = wmax.ceil() as usize;
        for v in words.iter_mut() {
            let lw = widths[v.line.min(widths.len() - 1)];
            // every line in the middle; right to left the first word stands on the right
            let x = if rtl { lw - v.x - v.mask.adv } else { v.x };
            v.x = (wmax - lw) / 2.0 + x;
        }
        let mut l = Lyric { words, lines: vec![], w, line_h, pad, asc, light, rtl, soft: 16.0 * s };
        for i in 0..widths.len() {
            l.lines.push(Line { halo: l.halo(i, s) });
        }
        l
    }

    fn halo(&self, line: usize, s: f32) -> Vec<u8> {
        let (w, h) = (self.w + 2 * self.pad, self.line_h + 2 * self.pad);
        let mut a = vec![0u8; w * h];
        for wd in self.words.iter().filter(|x| x.line == line) {
            let (ox, oy) = ((wd.x + self.pad as f32).round() as i32, (self.pad as f32 + self.asc - wd.mask.base).round() as i32);
            for y in 0..wd.mask.h {
                for x in 0..wd.mask.w {
                    let (px, py) = (ox + x as i32, oy + y as i32);
                    if px >= 0 && py >= 0 && (px as usize) < w && (py as usize) < h {
                        let d = &mut a[py as usize * w + px as usize];
                        *d = (*d).max(wd.mask.a[y * wd.mask.w + x]);
                    }
                }
            }
        }
        // a wide soft shade and a narrow one that keeps the edges clear
        let mut far = a.clone();
        let r = (6.0 * s).round() as usize;
        for _ in 0..3 {
            box_blur(&mut far, w, h, r);
        }
        let mut near = a;
        let r = (1.6 * s).round().max(1.0) as usize;
        box_blur(&mut near, w, h, r);
        box_blur(&mut near, w, h, r);
        far.iter().zip(&near).map(|(f, n)| ((*f as u32 * 2).min(255) * 62 / 100 + *n as u32 * 55 / 100).min(235) as u8).collect()
    }

    pub fn words(&self) -> usize {
        self.words.len()
    }
    pub fn lines(&self) -> usize {
        self.lines.len()
    }
    pub fn secs(&self, word: usize) -> f64 {
        self.words.get(word).map(|w| w.secs).unwrap_or(0.0)
    }
    /// The word that stands at this place of the text.
    pub fn word_at(&self, at: usize) -> usize {
        self.words.iter().rposition(|w| w.at <= at).unwrap_or(0)
    }
    pub fn line_of(&self, pos: f64) -> usize {
        self.words.get((pos.floor().max(0.0) as usize).min(self.words.len().saturating_sub(1))).map(|w| w.line).unwrap_or(0)
    }
    /// Lines on the screen at a time.
    pub fn seen(&self) -> usize {
        self.lines.len().clamp(1, SEEN)
    }
    pub fn size(&self) -> (u32, u32) {
        ((self.w + 2 * self.pad) as u32, (self.seen() * self.line_h + 2 * self.pad) as u32)
    }
    /// The scroll position (in lines) at which `line` is read: with one line above it.
    pub fn top_for(&self, line: usize) -> f64 {
        (line as f64 - 1.0).clamp(0.0, (self.lines.len() - self.seen()) as f64)
    }

    /// Draw the moment into `out` (premultiplied BGRA, [`Lyric::size`]).
    pub fn draw(&self, pos: f64, top: f64, out: &mut Vec<u8>) {
        let (w, h) = (self.size().0 as usize, self.size().1 as usize);
        out.clear();
        out.resize(w * h * 4, 0);
        let (text, shade) = if self.light { (CREAM, INK) } else { (INK, CREAM) };
        let now = self.line_of(pos);
        let whole = self.lines.len() <= self.seen();
        // a line comes and goes as a whole, a little before it reaches the edge
        let seen = self.seen() as f64;
        let there = |line: usize| {
            let t = line as f64 - top;
            if whole { 1.0 } else { (1.0 + t * 1.5).min(1.0 - (t - (seen - 1.0)) * 1.5).clamp(0.0, 1.0) as f32 }
        };
        let blend = |out: &mut [u8], i: usize, c: (u8, u8, u8), a: f32| {
            if a <= 0.004 {
                return;
            }
            let ia = 1.0 - a;
            for (k, v) in [c.2, c.1, c.0].into_iter().enumerate() {
                out[i + k] = (v as f32 * a + out[i + k] as f32 * ia + 0.5) as u8;
            }
            out[i + 3] = (255.0 * a + out[i + 3] as f32 * ia + 0.5) as u8;
        };
        for (n, l) in self.lines.iter().enumerate() {
            let y0 = (n as f64 - top) as f32 * self.line_h as f32;
            if y0 < -(self.line_h as f32) * 1.2 || y0 > h as f32 {
                continue;
            }
            // what was read steps back a little
            let f = if n < now { 0.62 } else { 1.0 } * there(n);
            if f <= 0.0 {
                continue;
            }
            let (yi, yf) = (y0.floor() as i32, y0 - y0.floor());
            let lh = self.line_h + 2 * self.pad;
            for y in 0..=lh {
                let py = yi + y as i32;
                if py < 0 || py as usize >= h {
                    continue;
                }
                let row = |r: usize, x: usize| if r < lh { l.halo[r * w + x] as f32 } else { 0.0 };
                for x in 0..w {
                    let a = row(y, x) * (1.0 - yf) + if y > 0 { row(y - 1, x) * yf } else { 0.0 };
                    if a > 1.0 {
                        blend(out, (py as usize * w + x) * 4, shade, a / 255.0 * f);
                    }
                }
            }
        }
        for (i, wd) in self.words.iter().enumerate() {
            let y0 = self.pad as f32 + (wd.line as f64 - top) as f32 * self.line_h as f32 + self.asc - wd.mask.base;
            if y0 + wd.mask.h as f32 + 1.0 < 0.0 || y0 > h as f32 {
                continue;
            }
            let f = if wd.line < now { 0.62 } else { 1.0 } * there(wd.line);
            if f <= 0.0 {
                continue;
            }
            let x0 = (wd.x + self.pad as f32).round();
            let said = (pos - i as f64).clamp(0.0, 1.0) as f32;
            let (yi, yf) = (y0.floor() as i32, y0 - y0.floor());
            let (mw, mh) = (wd.mask.w, wd.mask.h);
            // the light runs through the word, with a soft front
            let front = said * (mw as f32 + self.soft);
            for y in 0..=mh {
                let py = yi + y as i32;
                if py < 0 || py as usize >= h {
                    continue;
                }
                for x in 0..mw {
                    let px = x0 as i32 + x as i32;
                    if px < 0 || px as usize >= w {
                        continue;
                    }
                    let m = |r: usize| if r < mh { wd.mask.a[r * mw + x] as f32 } else { 0.0 };
                    let a = m(y) * (1.0 - yf) + if y > 0 { m(y - 1) * yf } else { 0.0 };
                    if a > 1.0 {
                        let along = if self.rtl { (mw - x) as f32 } else { x as f32 };
                        let lit = ((front - along) / self.soft).clamp(0.0, 1.0);
                        blend(out, (py as usize * w + px as usize) * 4, text, a / 255.0 * f * (0.46 + 0.54 * lit));
                    }
                }
            }
        }
    }
}

/// Where the reading is: led by the voice's word events, or by itself.
pub struct Pace {
    start: f64,
    /// (word, when) the voice said last
    heard: Option<(usize, f64)>,
    /// how long to wait for the voice
    wait: f64,
    ended: Option<f64>,
}

impl Pace {
    /// `now` in seconds; `voice`: somebody is going to read it.
    pub fn new(now: f64, voice: bool) -> Pace {
        Pace { start: now + if voice { 4.8 } else { 0.25 }, heard: None, wait: 0.9, ended: None }
    }
    pub fn at(&mut self, word: usize, now: f64) {
        if self.heard.is_none_or(|h| word >= h.0) {
            self.heard = Some((word, now));
        }
    }
    /// The voice is through.
    pub fn end(&mut self, now: f64) {
        self.ended.get_or_insert(now);
    }
    /// How many words are read by now.
    pub fn pos(&self, l: &Lyric, now: f64) -> f64 {
        let n = l.words();
        if let Some(e) = self.ended {
            // the rest catches up in a moment
            let p = self.free(l, e);
            return (p + (now - e) * 14.0).min(n as f64);
        }
        self.free(l, now)
    }
    fn free(&self, l: &Lyric, now: f64) -> f64 {
        let n = l.words();
        let (mut w, mut t) = match self.heard {
            Some((w, t)) => {
                let d = l.secs(w).max(0.08);
                let on = now - t;
                // not into the next word before the voice is; it may have stopped telling, though
                if on <= d * 1.6 + self.wait {
                    return w as f64 + (on / d).clamp(0.0, 0.97);
                }
                (w + 1, t + d * 1.6 + self.wait)
            }
            None => (0, self.start),
        };
        if now <= t {
            return w as f64;
        }
        while w < n {
            let d = l.secs(w).max(0.05);
            if now < t + d {
                return w as f64 + (now - t) / d;
            }
            t += d;
            w += 1;
        }
        n as f64
    }
}

/// The mask of a word with the overlay's own font.
pub fn mask(fonts: &Fonts, text: &str, px: f32) -> TextMask {
    let (adv, asc, desc) = fonts.measure(text, px);
    let (w, h) = ((adv + px * 0.3).ceil().max(1.0) as u32, (asc - desc + px * 0.1).ceil().max(1.0) as u32);
    let mut p = crate::render::new_pixmap(w, h);
    fonts.draw(&mut p, text, 0.0, asc, px, (255, 255, 255, 255));
    TextMask { w: p.width() as usize, h: p.height() as usize, adv, base: asc, a: p.data().chunks_exact(4).map(|c| c[3]).collect() }
}

/// A clock on the screen: "17:30", "02:14.6" — digits in cells of one width, so nothing jumps.
/// Premultiplied BGRA with its size.
pub fn dial(text: &str, px: f32, light: bool, draw: Draw) -> (Vec<u8>, u32, u32) {
    let cell = "0123456789".chars().map(|c| draw(&c.to_string(), px).adv).fold(1.0, f32::max);
    let masks: Vec<(TextMask, f32, f32)> = text
        .chars()
        .map(|c| {
            let small = matches!(c, ':' | '.' | ' ');
            let m = draw(&c.to_string(), px);
            let w = if c.is_ascii_digit() { cell } else if small { m.adv.max(px * 0.22) } else { m.adv };
            let off = (w - m.adv) / 2.0;
            (m, w, off)
        })
        .collect();
    let pad = (px * 0.6).ceil() as usize;
    let asc = masks.iter().map(|m| m.0.base).fold(px * 0.8, f32::max);
    let (w, h) = (masks.iter().map(|m| m.1).sum::<f32>().ceil() as usize + 2 * pad, (px * 1.3).ceil() as usize + 2 * pad);
    let mut a = vec![0u8; w * h];
    let mut x = pad as f32;
    for (m, adv, off) in &masks {
        let (ox, oy) = ((x + off).round() as usize, (pad as f32 + asc - m.base).round().max(0.0) as usize);
        for y in 0..m.h {
            for i in 0..m.w {
                if ox + i < w && oy + y < h {
                    let d = &mut a[(oy + y) * w + ox + i];
                    *d = (*d).max(m.a[y * m.w + i]);
                }
            }
        }
        x += adv;
    }
    let mut halo = a.clone();
    let r = (px * 0.15).round().max(1.0) as usize;
    for _ in 0..3 {
        box_blur(&mut halo, w, h, r);
    }
    let (text, shade) = if light { (CREAM, INK) } else { (INK, CREAM) };
    let mut out = vec![0u8; w * h * 4];
    for i in 0..w * h {
        let (s, t) = ((halo[i] as f32 * 1.7).min(200.0) / 255.0, a[i] as f32 / 255.0);
        for (k, (sc, tc)) in [(shade.2, text.2), (shade.1, text.1), (shade.0, text.0)].into_iter().enumerate() {
            out[i * 4 + k] = (tc as f32 * t + sc as f32 * s * (1.0 - t) + 0.5) as u8;
        }
        out[i * 4 + 3] = (255.0 * (t + s * (1.0 - t)) + 0.5) as u8;
    }
    (out, w as u32, h as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stub(t: &str, px: f32) -> TextMask {
        let w = (t.chars().count() as f32 * px * 0.5).ceil() as usize;
        TextMask { w, h: px as usize, adv: w as f32, base: px * 0.8, a: vec![255; w * px as usize] }
    }

    #[test]
    fn words_and_their_places() {
        let l = Lyric::new("Saat 17:30. Çayın hazır, afiyet olsun!", 300.0, 1.0, true, &stub);
        assert_eq!(l.words(), 6);
        assert!(l.lines() >= 2);
        // what a browser's word event says (UTF-16 places)
        assert_eq!((l.word_at(0), l.word_at(5), l.word_at(12), l.word_at(14)), (0, 1, 2, 2));
        let ja = Lyric::new("今日は晴れです。", 200.0, 1.0, true, &stub);
        assert!(ja.words() >= 7 && ja.lines() >= 1, "{} words", ja.words());
        let ar = Lyric::new("مرحبا بك في البيت", 900.0, 1.0, true, &stub);
        assert!(ar.words[0].x > ar.words[3].x, "right to left");
        let two = Lyric::new("Bir.\nİki.", 900.0, 1.0, true, &stub);
        assert_eq!(two.lines(), 2);
    }

    #[test]
    fn it_follows_the_voice() {
        let l = Lyric::new("bir iki üç dört beş altı", 900.0, 1.0, true, &stub);
        let mut p = Pace::new(0.0, true);
        assert_eq!(p.pos(&l, 1.0), 0.0, "waits for the voice");
        p.at(l.word_at(0), 1.5);
        p.at(l.word_at(4), 2.0);
        let a = p.pos(&l, 2.05);
        assert!((1.0..2.0).contains(&a), "{a}");
        assert!(p.pos(&l, 2.6) < 2.0, "not ahead of the voice");
        assert!(p.pos(&l, 6.0) > 3.0, "the voice tells no more words: it goes on by itself");
        p.end(6.0);
        assert_eq!(p.pos(&l, 7.0), 6.0);
        // nobody reads it: by itself
        let q = Pace::new(0.0, false);
        assert!(q.pos(&l, 0.6) > 0.5 && q.pos(&l, 5.0) == 6.0);
        // the voice never came
        assert!(Pace::new(0.0, true).pos(&l, 3.2) == 0.0 && Pace::new(0.0, true).pos(&l, 5.6) > 1.0);
    }

    #[test]
    fn a_moment_of_it() {
        let l = Lyric::new("Tarkan'ın en çok dinlenen şarkısı Kuzu Kuzu, iki yüz on dört milyon kez dinlenmiş. Şimdi çalıyor.", 360.0, 1.0, true, &stub);
        assert!(l.lines() > 3 && l.seen() == 3);
        let (w, h) = l.size();
        let mut a = Vec::new();
        l.draw(0.0, 0.0, &mut a);
        assert_eq!(a.len(), (w * h * 4) as usize);
        let sum = |v: &[u8]| v.chunks_exact(4).map(|p| p[2] as u64).sum::<u64>();
        let dim = sum(&a);
        l.draw(4.0, 0.0, &mut a);
        assert!(sum(&a) > dim, "what was said is brighter");
        for p in a.chunks_exact(4) {
            assert!(p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3], "premultiplied");
        }
        assert_eq!((l.top_for(0), l.top_for(2)), (0.0, 1.0));
        assert_eq!(l.top_for(l.lines() - 1), (l.lines() - 3) as f64);
        let (d, dw, dh) = dial("02:14.6", 40.0, true, &stub);
        assert_eq!(d.len(), (dw * dh * 4) as usize);
        assert_eq!(dial("12:11.1", 40.0, true, &stub).1, dw, "it never changes its width");
    }
}
