//! Text on the screen, read by Tesseract. Browsers and programs that tell the accessibility bus
//! nothing are read this way, and so is nearly everything under a Wayland desktop that does not say
//! where its windows are. The picture is enlarged and read in bands side by side (`ocrband`).

use anyhow::{bail, Context, Result};
use phase_draw::ocrband::{bands, cut, enlarge, Band};
use phase_types::{Frame, OcrWord, Rect};
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

/// ms per million (enlarged) pixels of the last readings, ×16.
static COST: AtomicU32 = AtomicU32::new(0);

/// The languages Tesseract has here; empty: it is not installed.
fn installed() -> &'static [String] {
    static L: OnceLock<Vec<String>> = OnceLock::new();
    L.get_or_init(|| {
        let Ok(o) = Command::new("tesseract").arg("--list-langs").stdin(Stdio::null()).output() else { return vec![] };
        // the list goes to stdout or stderr, depending on the version
        let all = format!("{}\n{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        all.lines().map(str::trim).filter(|l| !l.is_empty() && !l.contains(' ') && *l != "osd").map(String::from).collect()
    })
}

pub fn available() -> bool {
    !installed().is_empty()
}

/// "tr-TR" → "tur", as Tesseract names its languages.
pub fn code(lang: &str) -> &'static str {
    match lang.split(['-', '_']).next().unwrap_or("") {
        "tr" => "tur",
        "de" => "deu",
        "fr" => "fra",
        "es" => "spa",
        "it" => "ita",
        "pt" => "por",
        "nl" => "nld",
        "pl" => "pol",
        "ru" => "rus",
        "uk" => "ukr",
        "bg" => "bul",
        "el" => "ell",
        "cs" => "ces",
        "sk" => "slk",
        "ro" => "ron",
        "hu" => "hun",
        "sv" => "swe",
        "da" => "dan",
        "nb" | "no" | "nn" => "nor",
        "fi" => "fin",
        "ar" => "ara",
        "he" | "iw" => "heb",
        "fa" => "fas",
        "hi" => "hin",
        "ja" => "jpn",
        "ko" => "kor",
        "zh" => "chi_sim",
        "vi" => "vie",
        "id" => "ind",
        "az" => "aze",
        _ => "eng",
    }
}

fn languages(lang: &str, have: &[String]) -> String {
    let mut v: Vec<&str> = [code(lang), "eng"].into_iter().filter(|l| have.iter().any(|h| h == l)).collect();
    v.dedup();
    if v.is_empty() {
        have.first().cloned().unwrap_or_else(|| "eng".into())
    } else {
        v.join("+")
    }
}

/// Tesseract's table: level, page, block, paragraph, line, word, left, top, width, height, how sure, text.
pub fn parse(tsv: &str) -> Vec<(String, Rect, u32)> {
    let mut out = Vec::new();
    let mut lines: Vec<(u32, u32, u32)> = Vec::new();
    for l in tsv.lines() {
        let c: Vec<&str> = l.split('\t').collect();
        if c.len() < 12 || c[0] != "5" {
            continue;
        }
        let n = |i: usize| c[i].parse::<i32>().unwrap_or(0);
        let text = c[11].trim();
        if text.is_empty() || c[10].parse::<f64>().unwrap_or(0.0) < 25.0 {
            continue;
        }
        let key = (n(2) as u32, n(3) as u32, n(4) as u32);
        let line = lines.iter().position(|k| *k == key).unwrap_or_else(|| {
            lines.push(key);
            lines.len() - 1
        });
        out.push((text.to_string(), Rect::new(n(6), n(7), n(8), n(9)), line as u32));
    }
    out
}

