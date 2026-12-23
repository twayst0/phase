//! What an agent is told about the screen (v1.0).
//!
//! The element list comes from UI Automation. Some apps show it little or nothing: web pages in
//! Opera GX (the user's Instagram had only the taskbar in the list), games, Blender. Then the
//! front window's text is read by OCR and listed with coordinates, so the agent can click
//! "Mesajlar" without spending a turn on a screenshot. Icons without text still need the
//! picture: agent tasks name a screenshot file the agent can open.

use crate::aim::small_front;
use crate::elements::CoordSpace;
use crate::frames::Fingerprint;
use crate::observe::Observation;
use crate::Engine;
use phase_types::Rect;
use serde_json::json;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Fewer elements than this inside the front window = "UI Automation sees little of it".
const SPARSE: usize = 12;
const MAX_LINES: usize = 70;
/// … and of what is around a small front window.
const MAX_REST: usize = 45;

/// v1.6: the screen as it was read while the user was speaking.
pub(crate) struct Prep {
    pub at: Instant,
    pub text: String,
    /// the observation its element ids belong to
    pub seq: u64,
    pub fp: Option<Fingerprint>,
}

/// Blocks (8×8 px) that may differ in "the same screen": a clock, a caret.
const SAME_BLOCKS: usize = 40;

static SHOT_SEQ: AtomicU64 = AtomicU64::new(0);

/// One line of words: its number, text, box, how many words.
type Line = (u32, String, (i32, i32, i32, i32), usize);

/// Words → lines (the OCR numbers its lines).
fn lines_of(words: &[(String, (i32, i32, i32, i32), u32)]) -> Vec<Line> {
    let mut lines: Vec<Line> = Vec::new();
    for (t, bb, line) in words {
        match lines.last_mut().filter(|l| l.0 == *line) {
            Some(l) => {
                l.1.push(' ');
                l.1.push_str(t);
                l.2 = (l.2 .0.min(bb.0), l.2 .1.min(bb.1), l.2 .2.max(bb.2), l.2 .3.max(bb.3));
                l.3 += 1;
            }
            None => lines.push((*line, t.clone(), *bb, 1)),
        }
    }
    lines
}

/// `“Mesajlar” @(84,312)` per line, in the view's coordinates.
fn show_lines(lines: &[Line], sp: &CoordSpace, max: usize) -> Vec<String> {
    let ix = |x: i32| sp.view((x, sp.oy)).0 as i64;
    let iy = |y: i32| sp.view((sp.ox, y)).1 as i64;
    let mut out = Vec::new();
    for (_, t, bb, n) in lines {
        let t = t.trim();
        if t.chars().count() < 2 {
            continue;
        }
        let short: String = t.chars().take(60).collect();
        let more = if t.chars().count() > 60 { "…" } else { "" };
        let cy = iy((bb.1 + bb.3) / 2);
        if *n <= 4 {
            out.push(format!("“{short}{more}” @({},{cy})", ix((bb.0 + bb.2) / 2)));
        } else {
            out.push(format!("“{short}{more}” @({}–{},{cy})", ix(bb.0), ix(bb.2)));
        }
        if out.len() >= max {
            break;
        }
    }
    out
}

impl Engine {
    /// The front window's text by OCR, when its element list is thin, and (v1.5) the words around
    /// a small front window — the desktop's icons, the windows behind; None when there is neither.
    pub(crate) async fn ocr_brief(&self, obs: &Observation) -> Option<String> {
        let front = obs.in_front()?;
        let r = front.rect;
        let work = self.quick_work();
        let region = Self::front_rect(obs, work);
        let small = small_front(region, work);
        let inside = obs
            .snap
            .elements
            .iter()
            // icons found in the picture are not UI Automation's work: 1.2 counted them, took the
            // window for readable and dropped its text (Instagram in Opera came without words)
            .filter(|e| {
                let (cx, cy) = e.center();
                e.role != "icon" && r.contains(cx, cy)
            })
            .count();
        let thin = inside < SPARSE && r.w >= 200 && r.h >= 150;
        if !thin && !small {
            return None;
        }
        let words = self.ocr_words(if small { work } else { region }).await;
        if words.is_empty() {
            return None;
        }
        let (mine, rest): (Vec<_>, Vec<_>) = words.into_iter().partition(|(_, b, _)| region.contains((b.0 + b.2) / 2, (b.1 + b.3) / 2));
        let mut parts = Vec::new();
        if thin {
            let out = show_lines(&lines_of(&mine), &obs.space, MAX_LINES);
            if !out.is_empty() {
                parts.push(format!(
                    "{}\n{}",
                    self.os().text("Text on screen (OCR of the front window, which UI Automation cannot see into — click by the words, {\"type\":\"click\",\"text\":\"…\"}; its icons are the `icon` elements above, numbered on the screenshot):"),
                    out.join("\n")
                ));
            }
        }
        if small {
            let out = show_lines(&lines_of(&rest), &obs.space, MAX_REST);
            if !out.is_empty() {
                parts.push(format!(
                    "Elsewhere on the screen, around the front window “{}” (the desktop's icons, windows behind it; OCR — click by the words):\n{}",
                    front.title.chars().take(50).collect::<String>(),
                    out.join("\n")
                ));
            }
        }
        (!parts.is_empty()).then(|| parts.join("\n"))
    }

