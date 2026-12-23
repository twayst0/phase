//! Answers and drawings on the screen (v0.6.6): the `answer` and `draw` MCP tools.
//!
//! "Bir soru sordum, ekranda cevap olarak çok güzel bir metin yerinde yazsın … şurayı göster
//! dediğimde gidip yuvarlağa alabilsin". The answer runs over the lower part of the screen like the
//! words of a song while it is read aloud (phase 1; before, it was a card), drawings are pen-like
//! circles / boxes / arrows / underlines that stay a few seconds. Both are click-through overlay
//! windows hidden from screen capture, so the agent never sees them in its own screenshots.

use crate::Engine;
use phase_types::{Fx, NoteShape, Rect};
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use std::time::Duration;

/// Longer answers are cut at the end of a sentence (about a minute and a half of speech).
const MAX_SAID: usize = 1400;

/// Is this part of the screen dark (light letters are easier to read there)?
pub(crate) fn is_dark(f: &phase_types::Frame, r: Rect) -> bool {
    let r = f.local(r);
    let (w, h) = (f.width as i32, f.height as i32);
    let (mut sum, mut n) = (0u64, 0u64);
    for y in (r.y.max(0)..(r.y + r.h).min(h)).step_by(7) {
        for x in (r.x.max(0)..(r.x + r.w).min(w)).step_by(11) {
            let i = ((y * w + x) * 4) as usize;
            if let Some(p) = f.bgra.get(i..i + 3) {
                sum += (p[0] as u64 * 29 + p[1] as u64 * 150 + p[2] as u64 * 77) >> 8;
                n += 1;
            }
        }
    }
    n == 0 || sum / n < 138
}

fn text(t: impl Into<String>) -> Value {
    json!({"type": "text", "text": t.into()})
}

/// The first sentence (≤ 140 chars) — the run's one-line summary.
fn first_sentence(t: &str) -> String {
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    let cut = t.char_indices().find(|(i, c)| matches!(c, '.' | '!' | '?') && *i > 12).map(|(i, _)| i + 1).unwrap_or(t.len());
    t[..cut].chars().take(140).collect()
}

impl Engine {
    /// Screen rect from `id` or x,y(,w,h) in the latest view's coordinates.
    pub(crate) async fn note_target(&self, a: &Value) -> Option<Rect> {
        let id = a.get("id").and_then(|v| v.as_i64()).filter(|i| *i >= 0);
        if id.is_some() && self.last_obs.lock().is_none() {
            self.observe("text", None, false, false).await;
        }
        let obs = self.last_obs.lock().clone();
        if let Some(id) = id {
            let el = obs.as_ref().and_then(|o| o.snap.by_id(id).cloned())?;
            let (x1, y1, x2, y2) = el.bbox;
            return Some(Rect::new(x1, y1, (x2 - x1).max(4), (y2 - y1).max(4)));
        }
        // v1.4: by the words it is around — the agent's x,y for a drawing were guesses
        if (a.get("shape").is_some() || a["type"] == "draw") && a.get("x").is_none_or(|v| v.is_null()) {
            let words = a.get("text").or_else(|| a.get("on")).and_then(|v| v.as_str()).map(str::trim).filter(|t| !t.is_empty())?;
            let ctx = crate::exec::BatchCtx::new(obs.clone());
            let (x1, y1, x2, y2) = self.locate(words, &ctx).await.ok()?.bbox;
            return Some(Rect::new(x1, y1, (x2 - x1).max(4), (y2 - y1).max(4)));
        }
        let x = a.get("x")?.as_f64()?;
        let y = a.get("y")?.as_f64()?;
        let space = obs.as_ref().map(|o| o.space).unwrap_or_else(|| self.default_space());
        let (sx, sy) = space.to_screen(x, y);
        let w = a.get("w").and_then(|v| v.as_f64()).filter(|v| *v > 0.0);
        let h = a.get("h").and_then(|v| v.as_f64()).filter(|v| *v > 0.0);
        match (w, h) {
            (Some(w), Some(h)) => {
                let (ex, ey) = space.to_screen(x + w, y + h);
                Some(Rect::new(sx, sy, (ex - sx).max(4), (ey - sy).max(4)))
            }
            _ => {
                let r = (26.0 * self.eye.here().scale) as i32;
                Some(Rect::new(sx - r, sy - r * 2 / 3, 2 * r, r * 4 / 3))
            }
        }
    }