fn recognize(f: &Frame, region: Rect, band: Band, s: f64, langs: &str, first_line: u32) -> Result<Vec<OcrWord>> {
    let (px, w, h) = cut(&f.bgra, f.width as usize, f.height as usize, region, band.y0, band.y1, s);
    if w < 16 || h < 16 {
        return Ok(vec![]);
    }
    let mut child = Command::new("tesseract")
        // 11: text here and there, in no order — what a screen is
        .args(["stdin", "stdout", "-l", langs, "--psm", "11", "--dpi", "192", "tsv"])
        .env("OMP_THREAD_LIMIT", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("cannot start tesseract")?;
    let mut pic = format!("P5\n{w} {h}\n255\n").into_bytes();
    pic.extend(px.chunks_exact(4).map(|p| p[1]));
    let mut stdin = child.stdin.take().context("no pipe")?;
    let feed = std::thread::spawn(move || {
        let _ = stdin.write_all(&pic);
    });
    let o = child.wait_with_output()?;
    let _ = feed.join();
    if !o.status.success() {
        bail!("tesseract failed ({})", o.status);
    }
    let words = parse(&String::from_utf8_lossy(&o.stdout));
    let at = |v: i32| (v as f64 / s).round() as i32;
    let mut out: Vec<OcrWord> = words
        .into_iter()
        .map(|(text, b, line)| OcrWord {
            text,
            rect: Rect::new(region.x.max(0) + at(b.x), (region.y + band.y0).max(0) + at(b.y), at(b.w).max(1), at(b.h).max(1)),
            line: first_line + line,
        })
        .collect();
    // a whole line belongs to one band
    let mut keep: Vec<u32> = Vec::new();
    let mut ids: Vec<u32> = out.iter().map(|w| w.line).collect();
    ids.dedup();
    for id in ids {
        let of = || out.iter().filter(|w| w.line == id);
        let (Some(top), Some(bottom)) = (of().map(|w| w.rect.y).min(), of().map(|w| w.rect.y + w.rect.h).max()) else { continue };
        let mid = (top + bottom) / 2 - region.y;
        if mid >= band.own0 && mid < band.own1 {
            keep.push(id);
        }
    }
    out.retain(|w| keep.contains(&w.line));
    Ok(out)
}

pub fn ocr(frame: Frame, region: Rect, lang: &str) -> Result<Vec<OcrWord>> {
    let have = installed();
    if have.is_empty() {
        bail!("reading text from the picture needs Tesseract (package tesseract-ocr)");
    }
    let langs = languages(lang, have);
    let t0 = Instant::now();
    let cost = COST.load(Ordering::Relaxed) as f64 / 16.0;
    let s = enlarge(region.w, region.h, crate::x::scale(), 6000, cost);
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
    let parts = bands(region.h, (cores / 2).clamp(1, 4));
    let threads: Vec<_> = parts
        .iter()
        .copied()
        .enumerate()
        .map(|(i, band)| {
            let (f, langs) = (frame.clone(), langs.clone());
            std::thread::Builder::new().name("phase-ocr".into()).spawn(move || recognize(&f, region, band, s, &langs, i as u32 * 100_000))
        })
        .collect::<std::io::Result<_>>()?;
    let (mut out, mut failed) = (Vec::new(), None);
    for t in threads {
        match t.join() {
            Ok(Ok(v)) => out.extend(v),
            Ok(Err(e)) => failed = Some(e),
            Err(_) => failed = Some(anyhow::anyhow!("a reading thread panicked")),
        }
    }
    if let (true, Some(e)) = (out.is_empty(), failed) {
        return Err(e);
    }
    let mpx = (region.w as f64 * region.h as f64 * s * s / 1e6).max(0.05);
    let now = (t0.elapsed().as_millis() as f64 / mpx).min(4000.0);
    if mpx > 0.5 {
        COST.store(((if cost > 0.0 { cost * 0.6 + now * 0.4 } else { now }) * 16.0) as u32, Ordering::Relaxed);
    }
    log::debug!("ocr: {}x{} ×{s:.2} in {} bands, {} ms", region.w, region.h, parts.len(), t0.elapsed().as_millis());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table() {
        let t = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n\
                 4\t1\t1\t1\t1\t0\t10\t20\t200\t18\t-1\t\n\
                 5\t1\t1\t1\t1\t1\t10\t20\t60\t18\t96.1\tSave\n\
                 5\t1\t1\t1\t1\t2\t80\t20\t30\t18\t91\tas\n\
                 5\t1\t2\t1\t1\t1\t10\t90\t70\t18\t88\tCancel\n\
                 5\t1\t3\t1\t1\t1\t10\t120\t9\t9\t4\t~|\n";
        let w = parse(t);
        assert_eq!(w.iter().map(|w| (w.0.as_str(), w.2)).collect::<Vec<_>>(), [("Save", 0), ("as", 0), ("Cancel", 1)]);
        assert_eq!(w[1].1, Rect::new(80, 20, 30, 18));
        let have = ["eng".to_string(), "tur".to_string()];
        assert_eq!(languages("tr-TR", &have), "tur+eng");
        assert_eq!(languages("en-US", &have), "eng");
        assert_eq!(languages("de-DE", &have), "eng");
    }
}
