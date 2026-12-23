//! Screenshots the user asks for (v1.5): "ekran görüntüsü al", "bu pencerenin ekran görüntüsünü
//! al", the agent's `capture`.
//!
//! 1.4 pressed Win+PrtSc: the picture went to a folder without a word, phase's own bar was on it,
//! and nothing could be done with it afterwards. Now phase takes it itself — without its bar and
//! its cursor —, saves a PNG in Pictures › Screenshots, puts it on the clipboard and shows a small
//! preview from which it can be opened.

use crate::exec::BatchCtx;
use crate::frames::{downscale_bgra, encode_jpeg};
use crate::Engine;
use base64::Engine as _;
use phase_types::{Frame, Fx, Rect};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Area {
    Screen,
    /// the window in front
    Window,
    Part(Rect),
}

/// The piece `r` of a frame, as its own BGRA picture.
fn cut(f: &Frame, r: Rect) -> Option<(u32, u32, Vec<u8>)> {
    let r = f.local(r).intersect(&Rect::new(0, 0, f.width as i32, f.height as i32));
    if r.w < 4 || r.h < 4 {
        return None;
    }
    let (fw, x, w) = (f.width as usize * 4, r.x as usize * 4, r.w as usize * 4);
    let mut out = Vec::with_capacity(w * r.h as usize);
    for y in r.y as usize..(r.y + r.h) as usize {
        out.extend_from_slice(f.bgra.get(y * fw + x..y * fw + x + w)?);
    }
    Some((r.w as u32, r.h as u32, out))
}

fn write_png(path: &Path, w: u32, h: u32, bgra: &[u8]) -> anyhow::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut rgb = Vec::with_capacity(bgra.len() / 4 * 3);
    for p in bgra.chunks_exact(4) {
        rgb.extend_from_slice(&[p[2], p[1], p[0]]);
    }
    let mut enc = png::Encoder::new(std::io::BufWriter::new(std::fs::File::create(path)?), w, h);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    enc.write_header()?.write_image_data(&rgb)?;
    Ok(())
}

/// "Ekran görüntüsü 2026-12-22 01.32.05.png"
fn file_name(tr: bool, t: Option<(u32, u32, u32, u32, u32, u32, u32)>) -> String {
    let what = if tr { "Ekran görüntüsü" } else { "Screenshot" };
    match t {
        Some((y, mo, d, h, mi, s, _)) => format!("{what} {y:04}-{mo:02}-{d:02} {h:02}.{mi:02}.{s:02}.png"),
        None => format!("{what} {}.png", crate::util::now_secs_f64() as u64),
    }
}

impl Engine {
    fn shot_dir(&self) -> PathBuf {
        match self.backend.pictures_dir() {
            Some(p) => p.join("Screenshots"),
            None => self.data_dir.join("Screenshots"),
        }
    }