    /// End the connector run after this tool when asked to (`done`), like an `act` … `done` batch.
    fn maybe_finish(&self, args: &Value, default_done: bool, summary: String) {
        let done = args.get("done").and_then(|v| v.as_bool()).unwrap_or(default_done);
        if !done || !self.external_run.load(Ordering::SeqCst) {
            return;
        }
        if let Some(h) = self.cli.lock().clone() {
            log::info!("notes: done → ending the run");
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(120)).await;
                h.finish(summary).await;
            });
        }
    }

    /// Put an answer on the screen as running words (or only tell the UI when `agent.answers` is
    /// off); the UI says it aloud, [`Engine::voice_event`] tells how far the voice is.
    pub(crate) async fn show_answer(&self, body: &str, near: Option<Rect>) -> bool {
        let say = crate::spoken::cut(&crate::spoken::plain(body), MAX_SAID);
        if say.is_empty() {
            return false;
        }
        self.emit("answer", json!({"text": body, "say": say}));
        let stay = (1700 + 14 * say.chars().count() as u64).min(6500) as u32;
        self.show_words(&say, near, stay).await
    }

    /// Text in the lower middle of the screen, like the words of a song.
    pub(crate) async fn show_words(&self, say: &str, near: Option<Rect>, stay: u32) -> bool {
        let voice = {
            let p = self.prefs.lock();
            if !p.answers {
                return false;
            }
            p.speak != "off" && self.ui_attached
        };
        let scale = self.eye.here().scale.max(0.5);
        let work = self.quick_work();
        let (w, h) = (((980.0 * scale) as i32).min(work.w * 7 / 10), (172.0 * scale) as i32);
        let at = |y: i32| Rect::new(work.x + (work.w - w) / 2, y, w, h);
        let hits = |a: &Rect, b: &Rect| a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
        let low = work.y + work.h - h - (38.0 * scale) as i32;
        let mut rect = at(low);
        // phase's own bar stands there: right above it
        let hwnd = self.ui_hwnd.load(Ordering::SeqCst);
        if let Some(bar) = (hwnd != 0).then(|| self.backend.visible_rect(hwnd)).flatten().filter(|r| r.w > 0 && r.h > 0) {
            if hits(&rect, &bar) {
                rect = at((bar.y - h - (6.0 * scale) as i32).max(work.y + work.h / 3));
            }
        }
        // what it is about must stay visible
        if near.is_some_and(|n| hits(&rect, &n)) {
            rect = at(work.y + work.h / 7);
        }
        let b = self.eye.clone();
        let light = match self.screen.run(move || b.capture()).await {
            Ok(Ok(f)) => is_dark(&f, rect),
            _ => true,
        };
        self.overlay.fx(Fx::Lyric { rect, text: say.to_string(), light, voice, stay });
        true
    }

    /// What the voice that reads the answer tells: {state: start | word | end | error, at}.
    pub fn voice_event(&self, v: &Value) {
        match v.get("state").and_then(|s| s.as_str()).unwrap_or("") {
            "start" => self.overlay.fx(Fx::LyricAt { at: 0 }),
            "word" => {
                if let Some(at) = v.get("at").and_then(|a| a.as_u64()) {
                    self.overlay.fx(Fx::LyricAt { at: at.min(100_000) as u32 });
                }
            }
            "end" | "quiet" => self.overlay.fx(Fx::LyricEnd),
            _ => {}
        }
    }

    pub(crate) async fn tool_answer(&self, args: &Value) -> Vec<Value> {
        let body = args.get("text").or_else(|| args.get("answer")).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
        if body.is_empty() {
            return vec![text("Give `text`: the answer to show.")];
        }
        let near = if args.get("id").is_some() || args.get("x").is_some() { self.note_target(args).await } else { None };
        let shown = self.show_answer(&body, near).await;
        self.maybe_finish(args, true, first_sentence(&body));
        vec![text(if shown { "On the screen; it is being read to the user." } else { "Told to the user (on-screen answers are off)." })]
    }

    pub(crate) async fn tool_draw(&self, args: &Value) -> Vec<Value> {
        let mut shapes: Vec<Value> = args.get("shapes").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        if shapes.is_empty() && (args.get("id").is_some() || args.get("x").is_some()) {
            shapes.push(args.clone()); // a single shape given flat
        }
        if shapes.is_empty() {
            return vec![text("Give `shapes`: [{\"shape\":\"circle\",\"id\":12,\"label\":\"here\"}].")];
        }
        if args.get("clear").and_then(|v| v.as_bool()).unwrap_or(true) {
            self.overlay.fx(Fx::ClearNotes);
        }
        let ms = args.get("ms").and_then(|v| v.as_i64()).filter(|m| *m > 0).unwrap_or(7000).clamp(1000, 120_000) as u32;
        let mut drawn = 0;
        let mut missed = Vec::new();
        for (i, sh) in shapes.iter().take(4).enumerate() {
            let Some(rect) = self.note_target(sh).await else {
                missed.push(i);
                continue;
            };
            let shape = NoteShape::parse(sh.get("shape").or_else(|| sh.get("type")).and_then(|v| v.as_str()).unwrap_or("circle"));
            let label: String = sh.get("label").and_then(|v| v.as_str()).unwrap_or("").chars().take(40).collect();
            if drawn > 0 {
                tokio::time::sleep(Duration::from_millis(140)).await;
            }
            self.overlay.fx(Fx::Note { shape, rect, label, ms });
            drawn += 1;
        }
        self.emit("draw", json!({"count": drawn}));
        self.maybe_finish(args, false, self.m("Shown on screen.", "Ekranda gösterildi."));
        let mut out = format!("Drew {drawn} shape(s); they stay {} s.", ms / 1000);
        if !missed.is_empty() {
            out += &format!(" Skipped {missed:?}: give an `id` from the latest view or x,y.");
        }
        vec![text(out)]
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn summary_sentence() {
        assert_eq!(super::first_sentence("İstanbul'un nüfusu yaklaşık 15,7 milyondur. 2025 verisi."), "İstanbul'un nüfusu yaklaşık 15,7 milyondur.");
        assert_eq!(super::first_sentence("Evet."), "Evet.");
    }
}
