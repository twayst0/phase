//! Action executor: resolve → safety → agent cursor (glide, target lock) → input → wait until the
//! screen settles (port of phase/core/executor.py, v0.6 pacing) + user confirmations.
//!
//! Pacing (`ui.motion`): `human` moves the REAL mouse along the same eased, slightly bowed curve
//! the agent cursor glides on (Fitts-like 120–260 ms), shows a 60 ms target lock, then clicks;
//! `demo` is the same, slower; `max` is instant.

use crate::actions::{describe, localize_label, normalize_action, normalize_action_on, overlay_label, Action, Target};
use crate::control::Interrupted;
use crate::elements::El;
use crate::aim::Recheck;
use crate::frames::{fingerprint, wait_settle, Fingerprint, Scene, SettleOpts, SettleResult};
use crate::track::Follow;
use crate::observe::Observation;
use crate::safety::Decision;
use crate::util::as_text;
use crate::{drag, tune, Engine, Pace, PendingConfirm};
use phase_types::motion::{fitts_ms, samples, ARC};
use phase_types::{CursorKind, Dir, Fx, MouseButton, Rect, TypeMode, WinOp, WinSel, WindowInfo};
use serde_json::{json, Map, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// In front of an app's id among the things to open.
const APP_ID: &str = "\u{1}app:";

/// Programs whose window is a web page (v1.9).
fn web_like(process: &str) -> bool {
    let p = crate::os::stem(process);
    crate::os::is_browser(process) || ["spotify", "discord", "whatsapp", "slack", "notion", "ms-teams", "teams", "netflix"].iter().any(|b| p.starts_with(b))
}

pub struct BatchCtx {
    pub obs: Option<Arc<Observation>>,
    pub big_change: bool,
    pub aborted: bool,
    pub abort_reason: String,
    pub results: Vec<Value>,
    pub final_action: Option<Action>,
    pub index: usize,
    /// Batch start (offsets in results are relative to it — for `trace`).
    pub t0: Instant,
    /// v1.3: `done` comes right after the current action: its settled view is not needed
    pub next_done: bool,
    /// v2.0: typing comes right after it: behind a click on a field there is nothing to wait for
    pub next_type: bool,
    /// v1.3: the action before was a right-click (a menu opens: its items are the targets)
    pub menu: bool,
    /// v1.5: where the click before this one was aimed (as the agent wrote it)
    pub(crate) last_pt: Option<(i32, i32)>,
    /// v1.4: the drag being carried out
    pub(crate) drag: DragWay,
}

/// The way of a drag besides its two ends.
#[derive(Default, Clone)]
pub(crate) struct DragWay {
    /// pause here first (a taskbar button that brings its window up, a folder that opens)
    via: Option<(i32, i32)>,
    /// find the drop target by this name once `via` has opened it
    then: String,
    /// a stroke through these points
    path: Vec<(i32, i32)>,
}

/// Where a drag starts and ends on the screen.
#[derive(Default)]
struct DragPts {
    from: Option<(i32, i32)>,
    to: Option<(i32, i32)>,
    to_el: Option<El>,
    via: Option<(i32, i32)>,
}

impl BatchCtx {
    pub fn new(obs: Option<Arc<Observation>>) -> Self {
        BatchCtx {
            obs,
            big_change: false,
            aborted: false,
            abort_reason: String::new(),
            results: Vec::new(),
            final_action: None,
            index: 0,
            t0: Instant::now(),
            next_done: false,
            next_type: false,
            menu: false,
            last_pt: None,
            drag: DragWay::default(),
        }
    }
}

enum ExecErr {
    Int(Interrupted),
    Act(String),
}

impl From<Interrupted> for ExecErr {
    fn from(i: Interrupted) -> Self {
        ExecErr::Int(i)
    }
}

/// What an action produced besides "ok".
#[derive(Default)]
struct Done {
    settle: Option<SettleResult>,
    extra: Map<String, Value>,
    /// ms since the batch start when the input landed.
    act_at: Option<u64>,
}

/// What the presentation (glide + lock) took.
#[derive(Default, Clone, Copy)]
struct Shown {
    glide: u32,
    lock: u32,
    real: bool,
}

fn targets_layout(a: &Action) -> bool {
    a.target.is_some() || a.kind == "drag"
}

fn cursor_kind(a: &Action) -> CursorKind {
    match a.kind {
        "click" if a.button == "right" => CursorKind::RightClick,
        "click" if a.count >= 2 => CursorKind::DoubleClick,
        "click" => CursorKind::Click,
        "type" => CursorKind::Type,
        "scroll" => CursorKind::Scroll,
        "drag" => CursorKind::Drag,
        "key" => CursorKind::Key,
        "launch" | "focus" | "window" | "clipboard" => CursorKind::Open,
        _ => CursorKind::Point,
    }
}

fn button(b: &str) -> MouseButton {
    match b {
        "right" => MouseButton::Right,
        "middle" => MouseButton::Middle,
        _ => MouseButton::Left,
    }
}

fn err(r: &mut Vec<Value>, msg: String) -> Value {
    let v = json!({"status": "error", "error": msg});
    r.push(v.clone());
    v
}

/// The Start menu, its search and the shell's flyouts: never "the program that opened".
fn shell_ui(process: &str) -> bool {
    let p = process.to_lowercase();
    crate::os::is_shell(process) || ["lockapp", "textinputhost"].iter().any(|s| p.starts_with(s))
}

fn el_rect(e: &El) -> Rect {
    let (x1, y1, x2, y2) = e.bbox;
    Rect::new(x1, y1, x2 - x1, y2 - y1)
}

fn hypot(a: (i32, i32), b: (i32, i32)) -> f64 {
    (((a.0 - b.0) as f64).powi(2) + ((a.1 - b.1) as f64).powi(2)).sqrt()
}

/// Glide duration with the current pace (ghost mode is a little quicker).
fn glide_with(dist: f64, width: f64, p: &Pace) -> f64 {
    if dist < 2.0 {
        return 0.0;
    }
    fitts_ms(dist, width, p.a, p.b, p.lo, p.hi)
}

/// Human typing rhythm: ~55 ms per key with jitter, a little longer after spaces/punctuation;
/// long texts speed up so a paragraph never takes ages.
pub fn human_key_delays(text: &str, seed: u64) -> Vec<u64> {
    let n = text.chars().count();
    let base = if n > 240 { 18.0 } else if n > 80 { 34.0 } else { 55.0 };
    let mut x = seed | 1;
    text.chars()
        .map(|c| {
            // xorshift — deterministic, no rand dependency
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let jitter = (x % 1000) as f64 / 1000.0 - 0.5; // −0.5..0.5
            let mut d = base * (1.0 + 0.55 * jitter);
            if c == ' ' || ",.;:!?".contains(c) {
                d += base * 0.6;
            }
            d.max(6.0) as u64
        })
        .collect()
}

impl Engine {
    fn resolve(&self, tgt: &Target, ctx: &BatchCtx) -> Result<(Option<El>, (i32, i32)), String> {
        match *tgt {
            Target::Id(id) => {
                let el = ctx.obs.as_ref().and_then(|o| o.snap.by_id(id).cloned());
                match el {
                    Some(e) => {
                        let c = e.center();
                        Ok((Some(e), c))
                    }
                    None => Err(format!("element id {id} is not in the current element list; use a listed id or x,y")),
                }
            }
            Target::Pt(x, y) | Target::On(_, x, y) => {
                let space = match *tgt {
                    Target::On(n, ..) => self.space_of(n)?,
                    _ => ctx.obs.as_ref().map(|o| o.space).unwrap_or_else(|| self.default_space()),
                };
                let (sx, sy) = space.to_screen(x, y);
                let el = ctx.obs.as_ref().and_then(|o| {
                    o.snap.elements.iter().filter(|e| e.contains(sx, sy)).min_by_key(|e| e.area()).cloned()
                });
                Ok((el, (sx, sy)))
            }
        }
    }

    /// v1.4: both ends of a drag as they are on the screen now: ids are looked up again (like a
    /// click's), wide list rows are grabbed by their name, `drop: before/after` lands beside the
    /// target, a selection runs from the first letter to the last.
    async fn drag_points(
        &self,
        a: &Action,
        ctx: &BatchCtx,
        aimed: &Option<El>,
        el: Option<&El>,
        to_aimed: Option<El>,
        pt: Option<(i32, i32)>,
    ) -> Result<DragPts, String> {
        let mut out = DragPts::default();
        // the start: an exact point stays what it is
        let start_el = aimed.as_ref().or(if matches!(a.target, Some(Target::Id(_))) { el } else { None });
        if let Some(e) = start_el {
            let cy = (e.bbox.1 + e.bbox.3) / 2;
            out.from = Some(if a.exact { (e.bbox.0 + 1, cy) } else { drag::grip(&e.role, e.bbox) });
        }
        let from = out.from.or(pt).unwrap_or_else(|| self.backend.cursor_pos());
        let mut to_el = to_aimed;
        match &a.to {
            Some(to @ Target::Id(_)) => {
                let (e, _) = self.resolve(to, ctx)?;
                if let Some(e) = e {
                    to_el = Some(match self.recheck(&e, ctx).await {
                        Recheck::Moved(n) => n,
                        Recheck::Gone => {
                            return Err(format!(
                                "the drop target [{}] “{}” is not on the screen any more; pick from the new view",
                                e.id,
                                e.name.chars().take(60).collect::<String>()
                            ))
                        }
                        _ => e,
                    });
                }
            }
            Some(to) if to_el.is_none() => out.to = Some(self.resolve(to, ctx)?.1),
            _ => {}
        }
        if let Some(e) = &to_el {
            let cy = (e.bbox.1 + e.bbox.3) / 2;
            out.to = Some(match a.drop {
                "" if a.exact => (e.bbox.2 + 1, cy),
                "" => drag::grip(&e.role, e.bbox),
                d => drag::beside(e.bbox, from, d == "after"),
            });
        }
        out.to_el = to_el;
        if let Some(v) = &a.via {
            out.via = Some(self.resolve(v, ctx)?.1);
        }
        Ok(out)
    }

    /// Carry out a gesture on the input thread. Interrupted: the drag is cancelled (Escape)
    /// before the button comes up, so nothing is dropped where the pointer happens to be.
    async fn gesture(&self, steps: Vec<drag::Step>, bt: MouseButton, cancel: bool) -> Result<(), ExecErr> {
        let c = self.control.clone();
        self.input(move |b| {
            let mut due = Instant::now();
            let mut down = false;
            for s in steps {
                if c.should_abort() {
                    if down {
                        if cancel {
                            let _ = b.key_combo("escape");
                        }
                        let _ = b.mouse_up(bt);
                    }
                    return Ok(());
                }
                let r = match s {
                    drag::Step::To(x, y, ms) => {
                        due += Duration::from_millis(ms as u64);
                        b.mouse_move(x, y)
                    }
                    drag::Step::Wait(ms) => {
                        due += Duration::from_millis(ms as u64);
                        Ok(())
                    }
                    drag::Step::Down => {
                        down = true;
                        b.mouse_down(bt)
                    }
                    drag::Step::Up => {
                        down = false;
                        b.mouse_up(bt)
                    }
                };
                if r.is_err() {
                    let _ = b.mouse_up(bt);
                    return r;
                }
                let now = Instant::now();
                if due > now {
                    std::thread::sleep(due - now);
                } else {
                    due = now;
                }
            }
            Ok(())
        })
        .await
    }

    /// One action of a batch. `Err` only for interruptions (Esc / takeover).
    pub(crate) async fn run_one(&self, raw: &Value, ctx: &mut BatchCtx) -> Result<Value, Interrupted> {
        ctx.index += 1;
        self.control.check()?;
        if ctx.aborted {
            let r = json!({"status": "skipped", "reason": ctx.abort_reason});
            ctx.results.push(r.clone());
            return Ok(r);
        }
        // {"type":"click","text":"Takip edilenler"}: the element / on-screen words by that name (v1.1)
        let aimed = match self.text_target(raw, ctx).await {
            Ok(v) => v,
            Err(e) => {
                // the steps after it were meant for what this click would have opened (v1.3)
                ctx.aborted = true;
                ctx.abort_reason = "the step before it did not happen".into();
                return Ok(err(&mut ctx.results, e));
            }
        };
        let (aimed_raw, aimed_el) = match aimed {
            Some(a) => (Some(a.raw), Some(a.el)),
            None => (None, None),
        };
        let raw = aimed_raw.as_ref().unwrap_or(raw);
        // v1.4: a drag's `to_text` / `via_text`
        let ends = match self.drag_ends(raw, ctx).await {
            Ok(v) => v,
            Err(e) => {
                ctx.aborted = true;
                ctx.abort_reason = "the step before it did not happen".into();
                return Ok(err(&mut ctx.results, e));
            }
        };
        let (ends_raw, to_aimed) = match ends {
            Some((r, e)) => (Some(r), e),
            None => (None, None),
        };
        let raw = ends_raw.as_ref().unwrap_or(raw);
        let a = match normalize_action_on(raw, self.os()) {
            Ok(a) => a,
            Err(e) => return Ok(err(&mut ctx.results, e)),
        };
        let t = a.kind;
        if t == "done" || t == "ask" {
            ctx.final_action = Some(a.clone());
            ctx.aborted = true;
            ctx.abort_reason = "after done/ask".into();
            let r = json!({"status": "ok", "type": t});
            ctx.results.push(r.clone());
            return Ok(r);
        }
        let mut el: Option<El> = None;
        let mut pt: Option<(i32, i32)> = None;
        let mut to_pt: Option<(i32, i32)> = None;
        // v1.3: an id is only as good as the view it came from. In a live app (a voice channel,
        // a chat list) rows move while the model thinks: 1.2 right-clicked where a person had
        // been and got the channel's menu. Look again right before acting.
        let mut verified = false;
        if let (None, Some(Target::Id(_))) = (&aimed_el, &a.target) {
            if let Ok((Some(e), p)) = self.resolve(a.target.as_ref().unwrap(), ctx) {
                if !ctx.big_change {
                    self.lead(&a, Some(&e), p);
                }
                match self.recheck(&e, ctx).await {
                    Recheck::Same => verified = true,
                    Recheck::Moved(n) => {
                        let c = n.center();
                        log::info!("aim: [{}] “{}” moved {},{} → {},{}", e.id, e.name.chars().take(40).collect::<String>(), p.0, p.1, c.0, c.1);
                        verified = true;
                        pt = Some(c);
                        el = Some(n);
                    }
                    // after a big change the view simply is another one: "skipped", below
                    Recheck::Gone if ctx.big_change => {}
                    Recheck::Gone => {
                        log::info!("aim: [{}] “{}” is gone", e.id, e.name.chars().take(40).collect::<String>());
                        ctx.aborted = true;
                        ctx.abort_reason = "the step before it did not happen".into();
                        let m = format!(
                            "[{}] “{}” is not on the screen any more (the list changed since that view); pick from the new view",
                            e.id,
                            e.name.chars().take(60).collect::<String>()
                        );
                        return Ok(err(&mut ctx.results, m));
                    }
                    Recheck::Unknown => {}
                }
            }
        }
        // v1.5: the same for a point: closing one tab moves the next ones away from where the
        // view had them ("dört sekmeyi kapat" closed the wrong ones)
        let mut still = verified;
        let mut asked_pt = None;
        if let (None, Some(tg @ Target::Pt(..)), "click" | "move" | "type") = (&aimed_el, &a.target, t) {
            if let Ok((e, p)) = self.resolve(tg, ctx) {
                asked_pt = Some(p);
                if !ctx.big_change {
                    self.lead(&a, e.as_ref(), p);
                }
                match self.recheck_point(p, ctx).await {
                    Follow::Same => still = true,
                    Follow::Moved(dx, dy) => {
                        log::info!("aim: what was at {},{} is now at {},{}", p.0, p.1, p.0 + dx, p.1 + dy);
                        still = true;
                        pt = Some((p.0 + dx, p.1 + dy));
                        // the same thing at its new place (safety rules look at its name)
                        el = e.map(|e| {
                            let b = e.bbox;
                            El { bbox: (b.0 + dx, b.1 + dy, b.2 + dx, b.3 + dy), ..e }
                        });
                    }
                    Follow::Gone if !ctx.big_change => {
                        ctx.aborted = true;
                        ctx.abort_reason = "the step before it did not happen".into();
                        let (x, y) = self.to_view(p, ctx);
                        let m = format!(
                            "not clicked: what the view showed at {x},{y} is not there any more — the step before this one moved or changed it. Aim again from the new view (by id or text when things shift)"
                        );
                        return Ok(err(&mut ctx.results, m));
                    }
                    _ => {}
                }
            }
        }
        if ctx.big_change && targets_layout(&a) && !still && aimed_el.is_none() {
            ctx.aborted = true;
            ctx.abort_reason = "screen changed a lot; re-plan using the fresh view".into();
            let r = json!({"status": "skipped", "reason": ctx.abort_reason});
            ctx.results.push(r.clone());
            return Ok(r);
        }

        if let Some(e) = &aimed_el {
            pt = Some(e.center());
            el = Some(e.clone());
        } else if let (Some(tg), None) = (&a.target, pt) {
            match self.resolve(tg, ctx) {
                Ok((e, p)) => {
                    el = e;
                    pt = Some(p);
                }
                Err(e) => return Ok(err(&mut ctx.results, e)),
            }
            // an x,y click a few pixels off a button / link / word lands on its centre (v1.1)
            if let (Target::Pt(..), "click", Some((x, y))) = (tg, t, pt) {
                if let Some((sx, sy, what)) = self.snap_click(x, y, ctx) {
                    log::info!("aim: click {x},{y} → {sx},{sy} ({what})");
                    pt = Some((sx, sy));
                }
            }
        }
        let mut to_el: Option<El> = None;
        if t == "drag" {
            match self.drag_points(&a, ctx, &aimed_el, el.as_ref(), to_aimed, pt).await {
                Ok(d) => {
                    pt = d.from.or(pt);
                    to_pt = d.to;
                    to_el = d.to_el;
                    let sp = ctx.obs.as_ref().map(|o| o.space).unwrap_or_else(|| self.default_space());
                    ctx.drag = DragWay {
                        via: d.via,
                        then: if to_pt.is_none() { a.text.clone() } else { String::new() },
                        path: a.path.iter().map(|&(x, y)| sp.to_screen(x, y)).collect(),
                    };
                }
                Err(e) => {
                    ctx.aborted = true;
                    ctx.abort_reason = "the step before it did not happen".into();
                    return Ok(err(&mut ctx.results, e));
                }
            }
        }

        let v = {
            let p = self.prefs.lock().clone();
            let mut s = self.safety.lock();
            s.level = p.safety_level;
            s.lang = p.lang;
            let v = s.check(&a, el.as_ref(), ctx.obs.as_ref().map(|o| &o.snap));
            s.check_drop(&a, to_el.as_ref(), v)
        };
        if v.decision == Decision::Block {
            ctx.aborted = true;
            ctx.abort_reason = "blocked by safety policy".into();
            self.emit("safety", json!({"decision": "block", "action": describe(&a), "reason": v.reason}));
            let r = json!({"status": "blocked", "reason": v.reason});
            ctx.results.push(r.clone());
            return Ok(r);
        }
        if v.decision == Decision::Confirm {
            let mut label = describe(&a);
            if let Some(e) = el.as_ref().filter(|e| !e.name.is_empty()) {
                label += &format!(" → “{}”", e.name.chars().take(50).collect::<String>());
            }
            let ok = self.confirm(&label, &v.reason, Some(&a), el.as_ref()).await;
            if !ok {
                ctx.aborted = true;
                ctx.abort_reason = "user denied a previous action".into();
                let r = json!({"status": "denied",
                    "reason": format!("user denied: {}. Ask the user how to proceed or choose another way.", v.reason)});
                ctx.results.push(r.clone());
                return Ok(r);
            }
            self.control.check()?;
        }

        let desc = describe(&a);
        let label = overlay_label(&a, el.as_ref().map(|e| e.name.as_str()));
        let Rect { x: ox, y: oy, w: sw, h: sh } = self.here();
        let norm = pt.map(|(x, y)| {
            json!([((x - ox) as f64 / sw.max(1) as f64 * 10_000.0).round() / 10_000.0, ((y - oy) as f64 / sh.max(1) as f64 * 10_000.0).round() / 10_000.0])
        });
        {
            let what = match el.as_ref().filter(|e| !e.name.is_empty()) {
                Some(e) => format!("{desc} “{}”", e.name.chars().take(40).collect::<String>()),
                None => desc.clone(),
            };
            self.recent.lock().action(&what);
        }
        self.emit(
            "action",
            json!({"action": a.to_json(), "text": desc, "element": el.as_ref().map(|e| e.name.clone()),
                   "kind": t, "pt": norm, "label": label}),
        );
        let t_start = ctx.t0.elapsed().as_millis() as u64;
        // v1.7: how things are before it ("geri al")
        let was = if self.undoing.load(std::sync::atomic::Ordering::SeqCst) { None } else { self.undo_before(&a).await };
        // what it changes is looked for on the monitor it happens on
        if let Some(p) = to_pt.or(pt) {
            self.eye.work_at(p);
        }
        let t0 = Instant::now();
        let shown = self.present(&a, el.as_ref(), pt, to_pt, &label, ctx).await;
        let done = match self.perform(&a, el.as_ref(), pt, to_pt, &label, ctx).await {
            Ok(d) => d,
            Err(ExecErr::Int(i)) => {
                self.overlay.fx(Fx::Clear);
                return Err(i);
            }
            Err(ExecErr::Act(e)) => {
                self.overlay.fx(Fx::Clear);
                return Ok(err(&mut ctx.results, e));
            }
        };
        let mut r = Map::new();
        r.insert("status".into(), json!("ok"));
        r.insert("ms".into(), json!(t0.elapsed().as_millis() as u64));
        r.insert("kind".into(), json!(t));
        // timing trace (not shown to models; `act` with trace:true prints it for QA tools)
        r.insert("t".into(), json!(t_start));
        r.insert("glide".into(), json!(shown.glide));
        r.insert("lock".into(), json!(shown.lock));
        r.insert("real_mouse".into(), json!(shown.real));
        if let Some(at) = done.act_at {
            r.insert("act_at".into(), json!(at));
        }
        for (k, v) in done.extra {
            r.insert(k, v);
        }
        if let Some(e) = aimed_el.as_ref().filter(|e| !e.name.is_empty()) {
            r.insert("on".into(), json!(e.name.chars().take(60).collect::<String>()));
        }
        // by name / id, checked a moment ago: this click hit what it was meant for (v1.3)
        r.insert("sure".into(), json!(verified || aimed_el.as_ref().is_some_and(|e| e.id != 0)));
        if !matches!(t, "move" | "wait" | "highlight") {
            self.job.lock().steps += 1;
        }
        ctx.menu = t == "click" && a.button == "right";
        ctx.last_pt = asked_pt.or(pt).filter(|_| t == "click");
        if let Some(s) = done.settle {
            if t != "type" {
                r.insert("changed".into(), json!(s.changed));
            }
            if s.frames > 0 {
                r.insert("touched".into(), json!(s.touched));
            }
            if s.changed {
                r.insert("change".into(), json!((s.change * 1000.0).round() / 1000.0));
            }
            if s.change >= tune::BIG_CHANGE {
                ctx.big_change = true;
            }
        }
        let r = Value::Object(r);
        {
            let what = el.as_ref().filter(|e| !e.name.is_empty()).map(|e| format!("{desc} “{}”", e.name.chars().take(40).collect::<String>())).unwrap_or_else(|| desc.clone());
            let changed = match (r["changed"].as_bool(), r["touched"].as_bool()) {
                (Some(false), Some(true)) => None,
                (c, _) => c,
            };
            self.undo_note(&a, &what, el.as_ref().map(|e| e.role.as_str()).unwrap_or(""), changed, pt, was);
        }
        self.walk_step(&a, el.as_ref());
        self.emit("result", json!({"text": desc, "result": r}));
        ctx.results.push(r.clone());
        self.control.check()?;
        Ok(r)
    }

    /// One press–move–release. Returns where it let go.
    #[allow(clippy::too_many_arguments)]
    async fn drag_once(
        &self,
        from: (i32, i32),
        to: Option<(i32, i32)>,
        way: &DragWay,
        style: drag::Style,
        tm: &drag::Timing,
        bt: MouseButton,
        kind: CursorKind,
        label: &str,
        cursor: bool,
        ctx: &BatchCtx,
    ) -> Result<(i32, i32), ExecErr> {
        let lb = if self.prefs.lock().cursor_labels { localize_label(label, &self.lang()) } else { String::new() };
        let glide = |x: i32, y: i32, ms: u32| {
            if cursor {
                self.overlay.glide_to(x, y, ms, kind, &lb);
            }
        };
        let item = style == drag::Style::Item;
        let Some(via) = way.via else {
            let to = to.unwrap_or(from);
            let pts = if way.path.len() > 1 { way.path.clone() } else { vec![from, to] };
            glide(to.0, to.1, tm.total(style).saturating_sub(tm.drop_ms));
            self.gesture(drag::plan(&pts, style, tm), bt, item).await?;
            return Ok(to);
        };
        // over a taskbar button / a folder first; what it opens may hold the drop target
        let (mut steps, at) = drag::lift(from, via, style, tm);
        steps.extend(drag::leg(at, via, tm.travel_ms * 0.6, style, tm));
        steps.extend(drag::dwell(via, 960));
        glide(via.0, via.1, (tm.travel_ms * 0.6) as u32 + tm.press_ms + tm.start_ms);
        self.gesture(steps, bt, item).await?;
        self.control.check()?; // the gesture let go already
        let to = match to {
            Some(t) if way.then.is_empty() => t,
            _ => {
                let found = self.locate(&way.then, ctx).await;
                match found {
                    Ok(e) => drag::grip(&e.role, e.bbox),
                    Err(m) => {
                        self.input(move |b| {
                            let _ = b.key_combo("escape");
                            b.mouse_up(bt)
                        })
                        .await?;
                        return Err(ExecErr::Act(format!("dragged over the first target, but {m}; the drag was cancelled")));
                    }
                }
            }
        };
        glide(to.0, to.1, tm.travel_ms as u32);
        let mut steps = drag::leg(via, to, tm.travel_ms, style, tm);
        steps.extend(drag::land(to, style, tm));
        self.gesture(steps, bt, item).await?;
        Ok(to)
    }

    /// v1.5: the pointer sets off towards `at` at once, while phase still looks whether the target
    /// is there; [`Self::present`] waits only for the rest of the way (a target that moved bends it).
    fn lead(&self, a: &Action, el: Option<&El>, at: (i32, i32)) {
        let (cursor, mot, labels) = {
            let p = self.prefs.lock();
            (p.cursor, p.motion.clone(), p.cursor_labels)
        };
        let p = self.pace_now(&mot);
        if !cursor || p.real_mouse || p.hi <= 0.0 || !matches!(a.kind, "click" | "move" | "type" | "scroll" | "drag") {
            return;
        }
        let from = self.cursor_at.lock().unwrap_or_else(|| self.backend.cursor_pos());
        let width = el.map(|e| el_rect(e)).map(|r| r.w.min(r.h).max(8) as f64).unwrap_or(24.0);
        let g = glide_with(hypot(from, at), width, &p);
        if g < 1.0 {
            return;
        }
        let label = if labels { localize_label(&overlay_label(a, el.map(|e| e.name.as_str())), &self.lang()) } else { String::new() };
        self.overlay.glide_to(at.0, at.1, g as u32, cursor_kind(a), &label);
        *self.cursor_at.lock() = Some(at);
        *self.leading.lock() = Some((at, Instant::now() + Duration::from_millis(g as u64)));
    }

    /// Move the real mouse along the agent's curve (blocking the screen worker for `ms`).
    async fn real_path(&self, from: (i32, i32), to: (i32, i32), ms: f64, step_ms: f64) -> Result<(), ExecErr> {
        let pts = samples(from, to, ms, step_ms, ARC);
        let step = ms / pts.len().max(1) as f64;
        let c = self.control.clone();
        self.input(move |b| {
            let t0 = Instant::now();
            for (i, (x, y)) in pts.iter().enumerate() {
                if c.should_abort() {
                    break;
                }
                b.mouse_move(*x, *y)?;
                let due = t0 + Duration::from_secs_f64(step * (i + 1) as f64 / 1000.0);
                let now = Instant::now();
                if due > now {
                    std::thread::sleep(due - now);
                }
            }
            Ok(())
        })
        .await
    }

    /// Show the agent cursor: glide to the target (moving the real mouse along the same curve in
    /// the human/demo presets), then a short target lock for clicks, drags and typing.
    async fn present(&self, a: &Action, el: Option<&El>, pt: Option<(i32, i32)>, to_pt: Option<(i32, i32)>, label: &str, ctx: &BatchCtx) -> Shown {
        let (cursor, mot, lang) = {
            let p = self.prefs.lock();
            (p.cursor, p.motion.clone(), p.lang.clone())
        };
        let p = self.pace_now(&mot);
        let t = a.kind;
        let kind = cursor_kind(a);
        let mut out = Shown::default();
        let labels = self.prefs.lock().cursor_labels;
        let screen_label = if !labels {
            String::new() // the cursor says nothing, it just does
        } else if t == "type" {
            let short: String = a.text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(26).collect();
            let more = if a.text.chars().count() > 26 { "…" } else { "" };
            localize_label(&if short.is_empty() { "Typing…".to_string() } else { format!("Typing… · {short}{more}") }, &lang)
        } else {
            localize_label(label, &lang)
        };
        if let Some((x, y)) = pt.filter(|_| ["click", "move", "drag", "scroll", "type"].contains(&t)) {
            self.dodge(x, y).await;
            if let Some((tx, ty)) = to_pt {
                self.dodge(tx, ty).await;
            }
            let real_from = self.backend.cursor_pos();
            let from = if p.real_mouse { real_from } else { self.cursor_at.lock().unwrap_or(real_from) };
            let width = el.map(|e| {
                let r = el_rect(e);
                r.w.min(r.h).max(8) as f64
            });
            let mut g = glide_with(hypot(from, (x, y)), width.unwrap_or(24.0), &p);
            // on its way already (v1.5)
            let mut going = false;
            if let Some((to, lands)) = self.leading.lock().take().filter(|_| !p.real_mouse) {
                let left = lands.saturating_duration_since(Instant::now()).as_secs_f64() * 1000.0;
                going = hypot(to, (x, y)) <= 2.0;
                g = if going { left } else { g.max(left) };
            }
            if cursor && !going {
                // the agent cursor starts where the real one is (the user may have moved it)
                let at = *self.cursor_at.lock();
                if p.real_mouse && at.is_some_and(|c| hypot(c, real_from) > 3.0) {
                    self.overlay.glide_to(real_from.0, real_from.1, 0, kind, &screen_label);
                }
                self.overlay.glide_to(x, y, g as u32, kind, &screen_label);
            }
            *self.cursor_at.lock() = Some((x, y));
            if g >= 1.0 {
                if p.real_mouse {
                    out.real = true;
                    let _ = self.real_path(from, (x, y), g, p.step_ms).await;
                } else {
                    tokio::time::sleep(Duration::from_millis(g as u64)).await;
                }
            }
            out.glide = g as u32;
            let locks = matches!(t, "click" | "drag") || (t == "type" && a.target.is_some());
            if locks && p.lock_ms > 0 && cursor {
                let Rect { w: sw, h: sh, .. } = self.here();
                let rect = el.map(el_rect).filter(|r| {
                    let big = (r.w as i64 * r.h as i64) as f64 > 0.22 * sw as f64 * sh as f64 || r.w as f64 > 0.8 * sw as f64;
                    !big && r.w > 3 && r.h > 3 && r.contains(x, y)
                });
                self.overlay.fx(Fx::Lock { x, y, rect });
                tokio::time::sleep(Duration::from_millis(p.lock_ms)).await;
                out.lock = p.lock_ms as u32;
            }
        } else if !cursor {
        } else if t == "type" || t == "key" {
            // typing: sit just under the text caret (where the letters appear); otherwise the
            // focused field's left edge; keys: the focused element
            let caret = if t == "type" { self.backend.caret_rect().filter(|r| r.h > 4 && r.h < 200) } else { None };
            let focused = ctx.obs.as_ref().and_then(|o| o.snap.focused.clone());
            let target = caret.map(|r| (r.x + 2, r.y + r.h + 3)).or_else(|| {
                focused.as_ref().map(|f| {
                    if t == "type" {
                        let (x1, y1, _, y2) = f.bbox;
                        if y2 - y1 > 90 {
                            (x1 + 14, y1 + 22)
                        } else {
                            (x1 + 14, (y1 + y2) / 2)
                        }
                    } else {
                        f.center()
                    }
                })
            });
            match target {
                Some((x, y)) => {
                    let from = self.cursor_at.lock().unwrap_or((x, y));
                    let g = glide_with(hypot(from, (x, y)), 40.0, &p);
                    self.overlay.glide_to(x, y, g as u32, kind, &screen_label);
                    *self.cursor_at.lock() = Some((x, y));
                    out.glide = g as u32;
                }
                None => {
                    let (x, y) = self.cursor_at.lock().unwrap_or_else(|| self.backend.cursor_pos());
                    self.overlay.glide_to(x, y, 0, kind, &screen_label);
                }
            }
        } else if matches!(t, "launch" | "focus" | "window" | "clipboard") {
            let (x, y) = self.cursor_at.lock().unwrap_or_else(|| self.backend.cursor_pos());
            self.overlay.glide_to(x, y, 0, kind, &screen_label);
        }
        out
    }

    async fn settle(&self, base: Option<Fingerprint>, quiet: Option<f64>, max_ms: Option<f64>, stable: Option<f64>) -> Option<SettleResult> {
        let d = SettleOpts::default();
        let max = max_ms.unwrap_or(d.max_ms);
        let o = SettleOpts {
            quiet_ms: quiet.unwrap_or(d.quiet_ms),
            max_ms: max,
            stable_ms: stable.unwrap_or(d.stable_ms),
            loading_ms: if max_ms.is_some() { max * 0.45 } else { d.loading_ms },
            min_blocks: tune::DIFF_MIN_BLOCKS,
            ..d
        };
        self.settle_at(base, o, None).await
    }

    /// Wait until the screen has settled after an action at `at` (screen px). What was moving
    /// before the action (a stream, a video) is left out of it (v1.3).
    async fn settle_at(&self, base: Option<Fingerprint>, o: SettleOpts, at: Option<(i32, i32)>) -> Option<SettleResult> {
        let b = self.eye.clone();
        let c = self.control.clone();
        let known = self.known_motion();
        self.screen
            .run(move || {
                let scene = Scene { known: known.as_deref(), at };
                wait_settle(|| b.capture().ok().map(|f| fingerprint(&f)), base, o, scene, || c.should_abort())
            })
            .await
            .ok()
    }

    async fn input<T: Send + 'static>(&self, f: impl FnOnce(&dyn phase_types::Backend) -> anyhow::Result<T> + Send + 'static) -> Result<T, ExecErr> {
        let b = self.backend.clone();
        match self.screen.run(move || f(&*b)).await {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(e)) => Err(ExecErr::Act(format!("{e:#}"))),
            Err(e) => Err(ExecErr::Act(format!("{e:#}"))),
        }
    }

    async fn uia_call<T: Send + 'static>(&self, f: impl FnOnce(&dyn phase_types::Backend) -> anyhow::Result<T> + Send + 'static) -> Result<T, ExecErr> {
        let b = self.backend.clone();
        match self.uia.run(move || f(&*b)).await {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(e)) => Err(ExecErr::Act(format!("{e:#}"))),
            Err(e) => Err(ExecErr::Act(format!("{e:#}"))),
        }
    }

    /// Wait until an element, a window title or (v2.0) words on the screen contain `text`, or
    /// until they are gone. Words the agent guessed ("En iyi sonuç" in Spotify, which says no such
    /// thing) cost 8 s: when the screen stands still without them it ends after about one,
    /// unless the agent said how long (`patient`).
    async fn wait_for_text(&self, text: &str, gone: bool, ms: u32, patient: bool) -> Result<Done, ExecErr> {
        let t0 = Instant::now();
        let limit = Duration::from_millis(ms.max(200) as u64);
        let (mut prev, mut still) = (None::<Fingerprint>, Instant::now());
        loop {
            self.control.check()?;
            let found = self.on_screen(text).await;
            if found != gone {
                let mut d = Done::default();
                d.extra.insert("found".into(), json!(!gone));
                d.extra.insert("after_ms".into(), json!(t0.elapsed().as_millis() as u64));
                return Ok(d);
            }
            let now = self.capture_fp().await;
            if let (Some(a), Some(b)) = (&prev, &now) {
                if self.changed_in(a, b, None) > 3 {
                    still = Instant::now();
                }
            }
            prev = now;
            if !gone && !patient && t0.elapsed() >= Duration::from_millis(1200) && still.elapsed() >= Duration::from_millis(1000) {
                return Err(ExecErr::Act(format!(
                    "“{text}” is not on the screen, and nothing on it moves any more ({} ms). It is probably worded differently: go on from the view",
                    t0.elapsed().as_millis()
                )));
            }
            if t0.elapsed() >= limit {
                return Err(ExecErr::Act(format!(
                    "timed out after {} ms: “{text}” {}",
                    limit.as_millis(),
                    if gone { "is still on screen" } else { "did not appear" }
                )));
            }
            tokio::time::sleep(Duration::from_millis(110)).await;
        }
    }

    /// v1.5: wait until another window (or another folder in the same one) is in front, then until
    /// its first picture stands. The title of what opened; None = nothing did within `ms`.
    /// `app`: what was launched — when it already was in front, its own window coming back counts.
    async fn wait_opened(&self, before: &WindowInfo, app: &str, ms: u64) -> Result<Option<String>, ExecErr> {
        let t0 = Instant::now();
        let end = t0 + Duration::from_millis(ms);
        let app = crate::quick::fold(app);
        let its_own = !app.is_empty() && (crate::quick::fold(&before.title).contains(&app) || crate::quick::fold(&before.process).contains(&app));
        loop {
            self.control.check()?;
            let b = self.backend.clone();
            let now = tokio::task::spawn_blocking(move || b.front()).await.ok().flatten();
            if let Some(w) = now.filter(|w| !shell_ui(&w.process) && !matches!(w.title.trim(), "" | "Program Manager")) {
                let other = w.hwnd != before.hwnd || w.title != before.title || w.process != before.process;
                if other || (its_own && t0.elapsed() > Duration::from_millis(700)) {
                    let mid = self.capture_fp().await;
                    self.settle(mid, Some(260.0), Some(1600.0), Some(170.0)).await;
                    return Ok(Some(w.title));
                }
            }
            if Instant::now() >= end {
                return Ok(None);
            }
            tokio::time::sleep(Duration::from_millis(45)).await;
        }
    }

    /// What `launch` opens on Linux and on a Mac: (at once, what). An app comes as [`APP_ID`] + its id.
    async fn launch_elsewhere(&self, app: &str) -> Result<(bool, String), ExecErr> {
        let low = app.to_lowercase();
        if let Some(rest) = app.strip_prefix("~/") {
            let home = crate::os::env("HOME").unwrap_or_default();
            return Ok((true, home.join(rest).to_string_lossy().into_owned()));
        }
        let scheme = low.split_once(':').is_some_and(|(s, r)| s.len() > 1 && s.chars().all(|c| c.is_ascii_alphanumeric() || ".+-".contains(c)) && !r.starts_with(' ') && !r.is_empty());
        if app.starts_with('/') || std::path::Path::new(app).is_absolute() || scheme {
            return Ok((true, app.to_string()));
        }
        let mut idx = self.apps.lock().clone();
        if idx.is_none() {
            // asked before the list was read
            let b = self.backend.clone();
            idx = tokio::task::spawn_blocking(move || crate::quick::AppIndex::of(&*b)).await.ok().map(Arc::new);
        }
        let idx = idx.unwrap_or_default();
        match idx.to_launch(app) {
            Some(a) => Ok((true, format!("{APP_ID}{}", a.path))),
            None => {
                let near: Vec<String> = idx.names_for_prompt(40);
                Err(ExecErr::Act(format!("no app called “{app}” is installed here. Installed: {}", if near.is_empty() { "nothing phase could find".into() } else { near.join(", ") })))
            }
        }
    }

    fn window_sel(&self, a: &Action) -> WinSel {
        WinSel { query: a.window.clone(), pid: a.pid, hwnd: 0 }
    }

    async fn perform(
        &self,
        a: &Action,
        el: Option<&El>,
        pt: Option<(i32, i32)>,
        to_pt: Option<(i32, i32)>,
        label: &str,
        ctx: &BatchCtx,
    ) -> Result<Done, ExecErr> {
        let t = a.kind;
        let at = |c: &BatchCtx| Some(c.t0.elapsed().as_millis() as u64);
        if t == "highlight" {
            if let Some(r) = self.highlight_rect(el, pt) {
                self.overlay.highlight(r, &a.label, a.ms);
            }
            return Ok(Done::default());
        }
        let (cursor, mot) = {
            let p = self.prefs.lock();
            (p.cursor, p.motion.clone())
        };
        let p = self.pace_now(&mot);
        let kind = cursor_kind(a);
        self.motion_pause();
        let base = self.capture_fp().await;
        let mut done = Done::default();
        // what is in front before a step that may open something (v1.5)
        let opens = t == "launch" || (t == "click" && a.count >= 2 && a.button == "left") || (t == "key" && a.repeat <= 1 && a.keys.eq_ignore_ascii_case("enter"));
        let enter = (t == "type" && a.enter) || (t == "key" && a.keys.to_lowercase().split('+').any(|k| k == "enter" || k == "return"));
        // v1.9: … and in a browser (or an app that is a web page), where a click or Enter often
        // brings the next page a while after the first flicker
        let front = if opens || t == "click" || enter {
            let b = self.backend.clone();
            tokio::task::spawn_blocking(move || b.front()).await.ok().flatten()
        } else {
            None
        };
        // (a click on a text field itself; a chat or "Yanıtla" that brings one up needs its moment)
        let field = t == "click" && el.is_some_and(|e| matches!(e.role.to_lowercase().as_str(), "edit" | "combobox"));
        let web = front.clone().filter(|w| !ctx.next_done && !field && web_like(&w.process));
        let page = web.as_ref().and(base.clone());
        let before = front.filter(|_| opens);
        match t {
            "click" => {
                let (x, y) = pt.ok_or_else(|| ExecErr::Act("click needs a target".into()))?;
                let (bt, n, hold) = (button(a.button), a.count, a.hold_ms);
                let mods = a.modifiers.clone();
                if cursor {
                    self.overlay.click_fx(x, y, kind);
                }
                done.act_at = at(ctx);
                self.input(move |b| {
                    for m in &mods {
                        b.key_down(m)?;
                    }
                    let r = if hold > 0 {
                        b.mouse_move(x, y).and_then(|_| b.mouse_down(bt)).and_then(|_| {
                            std::thread::sleep(Duration::from_millis(hold as u64));
                            b.mouse_up(bt)
                        })
                    } else {
                        b.click(x, y, bt, n)
                    };
                    for m in mods.iter().rev() {
                        let _ = b.key_up(m);
                    }
                    r
                })
                .await?;
            }
            "move" => {
                let (x, y) = pt.ok_or_else(|| ExecErr::Act("move needs a target".into()))?;
                self.input(move |b| b.mouse_move(x, y)).await?;
                done.act_at = at(ctx);
                if a.ms > 0 {
                    tokio::time::sleep(Duration::from_millis(a.ms as u64)).await;
                }
                done.settle = self.settle(base, Some(120.0), None, None).await;
                return Ok(done);
            }
            "drag" => {
                let a0 = pt.ok_or_else(|| ExecErr::Act("drag needs a start".into()))?;
                let way = ctx.drag.clone();
                if to_pt.is_none() && (way.via.is_none() || way.then.is_empty()) {
                    return Err(ExecErr::Act("drag needs an end".into()));
                }
                let style = if a.exact { drag::Style::Exact } else { drag::Style::Item };
                let (bt, mods) = (button(a.button), a.modifiers.clone());
                done.act_at = at(ctx);
                let mut tries = 0;
                // v1.4: when nothing at all happened the app did not take it as a drag — once
                // more, slower (long-press sensors, a page that was busy)
                loop {
                    tries += 1;
                    let slow = tries > 1;
                    let end = to_pt.or(way.via).unwrap_or(a0);
                    let length = if way.path.len() > 1 {
                        way.path.windows(2).map(|w| hypot(w[0], w[1])).sum::<f64>()
                    } else {
                        way.via.map(|v| hypot(a0, v)).unwrap_or(0.0) + hypot(way.via.unwrap_or(a0), end)
                    };
                    // a drag is slower than a free move (the hand holds a button)
                    let travel = if p.hi <= 0.0 { 120.0 } else { (fitts_ms(length, 24.0, p.a, p.b, p.lo, p.hi) * 1.5).clamp(200.0, 900.0) };
                    let travel = if way.path.len() > 2 { travel.max(length * 0.9).min(6000.0) } else { travel };
                    let tm = drag::Timing {
                        press_ms: if slow { 420 } else if a.exact { 40 } else { 90 },
                        start_ms: if slow { 260 } else { 130 },
                        travel_ms: if slow { travel * 1.7 } else { travel },
                        drop_ms: (if a.exact { 40 } else if slow { 320 } else { 120 }) + a.hold_ms,
                        step_ms: p.step_ms.max(8.0),
                    };
                    if cursor {
                        self.overlay.click_fx(a0.0, a0.1, CursorKind::Click);
                        self.overlay.fx(Fx::DragPath { x1: a0.0, y1: a0.1, x2: end.0, y2: end.1, ms: tm.total(style) });
                    }
                    for m in &mods {
                        let m = m.clone();
                        self.input(move |b| b.key_down(&m)).await?;
                    }
                    let r = self.drag_once(a0, to_pt, &way, style, &tm, bt, kind, label, cursor, ctx).await;
                    for m in mods.iter().rev() {
                        let m = m.clone();
                        let _ = self.input(move |b| b.key_up(&m)).await;
                    }
                    let end = r?;
                    if cursor {
                        *self.cursor_at.lock() = Some(end);
                    }
                    self.control.check()?;
                    let o = SettleOpts { quiet_ms: 420.0, max_ms: 2600.0, stable_ms: 160.0, loading_ms: 1200.0, min_blocks: tune::DIFF_MIN_BLOCKS, ..Default::default() };
                    let st = self.settle_at(base.clone(), o, Some(end)).await;
                    let nothing = st.as_ref().is_some_and(|s| s.frames > 0 && !s.changed && !s.touched);
                    done.settle = st;
                    if !nothing || a.exact || slow {
                        break;
                    }
                    log::info!("drag: nothing changed on the screen; once more, slower");
                }
                if tries > 1 {
                    done.extra.insert("tries".into(), json!(tries));
                }
                return Ok(done);
            }
            "type" => {
                if let Some((x, y)) = pt {
                    if cursor {
                        self.overlay.click_fx(x, y, CursorKind::Click);
                    }
                    self.input(move |b| b.click(x, y, MouseButton::Left, 1)).await?;
                    // a web field takes the focus a frame after the click (v1.2: 30 → 60 ms)
                    tokio::time::sleep(Duration::from_millis(60)).await;
                }
                if cursor {
                    let (cx, cy) = pt.or(*self.cursor_at.lock()).unwrap_or_else(|| self.backend.cursor_pos());
                    self.overlay.fx(Fx::Caret { x: cx, y: cy, on: true });
                }
                done.act_at = at(ctx);
                // v1.2: type, check that the words really are in a text field, then Enter —
                // 1.1 could press Enter on a search box that never got the text
                let mut body = a.clone();
                body.enter = false;
                let r = self.type_text(&body).await;
                let r = match r {
                    Ok(()) => {
                        // an empty value says nothing (Discord and web chats report theirs late):
                        // 1.2 told the model `the field now holds ""` for text that was there
                        if let Some(v) = self.check_typed(a, pt).await?.filter(|v| !v.is_empty()) {
                            done.extra.insert("field".into(), json!(v));
                        }
                        if a.enter {
                            self.control.check()?;
                            // autocompletes catch up before the submit
                            tokio::time::sleep(Duration::from_millis(70)).await;
                            self.input(|b| b.key_combo("enter")).await
                        } else {
                            Ok(())
                        }
                    }
                    e => e,
                };
                if cursor {
                    self.overlay.fx(Fx::Caret { x: 0, y: 0, on: false });
                }
                r?;
            }
            "key" => {
                let (keys, rep, hold) = (a.keys.clone(), a.repeat, a.hold_ms);
                let c = self.control.clone();
                done.act_at = at(ctx);
                self.input(move |b| {
                    if hold > 0 {
                        let parts: Vec<&str> = keys.split('+').filter(|k| !k.is_empty()).collect();
                        for k in &parts {
                            b.key_down(k)?;
                        }
                        std::thread::sleep(Duration::from_millis(hold as u64));
                        for k in parts.iter().rev() {
                            let _ = b.key_up(k);
                        }
                        return Ok(());
                    }
                    for i in 0..rep {
                        if c.should_abort() {
                            break;
                        }
                        b.key_combo(&keys)?;
                        if rep > 1 && i + 1 < rep {
                            std::thread::sleep(Duration::from_millis(28));
                        }
                    }
                    Ok(())
                })
                .await?;
            }
            "scroll" => {
                let (x, y) = match pt {
                    Some(p) => p,
                    None => self.backend.cursor_pos(),
                };
                let n = a.amount as i32;
                let dir = match a.direction {
                    "up" => Dir::Up,
                    "left" => Dir::Left,
                    "right" => Dir::Right,
                    _ => Dir::Down,
                };
                if cursor {
                    self.overlay.fx(Fx::Scroll { x, y, dir });
                }
                let (unit, human) = (a.unit, p.real_mouse);
                let (sx, sy) = match dir {
                    Dir::Up => (0, 1),
                    Dir::Down => (0, -1),
                    Dir::Left => (-1, 0),
                    Dir::Right => (1, 0),
                };
                done.act_at = at(ctx);
                let c = self.control.clone();
                let mods = a.modifiers.clone();
                self.input(move |b| {
                    for m in &mods {
                        b.key_down(m)?;
                    }
                    let r = match unit {
                        "page" if sy != 0 => {
                            let k = if sy > 0 { "pageup" } else { "pagedown" };
                            (|| {
                                b.mouse_move(x, y)?;
                                for _ in 0..n {
                                    b.key_combo(k)?;
                                    std::thread::sleep(Duration::from_millis(40));
                                }
                                Ok(())
                            })()
                        }
                        "line" => {
                            let per = 120 / b.wheel_lines().clamp(1, 120) as i32;
                            b.wheel(x, y, sx * per * n, sy * per * n)
                        }
                        _ => {
                            let notches = if unit == "page" { n * 5 } else { n };
                            if human && notches > 1 {
                                // one notch at a time, like a finger on the wheel
                                (|| {
                                    for _ in 0..notches {
                                        if c.should_abort() {
                                            break;
                                        }
                                        b.wheel(x, y, sx * 120, sy * 120)?;
                                        std::thread::sleep(Duration::from_millis(14));
                                    }
                                    Ok(())
                                })()
                            } else {
                                b.scroll(x, y, sx * notches, sy * notches)
                            }
                        }
                    };
                    for m in mods.iter().rev() {
                        let _ = b.key_up(m);
                    }
                    r
                })
                .await?;
                done.settle = self.settle(base, Some(150.0), Some(1200.0), None).await;
                return Ok(done);
            }
            "wait" => {
                match a.until {
                    "change" => {
                        let ms = a.ms as f64;
                        done.settle = self.settle(base, Some(ms), Some(ms + 1500.0), Some(120.0)).await;
                    }
                    "text" | "gone" => return self.wait_for_text(&a.text, a.until == "gone", a.ms, a.patient).await,
                    _ if a.ms > 450 => {
                        // v1.1: "wait 3000" after every click was the agent's habit (2–4 s per
                        // step): wait until the page has changed and settled instead, at most ms
                        let ms = a.ms as f64;
                        done.settle = self.settle(base, Some(ms.min(1100.0)), Some(ms), Some(300.0)).await;
                    }
                    _ => {
                        let end = Instant::now() + Duration::from_millis(a.ms as u64);
                        while Instant::now() < end {
                            self.control.check()?;
                            let left = end.saturating_duration_since(Instant::now());
                            tokio::time::sleep(left.min(Duration::from_millis(50))).await;
                        }
                    }
                }
                return Ok(done);
            }
            "clipboard" => {
                done.act_at = at(ctx);
                if a.op == "set" {
                    let text = a.text.clone();
                    self.input(move |b| b.clipboard_set(&text)).await?;
                } else {
                    let txt = self.input(|b| b.clipboard_get()).await?;
                    let n = txt.chars().count();
                    let shown: String = txt.chars().take(4000).collect();
                    done.extra.insert("text".into(), json!(shown));
                    if n > 4000 {
                        done.extra.insert("truncated".into(), json!(n));
                    }
                }
                return Ok(done);
            }
            "window" | "focus" => {
                let (x, y, w, h) = a.rect.unwrap_or((f64::NAN, f64::NAN, 0.0, 0.0));
                if let (Some(n), "move", true) = (a.monitor, a.op, x.is_nan() || y.is_nan()) {
                    done.act_at = at(ctx);
                    let w = self.to_monitor(self.window_sel(a), n).await.map_err(ExecErr::Act)?;
                    done.extra.insert("window".into(), json!(w.title));
                    done.extra.insert("monitor".into(), json!(n));
                    return Ok(done);
                }
                let op = match (t, a.op) {
                    ("focus", _) | (_, "focus") => WinOp::Focus,
                    (_, "minimize") => WinOp::Minimize,
                    (_, "maximize") => WinOp::Maximize,
                    (_, "restore") => WinOp::Restore,
                    (_, "close") => WinOp::Close,
                    (_, "move") | (_, "resize") => {
                        let space = match a.monitor {
                            Some(n) => self.space_of(n).map_err(ExecErr::Act)?,
                            None => ctx.obs.as_ref().map(|o| o.space).unwrap_or_else(|| self.default_space()),
                        };
                        let (sx, sy) = if x.is_nan() || y.is_nan() { (i32::MIN, i32::MIN) } else { space.to_screen(x, y) };
                        let (sw, sh) = if w > 0.0 && h > 0.0 {
                            let (x2, y2) = space.to_screen(x.max(0.0) + w, y.max(0.0) + h);
                            let (x1, y1) = space.to_screen(x.max(0.0), y.max(0.0));
                            ((x2 - x1).max(1), (y2 - y1).max(1))
                        } else {
                            (0, 0)
                        };
                        WinOp::Place(Rect::new(sx, sy, sw, sh))
                    }
                    _ => WinOp::Focus,
                };
                let sel = self.window_sel(a);
                done.act_at = at(ctx);
                let r = self.uia_call(move |b| b.window_op(&sel, op)).await?;
                match r {
                    Some(w) => {
                        done.extra.insert("window".into(), json!(w.title));
                        done.extra.insert("pid".into(), json!(w.pid));
                    }
                    None => {
                        let who = if a.pid > 0 { format!("pid {}", a.pid) } else { crate::util::py_repr(&a.window) };
                        return Err(ExecErr::Act(format!("no open window matches {who}")));
                    }
                }
                if op == WinOp::Focus {
                    tokio::time::sleep(Duration::from_millis(60)).await;
                }
            }
            "launch" => {
                let app = a.app.trim().to_string();
                let low = app.to_lowercase();
                let name = app.clone();
                let direct = low.starts_with("http://")
                    || low.starts_with("https://")
                    || low.starts_with("ms-settings:")
                    || low.starts_with("mailto:")
                    || low.contains(":\\")
                    || low.starts_with("\\\\")
                    || [".exe", ".lnk", ".msc", ".txt", ".pdf", ".png", ".jpg", ".docx", ".xlsx"].iter().any(|e| low.ends_with(e));
                done.act_at = at(ctx);
                // outside Windows: a path or an address is opened, an installed app started — there is
                // no menu to type its name into
                let (direct, app) = if self.os().windows() { (direct, app) } else { self.launch_elsewhere(&app).await? };
                if direct {
                    let id = app.strip_prefix(APP_ID).map(str::to_string);
                    // an app that is in front already gets no new window: nothing to wait for
                    let there = before.clone().filter(|w| {
                        let n = crate::quick::fold(&name);
                        id.is_some() && (crate::quick::hits(&crate::os::stem(&w.process), &n) || crate::quick::hits(&crate::quick::fold(&w.title), &n))
                    });
                    let b = self.backend.clone();
                    match self.uia.run(move || match id {
                        Some(id) => b.launch(&id),
                        None => b.shell_open(&app),
                    }).await {
                        Ok(Ok(())) => {}
                        Ok(Err(e)) => return Err(ExecErr::Act(format!("{e:#}"))),
                        Err(e) => return Err(ExecErr::Act(format!("{e:#}"))),
                    }
                    if let Some(w) = there {
                        done.settle = self.settle(base, Some(400.0), Some(1500.0), Some(160.0)).await;
                        done.extra.insert("opened".into(), json!(w.title));
                    } else if let Some(w) = before {
                        match self.wait_opened(&w, &name, 6000).await? {
                            Some(title) => {
                                done.extra.insert("opened".into(), json!(title));
                                done.extra.insert("changed".into(), json!(true));
                            }
                            None => {
                                done.extra.insert("opened".into(), json!(""));
                            }
                        }
                    } else {
                        done.settle = self.settle(base, Some(1500.0), Some(6000.0), Some(250.0)).await;
                    }
                    return Ok(done);
                }
                // Start menu search, like a person would (no shell commands)
                self.input(|b| b.key_combo("win")).await?;
                self.settle(base, Some(600.0), Some(1500.0), Some(120.0)).await;
                self.control.check()?;
                self.input(move |b| b.type_text(&app, TypeMode::Keys)).await?;
                let mid = self.capture_fp().await;
                self.settle(mid, Some(500.0), Some(2000.0), Some(200.0)).await;
                self.control.check()?;
                let base2 = self.capture_fp().await;
                self.input(|b| b.key_combo("enter")).await?;
                if let Some(w) = before {
                    // v1.5: until its window stands — the fixed waits took 5 s for a console that
                    // was there after one, and a slow program was not there yet when they ended
                    match self.wait_opened(&w, &name, 6500).await? {
                        Some(title) => {
                            done.extra.insert("opened".into(), json!(title));
                            done.extra.insert("changed".into(), json!(true));
                        }
                        None => {
                            done.extra.insert("opened".into(), json!(""));
                        }
                    }
                } else {
                    done.settle = self.settle(base2, Some(1500.0), Some(6000.0), Some(250.0)).await;
                }
                return Ok(done);
            }
            other => return Err(ExecErr::Act(format!("unsupported action {other}"))),
        }
        // Enter (a search, an address, a form) and clicks often load a page: wait for it here, so
        // the agent sees the result and needs no `wait` of its own (v1.1)
        let d = SettleOpts { min_blocks: tune::DIFF_MIN_BLOCKS, ..Default::default() };
        let o = if ctx.next_done {
            // the task ends here: only see that something happened (v1.3: 3 s → 0.1–0.4 s)
            SettleOpts { first_change: true, quiet_ms: if enter { 500.0 } else { 350.0 }, max_ms: 700.0, ..d }
        } else if field && ctx.next_type {
            SettleOpts { first_change: true, quiet_ms: 130.0, max_ms: 260.0, ..d }
        } else if enter {
            SettleOpts { quiet_ms: 650.0, max_ms: 4000.0, stable_ms: 260.0, loading_ms: 2000.0, ..d }
        } else if t == "click" {
            SettleOpts { quiet_ms: 260.0, max_ms: 2600.0, stable_ms: 140.0, loading_ms: 1200.0, ..d }
        } else {
            d
        };
        done.settle = self.settle_at(base, o, pt).await;
        if let Some(w) = web {
            if !self.refilled(page.as_ref(), &w, &mut done).await {
                self.page_follows(&w, a, enter, &mut done).await;
            }
        }
        // v1.5: a double-click (Enter) on a file or a desktop icon starts a program: the view used
        // to come back with only the icon selected, and the agent opened it a second time
        if let Some(w) = before.filter(|w| !ctx.next_done && crate::os::is_files(&w.process)) {
            if t == "key" && !self.on_an_item().await {
                return Ok(done);
            }
            match self.wait_opened(&w, "", 3000).await? {
                Some(title) => done.extra.insert("opened".into(), json!(title)),
                None => done.extra.insert("opened".into(), json!("")),
            };
        }
        Ok(done)
    }

    /// v2.0: the old page is gone, the next one is not drawn yet: wait for it. True when that was so.
    async fn refilled(&self, was: Option<&Fingerprint>, w: &WindowInfo, done: &mut Done) -> bool {
        let Some(was) = was else { return false };
        let (t0, screen) = (Instant::now(), { let r = self.here(); (r.w as u32, r.h as u32) });
        let mut blank = false;
        while let Some(now) = self.capture_fp().await {
            if !crate::frames::emptied(was, &now, w.rect, screen) {
                break;
            }
            // that window was closed, or another one came: nothing to fill
            if !blank {
                let b = self.backend.clone();
                let front = tokio::task::spawn_blocking(move || b.front()).await.ok().flatten();
                if front.is_none_or(|f| f.hwnd != w.hwnd) {
                    break;
                }
            }
            blank = true;
            if t0.elapsed() > Duration::from_millis(2600) || self.control.should_abort() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        if blank {
            self.calm(130, 900).await;
            let ms = t0.elapsed().as_millis();
            log::info!("page: it was empty; the next one came after {ms} ms");
            if let Some(d) = done.settle.as_mut() {
                d.changed = true;
                d.ms += ms as f64;
            }
        }
        blank
    }

    /// v1.9: the page an address or a click leads to. Enter behind
    /// "youtube.com/@…/videos" came back with the old page (only the address had changed), a click on
    /// an artist in Spotify with the search it was on; the agent then worked on what was no longer
    /// there, or did the step again.
    async fn page_follows(&self, w: &WindowInfo, a: &Action, enter: bool, done: &mut Done) {
        let typed = a.text.trim();
        let address = a.kind == "type" && enter && typed.contains('.') && !typed.contains(' ');
        let small = done.settle.as_ref().is_none_or(|s| s.change < 0.03);
        if address {
            // the new page has another title (unless it is the same page again)
            if !self.wait_title(&w.title, 3000).await {
                return;
            }
        } else if (a.kind == "click" && a.button == "left" && a.modifiers.is_empty()) || enter {
            if !small {
                return;
            }
        } else {
            return;
        }
        // only a flicker so far (a hover, a pressed button), or nothing: the page may still be on its
        // way. Half a second here is cheap: a look at the old page costs the agent a whole turn.
        let nothing = done.settle.as_ref().is_none_or(|s| !s.changed);
        let mid = self.capture_fp().await;
        let o = SettleOpts { quiet_ms: if address || nothing { 850.0 } else { 550.0 }, max_ms: 2200.0, stable_ms: 200.0, loading_ms: 1100.0, min_blocks: 24.max(tune::DIFF_MIN_BLOCKS), ..Default::default() };
        if let Some(s) = self.settle_at(mid, o, None).await {
            if s.changed {
                log::info!("page: it came {} ms after the first change", s.ms.round());
            }
            if let Some(d) = done.settle.as_mut() {
                d.changed |= s.changed;
                d.change = d.change.max(s.change);
                d.ms += s.ms;
            }
        }
    }

    /// The keyboard focus is on a file, a folder, a list row.
    async fn on_an_item(&self) -> bool {
        let b = self.backend.clone();
        let f = self.uia.run(move || b.focused_element()).await.ok().flatten();
        f.is_some_and(|f| matches!(f.role.as_str(), "listitem" | "dataitem" | "treeitem"))
    }

    /// Type `a.text` (+ clear / enter) in the chosen mode.
    /// v1.2: after `type`: is the text in the focused field? If the focus is not on a text
    /// field, or the field lacks the text, click the target again and retype it once.
    /// Returns the field's value (for the result line) when it could be read.
    async fn check_typed(&self, a: &Action, pt: Option<(i32, i32)>) -> Result<Option<String>, ExecErr> {
        let want = crate::quick::fold(a.text.trim());
        if want.is_empty() || want.chars().count() > 180 || a.text.contains('\n') {
            return Ok(None);
        }
        let b = self.backend.clone();
        let Some(f) = self.uia.run(move || b.focused_element()).await.ok().flatten() else { return Ok(None) };
        if f.is_password {
            return Ok(None);
        }
        let short_field = matches!(f.role.as_str(), "edit" | "combobox");
        let value = |e: &phase_types::Element| e.value.trim().chars().take(120).collect::<String>();
        if short_field && crate::quick::fold(&f.value).contains(&want) {
            return Ok(Some(value(&f)));
        }
        let Some((x, y)) = pt else {
            return Ok(short_field.then(|| value(&f)));
        };
        // retype only when it surely did not land: the focus is on a button / link / item (the
        // click did not reach the field), or a one-line field near the click holds other words
        let on_control = matches!(
            f.role.as_str(),
            "button" | "hyperlink" | "link" | "listitem" | "menuitem" | "tabitem" | "checkbox" | "radiobutton" | "image" | "splitbutton"
        );
        let wrong_words = short_field
            && !f.value.is_empty()
            && f.value.chars().count() < 190
            && f.rect.contains(x, y);
        if !(on_control || wrong_words) {
            return Ok(short_field.then(|| value(&f)));
        }
        log::info!(
            "type: text not in the field (focus: {} {:?}, value {:?}) — clicking it and typing again",
            f.role,
            f.name.chars().take(40).collect::<String>(),
            f.value.chars().take(40).collect::<String>()
        );
        self.control.check()?;
        self.input(move |b| b.click(x, y, MouseButton::Left, 1)).await?;
        tokio::time::sleep(Duration::from_millis(90)).await;
        if wrong_words {
            let all = self.own_keys("ctrl+a").unwrap_or_default();
            self.input(move |b| b.key_combo(&all)).await?;
        }
        let mut body = a.clone();
        body.enter = false;
        body.clear = false;
        self.type_text(&body).await?;
        let b = self.backend.clone();
        let g = self.uia.run(move || b.focused_element()).await.ok().flatten();
        Ok(g.filter(|g| matches!(g.role.as_str(), "edit" | "combobox")).map(|g| value(&g)))
    }

    async fn type_text(&self, a: &Action) -> Result<(), ExecErr> {
        if a.clear {
            let empty = a.text.is_empty();
            let all = self.own_keys("ctrl+a").unwrap_or_default();
            self.input(move |b| {
                b.key_combo(&all)?;
                if empty {
                    b.key_combo("delete")?;
                }
                Ok(())
            })
            .await?;
        }
        if !a.text.is_empty() {
            self.control.check()?;
            let text = a.text.clone();
            let mode = match a.type_mode {
                "paste" => "paste",
                "keys" => "keys",
                "human" => "human",
                _ if text.chars().count() > tune::PASTE_THRESHOLD || text.contains('\n') => "paste",
                _ => "keys",
            };
            match mode {
                "human" => {
                    let delays = human_key_delays(&text, text.len() as u64 * 2654435761 + 17);
                    let c = self.control.clone();
                    self.input(move |b| {
                        let mut buf = [0u8; 4];
                        for (ch, d) in text.chars().zip(delays) {
                            if c.should_abort() {
                                break;
                            }
                            b.type_text(ch.encode_utf8(&mut buf), TypeMode::Keys)?;
                            std::thread::sleep(Duration::from_millis(d));
                        }
                        Ok(())
                    })
                    .await?;
                }
                m => {
                    let tm = if m == "paste" { TypeMode::Paste } else { TypeMode::Keys };
                    self.input(move |b| b.type_text(&text, tm)).await?;
                }
            }
        }
        if a.enter {
            self.control.check()?;
            self.input(|b| b.key_combo("enter")).await?;
        }
        Ok(())
    }

    /// Ask the user: confirmation card in the UI (app) or a topmost message box (standalone).
    pub(crate) async fn confirm(&self, label: &str, reason: &str, action: Option<&Action>, el: Option<&El>) -> bool {
        let id = crate::util::short_id();
        let was_active = self.control.active();
        self.control.set_active(false); // using the mouse to answer is not a takeover
        self.emit("confirm_request", json!({"id": id, "label": label, "reason": reason}));
        let timeout = Duration::from_secs(tune::CONFIRM_TIMEOUT_S);
        let ok = if self.ui_attached {
            let (tx, rx) = tokio::sync::oneshot::channel();
            self.pending.lock().insert(
                id.clone(),
                PendingConfirm { tx, action: action.cloned().unwrap_or_else(|| normalize_action(&json!({"type": "wait"})).unwrap()), el: el.cloned() },
            );
            let r = tokio::time::timeout(timeout, rx).await;
            self.pending.lock().remove(&id);
            matches!(r, Ok(Ok(true)))
        } else {
            let text = self.m(
                &format!("The agent wants to do this:\n\n{label}\n\nWhy I'm asking: {reason}\n\nAllow it?"),
                &format!("Ajan şunu yapmak istiyor:\n\n{label}\n\nNeden soruyorum: {reason}\n\nİzin veriyor musun?"),
            );
            let title = self.m("phase — confirmation needed", "phase — onay gerekli");
            let b = self.backend.clone();
            tokio::task::spawn_blocking(move || b.confirm_box(&title, &text, tune::CONFIRM_TIMEOUT_S as u32))
                .await
                .unwrap_or(false)
        };
        if was_active && !self.control.stopped() {
            self.control.set_active(true);
        }
        self.emit("confirm_result", json!({"id": id, "allowed": ok}));
        if ok && self.ui_attached {
            // the bar took the focus when the user clicked "Allow": give it back to the working window
            let win = self.last_obs.lock().as_ref().map(|o| o.snap.active_window.clone()).unwrap_or_default();
            if !win.is_empty() {
                let b = self.backend.clone();
                let _ = self.uia.run(move || b.focus_window(&win)).await;
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
        }
        ok
    }

    /// Answer to a `confirm_request` coming from the UI.
    pub(crate) fn confirm_reply(&self, id: &str, allow: bool, always: bool) {
        let item = self.pending.lock().remove(id);
        if let Some(p) = item {
            if allow && always {
                self.safety.lock().remember_allow(&p.action, p.el.as_ref());
            }
            let _ = p.tx.send(allow);
        }
    }
}


/// Per-action result lines (v0.3 format, plus what new actions return).
pub fn results_text(actions: &[Value], results: &[Value]) -> String {
    let mut lines = Vec::new();
    for (i, r) in results.iter().enumerate() {
        let n = i + 1;
        let kind = actions
            .get(i)
            .and_then(|a| a.as_object())
            .map(|o| o.get("type").map(as_text).unwrap_or_else(|| "?".into()))
            .unwrap_or_else(|| "?".into());
        let st = r.get("status").and_then(|s| s.as_str()).unwrap_or("");
        match st {
            "ok" => {
                let mut extra = match r.get("changed").and_then(|c| c.as_bool()) {
                    Some(true) => " screen changed".to_string(),
                    Some(false) => " no visible change".to_string(),
                    None => String::new(),
                };
                if r["kind"] == "drag" && r["changed"] == false && r["touched"] == false {
                    extra = " nothing moved (tried twice): grab the item at its icon, title or drag handle, or use cut and paste (ctrl+x / ctrl+v)".into();
                }
                if let Some(ms) = r.get("after_ms").and_then(|v| v.as_u64()) {
                    let found = r.get("found").and_then(|v| v.as_bool()).unwrap_or(true);
                    extra += &format!(" {} after {ms} ms", if found { "found" } else { "gone" });
                }
                match r.get("opened").and_then(|v| v.as_str()) {
                    Some("") => extra += " — no new window yet; the program may still be starting: do not open it again, look with wait {text}",
                    Some(w) => extra += &format!(" opened {}", crate::util::py_repr(w)),
                    None => {}
                }
                if let Some(p) = r.get("saved").and_then(|v| v.as_str()) {
                    extra += &format!(" saved {p}{}", if r["copied"] == true { ", also on the clipboard" } else { "" });
                }
                if let (true, Some(t)) = (r["type"] == "repeat" || r["type"] == "look", r.get("note").and_then(|v| v.as_str())) {
                    extra += &format!(" — {t}");
                }
                if let Some(w) = r.get("window").and_then(|v| v.as_str()) {
                    extra += &format!(" → {}", crate::util::py_repr(w));
                }
                if let Some(o) = r.get("on").and_then(|v| v.as_str()) {
                    extra += &format!(" (on “{o}”)");
                }
                if let Some(f) = r.get("field").and_then(|v| v.as_str()) {
                    extra += &format!(" (the field now holds {})", serde_json::to_string(f).unwrap_or_default());
                }
                if let Some(t) = r.get("text").and_then(|v| v.as_str()) {
                    extra += &format!(" clipboard text: {}", serde_json::to_string(t).unwrap_or_default());
                    if let Some(total) = r.get("truncated").and_then(|v| v.as_u64()) {
                        extra += &format!(" (first 4000 of {total} chars)");
                    }
                }
                lines.push(format!("{n}. {kind}: ok{extra}"));
            }
            "skipped" => lines.push(format!("{n}. {kind}: skipped ({})", r.get("reason").map(as_text).unwrap_or_default())),
            _ => {
                let why = r.get("error").or_else(|| r.get("reason")).map(as_text).unwrap_or_default();
                lines.push(format!("{n}. {kind}: {} — {why}", st.to_uppercase()));
            }
        }
    }
    if lines.is_empty() {
        "(no actions)".into()
    } else {
        lines.join("\n")
    }
}

/// Compact timing trace of a batch (for `act` with `trace: true`; used by `phase-cli demo`).
pub fn trace_line(results: &[Value]) -> String {
    let keys = ["kind", "status", "t", "glide", "lock", "act_at", "ms", "real_mouse"];
    let rows: Vec<Value> = results
        .iter()
        .map(|r| {
            let mut m = Map::new();
            for k in keys {
                if let Some(v) = r.get(k) {
                    m.insert(k.into(), v.clone());
                }
            }
            Value::Object(m)
        })
        .collect();
    format!("TRACE {}", Value::Array(rows))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn human_typing_rhythm() {
        let d = human_key_delays("Merhaba dünya, nasılsın?", 7);
        assert_eq!(d.len(), "Merhaba dünya, nasılsın?".chars().count());
        let avg = d.iter().sum::<u64>() as f64 / d.len() as f64;
        assert!((40.0..90.0).contains(&avg), "avg {avg}");
        assert!(d.iter().collect::<std::collections::HashSet<_>>().len() > 5, "jittered");
        let long: String = "a".repeat(300);
        let dl = human_key_delays(&long, 7);
        assert!(dl.iter().sum::<u64>() < 300 * 30);
    }

    #[test]
    fn result_lines_show_new_fields() {
        let acts = vec![json!({"type": "clipboard"}), json!({"type": "wait"}), json!({"type": "window"})];
        let res = vec![
            json!({"status": "ok", "text": "Çay \"2\""}),
            json!({"status": "ok", "found": true, "after_ms": 420}),
            json!({"status": "ok", "window": "Adsız - Not Defteri"}),
        ];
        let s = results_text(&acts, &res);
        assert!(s.contains("clipboard text: \"Çay \\\"2\\\"\""), "{s}");
        assert!(s.contains("found after 420 ms"));
        assert!(s.contains("→ 'Adsız - Not Defteri'"));
        let tr = trace_line(&[json!({"status": "ok", "kind": "click", "t": 3, "glide": 180, "lock": 60, "act_at": 250, "ms": 400, "x": 1})]);
        assert!(tr.starts_with("TRACE [{") && tr.contains("\"glide\":180") && !tr.contains("\"x\""));
    }
}