    /// Take it, save it, copy it, show it. The event `shot` (also returned) has what the UI needs.
    pub(crate) async fn take_shot(&self, area: Area) -> Result<Value, String> {
        let t0 = Instant::now();
        self.follow_front().await;
        let full = self.here();
        let b = self.backend.clone();
        let (rect, of) = match area {
            Area::Screen => (full, String::new()),
            Area::Part(r) => (r.intersect(&full), String::new()),
            Area::Window => {
                let w = self.uia.run(move || b.front()).await.ok().flatten();
                match w.filter(|w| !matches!(w.title.as_str(), "" | "Program Manager") && w.rect.w > 60 && w.rect.h > 40) {
                    Some(w) => (w.rect.intersect(&full), w.title),
                    None => (full, String::new()),
                }
            }
        };
        self.emit("shot_begin", json!({}));
        if self.ui_attached {
            // the shell takes the bar out of the picture, the compositor draws a frame without it
            tokio::time::sleep(Duration::from_millis(90)).await;
        }
        let b = self.eye.clone();
        let frame = self.screen.run(move || b.capture()).await;
        self.emit("shot_end", json!({"running": self.running()}));
        let frame = match frame {
            Ok(Ok(f)) => f,
            Ok(Err(e)) => return Err(format!("the screen cannot be captured: {e:#}")),
            Err(e) => return Err(format!("the screen cannot be captured: {e:#}")),
        };
        self.overlay.fx(Fx::Snap { rect });
        let tr = self.lang() == "tr";
        let path = {
            let (d, n) = (self.shot_dir(), file_name(tr, self.backend.local_time()));
            let p = d.join(&n);
            if p.exists() { d.join(n.replace(".png", &format!(" {}.png", crate::util::short_id()))) } else { p }
        };
        let copy = self.prefs.lock().shot_copy;
        let b = self.backend.clone();
        let p2 = path.clone();
        let r = tokio::task::spawn_blocking(move || -> anyhow::Result<(u32, u32, bool, Vec<u8>)> {
            let (w, h, px) = cut(&frame, rect).ok_or_else(|| anyhow::anyhow!("nothing of it is on the screen"))?;
            // the clipboard first: it is what people paste a moment later
            let copied = copy && b.clipboard_set_image(w, h, &px).map_err(|e| log::warn!("shot: {e:#}")).is_ok();
            write_png(&p2, w, h, &px)?;
            let (tw, th) = {
                let k = (300.0 / w as f64).min(170.0 / h as f64).min(1.0);
                (((w as f64 * k) as usize).max(1), ((h as f64 * k) as usize).max(1))
            };
            Ok((w, h, copied, encode_jpeg(&downscale_bgra(&px, w as usize, h as usize, tw, th), 82)))
        })
        .await;
        let (w, h, copied, thumb) = match r {
            Ok(Ok(v)) => v,
            Ok(Err(e)) => return Err(format!("{e:#}")),
            Err(e) => return Err(e.to_string()),
        };
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        log::info!("shot: {w}×{h} {} in {} ms (copied: {copied})", path.display(), t0.elapsed().as_millis());
        let id = {
            let mut l = self.shots.lock();
            l.push(path.clone());
            l.len()
        };
        let v = json!({
            "id": id, "name": name, "path": path.to_string_lossy(), "w": w, "h": h, "copied": copied, "of": of,
            "thumb": base64::engine::general_purpose::STANDARD.encode(thumb),
        });
        self.emit("shot", v.clone());
        Ok(v)
    }

    /// The preview's buttons: open the picture or its folder. Only pictures phase took itself.
    pub(crate) async fn shot_open(&self, id: usize, folder: bool) -> bool {
        let Some(p) = id.checked_sub(1).and_then(|i| self.shots.lock().get(i).cloned()) else { return false };
        let target = if folder { p.parent().map(Path::to_path_buf).unwrap_or(p) } else { p };
        let b = self.backend.clone();
        matches!(self.uia.run(move || b.shell_open(&target.to_string_lossy())).await, Ok(Ok(())))
    }

    /// v1.6: "ekran görüntülerini göster" (the folder), "son ekran görüntüsünü aç".
    pub(crate) async fn shots_show(&self, folder: bool) -> bool {
        let dir = self.shot_dir();
        let last = self.shots.lock().last().cloned().filter(|p| p.exists());
        let target = if folder {
            Some(last.and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or(dir)).filter(|d| d.is_dir())
        } else {
            // none taken in this session: the newest picture in the folder
            last.or_else(|| {
                std::fs::read_dir(&dir)
                    .ok()?
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("png") || x.eq_ignore_ascii_case("jpg")))
                    .max_by_key(|p| p.metadata().and_then(|m| m.modified()).ok())
            })
        };
        let Some(t) = target else { return false };
        let b = self.backend.clone();
        matches!(self.uia.run(move || b.shell_open(&t.to_string_lossy())).await, Ok(Ok(())))
    }

    /// `{"type":"capture","of":"screen|window"}`, or an element (`id`, `text`) or x,y,w,h.
    pub(crate) async fn capture_action(&self, a: &Value, ctx: &BatchCtx) -> Value {
        let has = |k: &str| a.get(k).is_some_and(|v| !v.is_null());
        let area = if has("id") || has("x") {
            match self.note_target(a).await {
                Some(r) => Area::Part(r),
                None => return json!({"status": "error", "error": "capture: no such element; use an id of the latest view, x,y,w,h, or of:\"screen\"|\"window\""}),
            }
        } else if let Some(t) = a.get("text").and_then(|v| v.as_str()).filter(|t| !t.trim().is_empty()) {
            match self.locate(t, ctx).await {
                Ok(e) => Area::Part(Rect::new(e.bbox.0 - 8, e.bbox.1 - 8, e.bbox.2 - e.bbox.0 + 16, e.bbox.3 - e.bbox.1 + 16)),
                Err(e) => return json!({"status": "error", "error": e}),
            }
        } else if a.get("of").and_then(|v| v.as_str()).is_some_and(|o| o.eq_ignore_ascii_case("window")) {
            Area::Window
        } else {
            Area::Screen
        };
        match self.take_shot(area).await {
            Ok(v) => json!({"status": "ok", "type": "capture", "saved": v["path"], "copied": v["copied"]}),
            Err(e) => json!({"status": "error", "error": e}),
        }
    }
}

