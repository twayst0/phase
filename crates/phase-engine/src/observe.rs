//! Observation: screenshot + UI elements, produced in parallel (port of phase/core/observer.py).
//!
//! Capture (screen worker) and the UI Automation read (UIA worker) run at the same time; then
//! scaling + Set-of-Marks + JPEG. If nothing changed since the last observation, no image is sent.

use crate::elements::{format_snapshot, CoordSpace, El, Snap};
use crate::frames::{changed_blocks, downscale_bgra, downscale_rgb, draw_som, encode_jpeg, fingerprint, Fingerprint};
use crate::{tune, Engine};
use phase_types::Rect;
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

#[derive(Debug, Clone)]
pub struct Observation {
    pub text: String,
    pub image: Option<Vec<u8>>,
    pub image_size: (u32, u32),
    pub snap: Snap,
    pub space: CoordSpace,
    pub fp: Option<Fingerprint>,
    pub unchanged: bool,
    pub timings: Value,
    pub seq: u64,
    pub thumb: Option<Vec<u8>>,
    /// when the elements were read (v1.3: older ids are checked before a click)
    pub at: Instant,
    /// v1.5: the picture itself: what a point stood for is looked for in the picture of the
    /// moment before the click
    pub frame: Option<phase_types::Frame>,
}

impl Observation {
    /// The text part exactly as the v0.3 MCP server returned it.
    pub fn text_part(&self, header: &str) -> String {
        let h = if header.is_empty() { String::new() } else { format!("{header}\n") };
        if self.unchanged {
            format!("{h}(Screen unchanged since the last view.)\n{}", self.text)
        } else {
            format!("{h}{}", self.text)
        }
    }
}

impl Observation {
    /// The window in front in this picture: the active one, or on another monitor than the active
    /// one's the topmost there.
    pub fn in_front(&self) -> Option<&phase_types::WindowInfo> {
        crate::screens::in_front(&self.snap.windows, self.space.monitor())
    }
}

impl Engine {
    pub(crate) fn default_space(&self) -> CoordSpace {
        CoordSpace::for_monitor(self.here(), tune::MAX_IMAGE_WIDTH)
    }

    /// Several monitors: look at the one the front window is on.
    pub(crate) async fn follow_front(&self) {
        if self.eye.all().len() > 1 {
            let e = self.eye.clone();
            let _ = tokio::task::spawn_blocking(move || e.follow()).await;
        }
    }

    /// Capture + fingerprint on the screen worker (None if capture failed).
    pub(crate) async fn capture_fp(&self) -> Option<Fingerprint> {
        let b = self.eye.clone();
        self.screen.run(move || b.capture().ok().map(|f| fingerprint(&f))).await.ok().flatten()
    }

