//! Text on the screen via Windows' own OCR engine (Windows.Media.Ocr, v0.6.7).
//!
//! UI Automation does not see everything: web pages in some browsers, games, Blender and other
//! apps that draw their own UI. OCR reads the words where they are drawn, so "X'e tıkla" and the
//! agent's `find` work there too. v1.4: the picture is enlarged and read in parallel bands (see
//! `ocrband`).

use crate::ocrband::{bands, better, cut, enlarge, line_doubt, patches, Band};
use anyhow::{anyhow, Result};
use phase_types::{Frame, OcrWord, Rect};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Instant;
use ::windows::core::HSTRING;
use ::windows::Globalization::Language;
use ::windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use ::windows::Media::Ocr::OcrEngine;
use ::windows::Security::Cryptography::CryptographicBuffer;
use windows_sys::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

fn engine(lang_hint: &str) -> Result<OcrEngine> {
    // the user's own language first, then the ones Windows is set to, then English
    if lang_hint.is_empty() {
        if let Ok(e) = OcrEngine::TryCreateFromUserProfileLanguages() {
            return Ok(e);
        }
    }
    for tag in [lang_hint, lang_hint.split('-').next().unwrap_or(""), "tr-TR", "en-US"] {
        if tag.is_empty() || (tag == "tr-TR" && !lang_hint.starts_with("tr")) {
            continue;
        }
        if let Ok(l) = Language::CreateLanguage(&HSTRING::from(tag)) {
            if OcrEngine::IsLanguageSupported(&l).unwrap_or(false) {
                if let Ok(e) = OcrEngine::TryCreateFromLanguage(&l) {
                    return Ok(e);
                }
            }
        }
    }
    OcrEngine::TryCreateFromUserProfileLanguages().map_err(|e| anyhow!("no OCR language installed: {e}"))
}

/// The second reading of doubtful lines may take this many pixels …
const AGAIN_PX: usize = 2_600_000;
/// … and is not worth it on a machine that is slower than this (ms per million px).
const AGAIN_COST: f64 = 90.0;

/// A thread that must not make the pointer or the bar stutter (v1.6: four bands at normal
/// priority took every core for 0.15 s, just while something was gliding).
fn step_back() {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
    unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

/// v1.6: lines that came out as no words, read once more: dark on white, larger.
fn read_again(f: &Frame, words: &mut Vec<OcrWord>, lang: &str) -> Result<(usize, usize)> {
    // the lines as they were read: (first word, count, box)
    let mut lines: Vec<(usize, usize, Rect)> = Vec::new();
    for (i, w) in words.iter().enumerate() {
        match lines.last_mut().filter(|l| words[l.0].line == w.line) {
            Some(l) => {
                l.1 += 1;
                let (x, y) = (l.2.x.min(w.rect.x), l.2.y.min(w.rect.y));
                l.2 = Rect::new(x, y, (l.2.x + l.2.w).max(w.rect.x + w.rect.w) - x, (l.2.y + l.2.h).max(w.rect.y + w.rect.h) - y);
            }
            None => lines.push((i, 1, w.rect)),
        }
    }
    fn text<'a>(words: &'a [OcrWord], l: &(usize, usize, Rect)) -> Vec<&'a str> {
        words[l.0..l.0 + l.1].iter().map(|w| w.text.as_str()).collect()
    }
    let odd: Vec<(usize, usize, Rect)> = lines.iter().filter(|l| line_doubt(&text(words, l)) >= 0.22).copied().collect();
    if odd.is_empty() {
        return Ok((0, 0));
    }
    let (px, w, h, list) = patches(&f.bgra, f.width as usize, f.height as usize, &odd.iter().map(|l| l.2).collect::<Vec<_>>(), AGAIN_PX);
    if list.is_empty() {
        return Ok((odd.len(), 0));
    }
    let eng = engine(lang)?;
    let buf = CryptographicBuffer::CreateFromByteArray(&px)?;
    let bmp = SoftwareBitmap::CreateCopyFromBuffer(&buf, BitmapPixelFormat::Bgra8, w as i32, h as i32)?;
    let res = eng.RecognizeAsync(&bmp)?.join()?;
    let mut fresh: Vec<Vec<OcrWord>> = vec![Vec::new(); list.len()];
    let got = res.Lines()?;
    for li in 0..got.Size()? {
        let ws = got.GetAt(li)?.Words()?;
        for wi in 0..ws.Size()? {
            let wd = ws.GetAt(wi)?;
            let b = wd.BoundingRect()?;
            let mid = b.Y as f64 + b.Height as f64 / 2.0;
            if let Some(k) = list.iter().position(|p| p.holds(mid)) {
                fresh[k].push(OcrWord { text: wd.Text()?.to_string_lossy(), rect: list[k].back(b.X as f64, b.Y as f64, b.Width as f64, b.Height as f64), line: 0 });
            }
        }
    }
    // from the last to the first: the places of the earlier lines stay right
    let mut n = 0;
    for (p, mut v) in list.iter().zip(fresh).rev() {
        let l = odd[p.line];
        v.sort_by_key(|w| w.rect.x);
        if better(&text(words, &l), &v.iter().map(|w| w.text.as_str()).collect::<Vec<_>>()) {
            let id = words[l.0].line;
            v.iter_mut().for_each(|w| w.line = id);
            words.splice(l.0..l.0 + l.1, v);
            n += 1;
        }
    }
    Ok((odd.len(), n))
}