/// phase 1: the agent's own magnifying glass (`look`).
impl Engine {
    /// A part of the screen in full resolution (twice as large when it is small). (picture, what
    /// it shows in view pixels) or why not.
    pub(crate) async fn look_at(&self, a: &Value, ctx: &BatchCtx) -> Result<(Vec<u8>, String), String> {
        let sized = a.get("w").and_then(|v| v.as_f64()).is_some_and(|w| w > 0.0);
        let has = |k: &str| a.get(k).is_some_and(|v| !v.is_null());
        let r = if has("id") || has("x") {
            self.note_target(a).await.ok_or("look: no such element; use an id of the latest view or x,y,w,h")?
        } else if let Some(t) = a.get("text").and_then(|v| v.as_str()).filter(|t| !t.trim().is_empty()) {
            let e = self.locate(t, ctx).await?;
            Rect::new(e.bbox.0, e.bbox.1, e.bbox.2 - e.bbox.0, e.bbox.3 - e.bbox.1)
        } else {
            return Err("look needs id, text or x,y,w,h: which part?".into());
        };
        let on = self.eye.all().into_iter().map(|m| m.rect).find(|m| m.contains(r.x + r.w / 2, r.y + r.h / 2)).unwrap_or_else(|| self.here());
        // a bare point or a small thing: with what is around it
        let (w, h) = if sized { (r.w.max(80), r.h.max(60)) } else { ((r.w + 60).max(480), (r.h + 60).max(300)) };
        let (w, h) = (w.min(on.w), h.min(on.h));
        let r = Rect::new((r.x + r.w / 2 - w / 2).clamp(on.x, on.x + on.w - w), (r.y + r.h / 2 - h / 2).clamp(on.y, on.y + on.h - h), w, h);
        let b = self.eye.clone();
        let f = self.screen.run(move || b.capture_of(on)).await.map_err(|e| e.to_string())?.map_err(|e| format!("{e:#}"))?;
        let (w, h, px) = cut(&f, r).ok_or("look: that is outside of the screen")?;
        let grow = if w <= 700 && h <= 500 { 2 } else { 1 };
        let (tw, th) = ((w * grow) as usize, (h * grow) as usize);
        let mut rgb = crate::frames::Rgb { w: tw, h: th, px: Vec::with_capacity(tw * th * 3) };
        for y in 0..th {
            for x in 0..tw {
                let i = ((y / grow as usize) * w as usize + x / grow as usize) * 4;
                rgb.px.extend_from_slice(&[px[i + 2], px[i + 1], px[i]]);
            }
        }
        let ((x1, y1), (x2, y2)) = (self.to_view((r.x, r.y), ctx), self.to_view((r.x + r.w, r.y + r.h), ctx));
        let note = format!("{tw}×{th} px picture of the view's x {x1:.0}–{x2:.0}, y {y1:.0}–{y2:.0} (to click something in it, convert back to the view's x,y, or use an id)");
        Ok((crate::frames::encode_jpeg(&rgb, 88), note))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn a_piece_is_cut_and_written() {
        let (w, h) = (40u32, 30u32);
        let mut px = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                px[i] = x as u8; // blue
                px[i + 2] = y as u8; // red
            }
        }
        let f = Frame { at: (0, 0), width: w, height: h, bgra: Arc::new(px), capture_ms: 0 };
        let (cw, ch, c) = cut(&f, Rect::new(30, 20, 50, 50)).unwrap(); // over the edge: clipped
        assert_eq!((cw, ch), (10, 10));
        assert_eq!((c[0], c[2]), (30, 20));
        assert!(cut(&f, Rect::new(60, 60, 10, 10)).is_none());
        let d = std::env::temp_dir().join(format!("phase-shot-{}", std::process::id()));
        let p = d.join("a").join("b.png");
        write_png(&p, cw, ch, &c).unwrap();
        let mut r = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&p).unwrap())).read_info().unwrap();
        let mut buf = vec![0; r.output_buffer_size().unwrap()];
        let i = r.next_frame(&mut buf).unwrap();
        assert_eq!((i.width, i.height, i.color_type), (10, 10, png::ColorType::Rgb));
        assert_eq!(&buf[..3], &[20, 0, 30]);
        let _ = std::fs::remove_dir_all(d);
        assert_eq!(file_name(true, Some((2026, 12, 22, 1, 5, 9, 2))), "Ekran görüntüsü 2026-12-22 01.05.09.png");
    }
}