    /// The screen at the start of an agent task: elements (+ OCR text when thin) and, when
    /// `with_file`, a screenshot file the agent can open (Antigravity's `read_file`).
    pub(crate) async fn task_brief(&self, with_file: bool) -> String {
        let obs = self.observe(if with_file { "hybrid" } else { "text" }, Some(70), false, false).await;
        let mut t: String = obs.text_part("").chars().take(6000).collect();
        if t.trim().is_empty() {
            return String::new();
        }
        if let Some(o) = self.ocr_brief(&obs).await {
            t.push_str("\n");
            t.push_str(&o);
        }
        if with_file {
            if let Some(path) = self.save_shot(&obs) {
                t.push_str(&format!(
                    "\nScreenshot of this moment, element and icon ids drawn on it (open it with read_file only when the lists do not tell you enough — e.g. which icon is which): {path}"
                ));
            }
        }
        self.watch_motion();
        t
    }

    /// Blocks of the picture that differ between two moments, inside `region` (screen px; None =
    /// everywhere) — without phase's own bar and what moves by itself (v1.6).
    pub(crate) fn changed_in(&self, a: &Fingerprint, b: &Fingerprint, region: Option<Rect>) -> usize {
        if !a.like(b) || a.w == 0 || a.h == 0 {
            return usize::MAX;
        }
        // the monitor both pictures are of
        let on = self.eye.all().into_iter().map(|m| m.rect).find(|r| (r.x, r.y) == a.at).unwrap_or_else(|| self.here());
        let hwnd = self.ui_hwnd.load(Ordering::SeqCst);
        let bar = if hwnd != 0 { self.backend.visible_rect(hwnd) } else { None }.map(|r| Rect::new(r.x - 14, r.y - 14, r.w + 28, r.h + 28));
        let motion = self.known_motion().filter(|m| m.of(a));
        a.data
            .iter()
            .zip(&b.data)
            .enumerate()
            .filter(|(i, (x, y))| {
                if x.abs_diff(**y) <= 10 || motion.as_ref().is_some_and(|m| m.area[*i]) {
                    return false;
                }
                let (px, py) = (on.x + ((i % a.w) as i32 * 2 + 1) * on.w / (2 * a.w as i32), on.y + ((i / a.w) as i32 * 2 + 1) * on.h / (2 * a.h as i32));
                region.is_none_or(|r| r.contains(px, py)) && !bar.is_some_and(|r| r.contains(px, py))
            })
            .count()
    }

    /// v1.6: the user has begun to speak: the screen is read now, so that it is there when the
    /// sentence is.
    pub(crate) fn prepare(&self) {
        if self.running() || self.prepping.swap(true, Ordering::SeqCst) {
            return;
        }
        let e = self.arc();
        self.spawn(async move {
            let fresh = e.prep.lock().as_ref().is_some_and(|p| p.at.elapsed() < Duration::from_millis(1500));
            if !fresh {
                // without phase's bar in the picture
                e.emit("shot_begin", json!({}));
                if e.ui_attached {
                    tokio::time::sleep(Duration::from_millis(60)).await;
                }
                if !e.running() {
                    let t0 = Instant::now();
                    let text = e.task_brief(true).await;
                    let (seq, fp) = e.last_obs.lock().as_ref().map(|o| (o.seq, o.fp.clone())).unwrap_or_default();
                    log::info!("prepare: the screen was read in {} ms while the user is speaking", t0.elapsed().as_millis());
                    *e.prep.lock() = Some(Prep { at: Instant::now(), text, seq, fp });
                }
                e.emit("shot_end", json!({"running": e.running()}));
            }
            e.prepping.store(false, Ordering::SeqCst);
        });
    }

    /// The screen for a task that begins now: what [`prepare`] read, when it still looks like that.
    pub(crate) async fn brief_now(&self, with_file: bool) -> String {
        let t0 = Instant::now();
        while self.prepping.load(Ordering::SeqCst) && t0.elapsed() < Duration::from_millis(900) {
            tokio::time::sleep(Duration::from_millis(8)).await;
        }
        let p = self.prep.lock().take();
        if let Some(p) = p.filter(|p| with_file && !p.text.is_empty() && p.at.elapsed() < Duration::from_secs(25)) {
            let ids = self.last_obs.lock().as_ref().is_some_and(|o| o.seq == p.seq);
            if let (true, Some(old), Some(now)) = (ids, p.fp.as_ref(), self.capture_fp().await) {
                let n = self.changed_in(old, &now, None);
                if n <= SAME_BLOCKS {
                    log::info!("brief: read ahead {} ms ago, still the same screen ({n} blocks)", p.at.elapsed().as_millis());
                    return p.text;
                }
                log::info!("brief: the screen has changed since it was read ({n} blocks)");
            }
        }
        let t = self.task_brief(with_file).await;
        log::info!("brief: {} chars in {} ms", t.chars().count(), t0.elapsed().as_millis());
        t
    }

    /// The view's picture as a file the agent can open; its path.
    pub(crate) fn save_shot(&self, obs: &Observation) -> Option<String> {
        self.save_picture(obs.image.as_ref()?)
    }

    pub(crate) fn save_picture(&self, img: &[u8]) -> Option<String> {
        let path = shot_path()?;
        std::fs::create_dir_all(path.parent()?).ok()?;
        std::fs::write(&path, img).ok()?;
        Some(path.to_string_lossy().into_owned())
    }
}

/// `%LOCALAPPDATA%\phase\shots\screen-N.jpg` (six, reused in turn).
fn shot_path() -> Option<PathBuf> {
    let n = SHOT_SEQ.fetch_add(1, Ordering::SeqCst) % 6;
    crate::connectors::cli::shots_dir().map(|d| d.join(format!("screen-{n}.jpg")))
}