    pub(crate) async fn observe(&self, mode: &str, max_elements: Option<usize>, allow_unchanged: bool, thumb: bool) -> Arc<Observation> {
        let mode = match mode {
            "vision" | "text" => mode.to_string(),
            _ => "hybrid".to_string(),
        };
        let max_elements = max_elements.filter(|m| *m > 0).unwrap_or(tune::MAX_ELEMENTS);
        let t0 = Instant::now();
        self.follow_front().await;

        let b1 = self.eye.clone();
        let cap = self.screen.run(move || {
            let t = Instant::now();
            let r = b1.capture().map(|f| {
                let fp = fingerprint(&f);
                (f, fp)
            });
            (r, t.elapsed().as_secs_f64() * 1000.0)
        });
        let b2 = self.eye.clone();
        let n = if mode == "vision" { 0 } else { max_elements };
        let snapf = self.uia.run(move || b2.snapshot(n));
        let (cap, snap) = tokio::join!(cap, snapf);
        let t_both = t0.elapsed().as_secs_f64() * 1000.0;

        // the picture's own monitor, should another window have come to the front meanwhile
        let here = match &cap {
            Ok((Ok((f, _)), _)) => Rect::new(f.at.0, f.at.1, f.width as i32, f.height as i32),
            _ => self.here(),
        };
        let space = CoordSpace::for_monitor(here, tune::MAX_IMAGE_WIDTH);
        let mut snap: Snap = match snap {
            Ok(Ok(s)) => {
                let mut sn = Snap::from_platform(&s, here, n);
                // phase-win degrades to "windows + no elements" when UI Automation fails
                if n > 0 && s.elements.is_empty() {
                    sn.error = self.os().text("UI Automation returned no elements; target by x,y");
                }
                sn
            }
            Ok(Err(e)) => Snap { error: format!("{e:#}"), ..Default::default() },
            Err(e) => Snap { error: format!("{e:#}"), ..Default::default() },
        };
        let (frame, fp, capture_ms, cap_err) = match cap {
            Ok((Ok((f, fp)), ms)) => (Some(f), Some(fp), ms, String::new()),
            Ok((Err(e), ms)) => (None, None, ms, format!("{e:#}")),
            Err(e) => (None, None, 0.0, format!("{e:#}")),
        };

        let kept = frame.clone();
        let mut image = None;
        let mut th = None;
        let t_img0 = Instant::now();
        if let Some(f) = frame {
            if mode != "text" || thumb {
                let som = tune::SOM && mode == "hybrid";
                let els = if som { snap.elements.clone() } else { vec![] };
                // v1.2: a window UI Automation shows little of (a web page, a game): its icons
                // get ids too, drawn on the screenshot with the rest
                let blind = if som { blind_front(&snap, here) } else { None };
                let mode2 = mode.clone();
                let r = self
                    .screen
                    .run(move || {
                        let mut icons = Vec::new();
                        let mut els = els;
                        if let Some(region) = blind {
                            // (it knows the pixels of the picture only)
                            let (ox, oy) = f.at;
                            let known: Vec<_> = els.iter().map(|e| (e.bbox.0 - ox, e.bbox.1 - oy, e.bbox.2 - ox, e.bbox.3 - oy)).collect();
                            let region = (region.0 - ox, region.1 - oy, region.2 - ox, region.3 - oy);
                            let next = els.iter().map(|e| e.id).max().unwrap_or(0) + 1;
                            for (i, bb) in crate::icons::find_icons(&f.bgra, f.width as usize, f.height as usize, region, &known).into_iter().enumerate() {
                                icons.push(El { id: next + i as u32, role: "icon".into(), bbox: (bb.0 + ox, bb.1 + oy, bb.2 + ox, bb.3 + oy), enabled: true, ..Default::default() });
                            }
                            els.extend(icons.iter().cloned());
                        }
                        let mut img = downscale_bgra(&f.bgra, f.width as usize, f.height as usize, space.iw as usize, space.ih as usize);
                        let t = if thumb { Some(encode_jpeg(&downscale_rgb(&img, tune::THUMB_WIDTH), tune::THUMB_QUALITY)) } else { None };
                        if !els.is_empty() {
                            draw_som(&mut img, &els, &space);
                        }
                        let j = if mode2 != "text" { Some(encode_jpeg(&img, tune::JPEG_QUALITY)) } else { None };
                        (j, t, icons)
                    })
                    .await;
                if let Ok((j, t, icons)) = r {
                    image = j.filter(|v| !v.is_empty());
                    th = t.filter(|v| !v.is_empty());
                    if !icons.is_empty() {
                        log::debug!("observe: {} icons found in a window UI Automation cannot see into", icons.len());
                        snap.elements.extend(icons);
                    }
                }
            }
        }
        let image_ms = t_img0.elapsed().as_secs_f64() * 1000.0;

        let mut text = if mode == "vision" {
            let s = Snap {
                active_window: snap.active_window.clone(),
                active_process: snap.active_process.clone(),
                windows: snap.windows.clone(),
                focused: snap.focused.clone(),
                ..Default::default()
            };
            format_snapshot(&s, &space, true) + &format!("\n(Screenshot {}x{}; {}.)", space.iw, space.ih, space.describe())
        } else {
            format_snapshot(&snap, &space, true)
        };
        let monitors = self.monitors_line(&snap.windows);
        if !monitors.is_empty() {
            text = format!("{monitors}\n{text}");
        }
        if !cap_err.is_empty() && mode != "text" {
            text += &format!("\n(Screenshot unavailable: {cap_err})");
        }

        let mut unchanged = false;
        if allow_unchanged {
            if let Some(last) = self.last_obs.lock().as_ref() {
                if last.fp.is_some()
                    && last.text == text
                    && last.image_size == (space.iw as u32, space.ih as u32)
                    && changed_blocks(fp.as_ref(), last.fp.as_ref(), 10) < tune::DIFF_MIN_BLOCKS
                {
                    unchanged = true;
                }
            }
        }
        let seq = self.obs_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let total = t0.elapsed().as_secs_f64() * 1000.0;
        let r1 = |v: f64| (v * 10.0).round() / 10.0;
        let obs = Arc::new(Observation {
            at: t0,
            frame: kept,
            timings: json!({
                "capture_ms": r1(capture_ms),
                "uia_ms": r1(snap.ms),
                "uia_wait_ms": r1(t_both),
                "image_ms": r1(image_ms),
                "total_ms": r1(total),
                "elements": snap.elements.len(),
                "image_kb": image.as_ref().map(|i| r1(i.len() as f64 / 1024.0)).unwrap_or(0.0),
            }),
            text,
            image,
            image_size: (space.iw as u32, space.ih as u32),
            snap,
            space,
            fp,
            unchanged,
            seq,
            thumb: th,
        });
        *self.last_obs.lock() = Some(obs.clone());
        obs
    }
}

/// v1.2: the foreground window's rect (screen px) when UI Automation lists fewer than a dozen
/// elements inside it — the windows whose icons are worth finding in the picture.
fn blind_front(snap: &Snap, here: Rect) -> Option<(i32, i32, i32, i32)> {
    let front = crate::screens::in_front(&snap.windows, here)?;
    let r = front.rect;
    if r.w < 200 || r.h < 150 {
        return None;
    }
    let inside = snap
        .elements
        .iter()
        .filter(|e| {
            let (cx, cy) = e.center();
            e.role != "icon" && r.contains(cx, cy)
        })
        .count();
    (inside < 12).then_some((r.x, r.y, r.x + r.w, r.y + r.h))
}