/// ms per million (enlarged) px of the last readings, ×16 (a running mean): slow machines read a
/// smaller picture.
static COST: AtomicU32 = AtomicU32::new(0);

/// One band of the region, enlarged by `s`. Lines keep apart from other bands' by `first_line`.
fn recognize(f: &Frame, region: Rect, band: Band, s: f64, lang: &str, first_line: u32) -> Result<Vec<OcrWord>> {
    let eng = engine(lang)?;
    let (px, w, h) = cut(&f.bgra, f.width as usize, f.height as usize, region, band.y0, band.y1, s);
    if w < 16 || h < 16 {
        return Ok(vec![]);
    }
    let buf = CryptographicBuffer::CreateFromByteArray(&px)?;
    let bmp = SoftwareBitmap::CreateCopyFromBuffer(&buf, BitmapPixelFormat::Bgra8, w as i32, h as i32)?;
    let res = eng.RecognizeAsync(&bmp)?.join()?;
    let lines = res.Lines()?;
    let mut out = Vec::new();
    let at = |v: f32| (v as f64 / s).round() as i32;
    for li in 0..lines.Size()? {
        let words = lines.GetAt(li)?.Words()?;
        let mut line = Vec::new();
        for wi in 0..words.Size()? {
            let wd = words.GetAt(wi)?;
            let b = wd.BoundingRect()?;
            let rect = Rect::new(region.x.max(0) + at(b.X), (region.y + band.y0).max(0) + at(b.Y), at(b.Width).max(1), at(b.Height).max(1));
            line.push(OcrWord { text: wd.Text()?.to_string_lossy(), rect, line: first_line + li });
        }
        // a whole line belongs to one band
        let (Some(top), Some(bottom)) = (line.iter().map(|w| w.rect.y).min(), line.iter().map(|w| w.rect.y + w.rect.h).max()) else { continue };
        let mid = (top + bottom) / 2 - region.y;
        if mid >= band.own0 && mid < band.own1 {
            out.extend(line);
        }
    }
    Ok(out)
}

/// OCR a screen region of a captured frame; the bands are read side by side on fresh MTA threads.
pub fn ocr(frame: Frame, region: Rect, lang: &str) -> Result<Vec<OcrWord>> {
    let t0 = Instant::now();
    let limit = OcrEngine::MaxImageDimension().unwrap_or(2600).max(800);
    let cost = COST.load(Ordering::Relaxed) as f64 / 16.0;
    let s = enlarge(region.w, region.h, super::dpi::scale_factor(), limit, cost);
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
    let parts = bands(region.h, (cores / 2).clamp(1, 4));
    let mut threads = Vec::new();
    for (i, band) in parts.iter().copied().enumerate() {
        let (f, lang) = (frame.clone(), lang.to_string());
        threads.push(std::thread::Builder::new().name("phase-ocr".into()).spawn(move || {
            step_back();
            unsafe { CoInitializeEx(std::ptr::null(), COINIT_MULTITHREADED as _) };
            let r = recognize(&f, region, band, s, &lang, i as u32 * 100_000);
            unsafe { CoUninitialize() };
            r
        })?);
    }
    let mut out = Vec::new();
    let mut failed = None;
    for t in threads {
        match t.join() {
            Ok(Ok(v)) => out.extend(v),
            Ok(Err(e)) => failed = Some(e),
            Err(_) => failed = Some(anyhow!("OCR thread panicked")),
        }
    }
    if let (true, Some(e)) = (out.is_empty(), failed) {
        return Err(e);
    }
    let ms = t0.elapsed().as_millis() as f64;
    let mpx = (region.w as f64 * region.h as f64 * s * s / 1e6).max(0.05);
    let now = (ms / mpx).min(4000.0);
    let mean = if cost > 0.0 { cost * 0.6 + now * 0.4 } else { now };
    if mpx > 0.5 {
        COST.store((mean * 16.0) as u32, Ordering::Relaxed);
    }
    log::debug!("ocr: {}x{} ×{s:.2} in {} bands, {ms:.0} ms", region.w, region.h, parts.len());
    if mean <= AGAIN_COST {
        let t1 = Instant::now();
        let (f, l2, mut words) = (frame, lang.to_string(), out);
        let first = words.clone();
        let t = std::thread::Builder::new().name("phase-ocr".into()).spawn(move || {
            step_back();
            unsafe { CoInitializeEx(std::ptr::null(), COINIT_MULTITHREADED as _) };
            let r = read_again(&f, &mut words, &l2);
            unsafe { CoUninitialize() };
            (r, words)
        })?;
        return Ok(match t.join() {
            Ok((Ok((odd, n)), words)) => {
                if odd > 0 {
                    log::info!("ocr: {odd} doubtful line(s) read again, {n} better, in {} ms", t1.elapsed().as_millis());
                }
                words
            }
            Ok((Err(e), _)) => {
                log::info!("ocr: the second reading failed: {e:#}");
                first
            }
            Err(_) => first,
        });
    }
    Ok(out)
}
