//! The agent cursor and its action feedback: what is drawn, when, and how it moves. The windows
//! themselves come from the platform ([`Desk`], [`Surface`]): layered windows on Windows, ARGB
//! windows on X11, Core Animation layers on macOS. One thread owns every surface; other threads
//! post commands (non-blocking) and wake it.
//!
//! Layers: pointer · its label · 2 click pulses · target outline · caret glow · scroll chevrons ·
//! drag path · 4 viewfinder corners · 3 highlights · 4 edge strips · notes · running words · clock.
//!
//! v1.5: while something moves the thread draws one frame per frame of the display instead of
//! waking every 8 ms — a beat against 60 Hz that showed as a stutter —, at a raised priority; the
//! pointer itself is drawn anew for every frame (see [`crate::pointer`]).

use crate::geom::bubble_flip;
use crate::lyric::{Lyric, Pace, TextMask};
use crate::pointer::{Feel, Pointer, Pose, Travel};
use crate::render::{self, Fonts, Side, Sprite};
use parking_lot::Mutex;
use phase_types::{CursorKind, Dir, Fx, NoteShape, Overlay, Rect, TimeShow};
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tiny_skia::Pixmap;

/// One click-through, always-on-top picture on the screen. Used from the stage's thread only.
pub trait Surface {
    /// The window's handle (0 = none of its own).
    fn id(&self) -> isize;
    /// Premultiplied BGRA rows (w × h), their place and their opacity — all in one step, so a
    /// frame is never seen half-way.
    fn put(&mut self, data: &[u8], w: u32, h: u32, x: i32, y: i32, alpha: u8) -> bool;
    /// The same picture somewhere else.
    fn place(&mut self, x: i32, y: i32);
    /// The same picture with another opacity.
    fn fade(&mut self, alpha: u8);
    fn show(&mut self);
    /// Above everything again (another topmost window may have come up meanwhile).
    fn raise(&mut self);
    fn hide(&mut self);
}

/// What the stage needs to know about the desktop. Made and used on the stage's thread.
pub trait Desk {
    fn surface(&mut self) -> Option<Box<dyn Surface>>;
    /// Display scale at a point (1.0 = 96 dpi).
    fn scale_at(&self, x: i32, y: i32) -> f32;
    fn cursor_pos(&self) -> (i32, i32);
    fn work_area(&self, x: i32, y: i32) -> Rect;
    fn monitor_rect(&self, x: i32, y: i32) -> Rect;
    /// The text caret of the window in front, if the system knows it.
    fn caret(&self) -> Option<Rect> {
        None
    }
    fn local_hm(&self) -> (u32, u32);
    /// A word drawn by the system itself, for scripts the stage's own fonts do not have.
    fn text(&self, text: &str, px: f32) -> TextMask;
    /// Handle what the window system sent. false = the desktop is going away.
    fn pump(&mut self) -> bool {
        true
    }
    /// Wait for the next frame of the display.
    fn next_frame(&mut self);
    /// Sleep until the waker given to [`Stage::start`] is called, something arrives, or `d` is over.
    fn wait(&mut self, d: Option<Duration>);
    /// Something moves (precise timers wanted) or everything rests.
    fn moving(&mut self, _on: bool) {}
}

/// "the next frame of the display", whatever its rate
const FRAME: Duration = Duration::from_millis(8);
const PULSE_FRAMES: usize = 30;
const PULSE_MS: u64 = 460;
/// Second pulse of a double-click.
const DOUBLE_GAP_MS: u64 = 110;
const PRESS_MS: u64 = 90;
const FADE_IN_MS: u64 = 120;
const FADE_OUT_MS: u64 = 180;
const LOCK_MAX_MS: u64 = 900;
const SNAP_MS: u64 = 620;
/// A drag path is only drawn when its picture is small (a full-screen one took 8 MB per step).
const PATH_MAX_PX: i64 = 420_000;
const CHEVRON_FRAMES: usize = 26;
const CHEVRON_MS: u64 = 520;
const PATH_HOLD_MS: u64 = 380;
const HIGHLIGHTS: usize = 3;
/// On-screen notes ("show me").
const NOTES: usize = 4;
const NOTE_DRAW_MS: u64 = 520;
const NOTE_FRAME: Duration = Duration::from_millis(16);

enum Cmd {
    Glide { x: i32, y: i32, ms: u32, kind: CursorKind, label: String },
    Click { x: i32, y: i32, kind: CursorKind },
    Highlight { rect: Rect, label: String, ms: u32 },
    Working(bool),
    HideCursor,
    Fx(Fx),
    Quit,
}

/// `phase_types::Overlay`, drawn on the surfaces of a [`Desk`].
pub struct Stage {
    tx: Mutex<Sender<Cmd>>,
    wake: Box<dyn Fn() + Send + Sync>,
    ids: Vec<isize>,
}

impl Stage {
    /// Start the thread; `desk` is made on it. Fails if the surfaces cannot be created.
    pub fn start(desk: impl FnOnce() -> Result<Box<dyn Desk>, String> + Send + 'static, wake: Box<dyn Fn() + Send + Sync>) -> anyhow::Result<Arc<Stage>> {
        let (tx, rx) = channel::<Cmd>();
        let (ready_tx, ready_rx) = channel::<Result<Vec<isize>, String>>();
        std::thread::Builder::new().name("phase-overlay".into()).spawn(move || match desk() {
            Ok(d) => run(d, rx, ready_tx),
            Err(e) => {
                let _ = ready_tx.send(Err(e));
            }
        })?;
        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(ids)) => Ok(Arc::new(Stage { tx: Mutex::new(tx), wake, ids })),
            Ok(Err(e)) => anyhow::bail!("overlay: {e}"),
            Err(_) => anyhow::bail!("overlay thread did not start in 5 s"),
        }
    }

    fn post(&self, c: Cmd) {
        let _ = self.tx.lock().send(c);
        (self.wake)();
    }

    /// Take everything off the screen and end the thread.
    pub fn shutdown(&self) {
        self.post(Cmd::Quit);
    }
}

impl Overlay for Stage {
    fn glide_to(&self, x: i32, y: i32, ms: u32, kind: CursorKind, label: &str) {
        self.post(Cmd::Glide { x, y, ms, kind, label: label.to_string() });
    }
    fn click_fx(&self, x: i32, y: i32, kind: CursorKind) {
        self.post(Cmd::Click { x, y, kind });
    }
    fn highlight(&self, rect: Rect, label: &str, ms: u32) {
        self.post(Cmd::Highlight { rect, label: label.to_string(), ms });
    }
    fn set_working(&self, on: bool) {
        self.post(Cmd::Working(on));
    }
    fn hide_cursor(&self) {
        self.post(Cmd::HideCursor);
    }
    fn hwnds(&self) -> Vec<isize> {
        self.ids.clone()
    }
    fn fx(&self, fx: Fx) {
        self.post(Cmd::Fx(fx));
    }
}

// ───────────────────────────── a surface and what is on it ─────────────────────────────

struct Layer {
    s: Box<dyn Surface>,
    size: (i32, i32),
    pos: (i32, i32),
    alpha: u8,
    visible: bool,
}

impl Layer {
    fn new(s: Box<dyn Surface>) -> Layer {
        Layer { s, size: (0, 0), pos: (0, 0), alpha: 255, visible: false }
    }

    /// Upload a pixmap and place its top-left at (x, y).
    fn set_image(&mut self, pix: &Pixmap, x: i32, y: i32, alpha: u8) {
        self.set_rows(&render::to_premul_bgra(pix), pix.width(), pix.height(), x, y, alpha);
    }

    fn set_rows(&mut self, data: &[u8], w: u32, h: u32, x: i32, y: i32, alpha: u8) {
        if data.len() < (w * h * 4) as usize || !self.s.put(data, w, h, x, y, alpha) {
            return;
        }
        self.size = (w as i32, h as i32);
        self.pos = (x, y);
        self.alpha = alpha;
        if !self.visible {
            self.s.show();
            self.visible = true;
        }
    }

    fn move_to(&mut self, x: i32, y: i32) {
        if (x, y) != self.pos {
            self.s.place(x, y);
            self.pos = (x, y);
        }
    }

    fn set_alpha(&mut self, a: u8) {
        if a != self.alpha && self.size.0 != 0 {
            self.s.fade(a);
            self.alpha = a;
        }
    }

    fn raise(&mut self) {
        if self.visible {
            self.s.raise();
        }
    }

    fn hide(&mut self) {
        if self.visible {
            self.s.hide();
            self.visible = false;
        }
    }
}

// ───────────────────────────── animation state ─────────────────────────────

struct Fade {
    from: f64,
    to: f64,
    start: Instant,
    dur: Duration,
    hide_at_end: bool,
}

impl Fade {
    fn new(from: f64, to: f64, now: Instant, ms: u64, hide_at_end: bool) -> Fade {
        Fade { from, to, start: now, dur: Duration::from_millis(ms), hide_at_end }
    }
    fn value(&self, now: Instant) -> (u8, bool) {
        let t = if self.dur.is_zero() { 1.0 } else { (now - self.start).as_secs_f64() / self.dur.as_secs_f64() };
        let t = t.clamp(0.0, 1.0);
        ((self.from + (self.to - self.from) * t).round().clamp(0.0, 255.0) as u8, t >= 1.0)
    }
}

struct CursorState {
    layer: Layer,
    pointer: Arc<Pointer>,
    pos: (f64, f64),
    /// where the last frame showed it
    drawn: Option<((f64, f64), Instant)>,
    shown: bool,
    travel: Option<(Travel, Instant)>,
    feel: Feel,
    fade: Option<Fade>,
    kind: CursorKind,
    label: String,
    flip: (bool, bool),
    /// the label's pill: its own window; (picture's key, offset from the tip)
    pill: Layer,
    pill_key: Option<(String, u8, (bool, bool))>,
    pill_off: (i32, i32),
    pressed_until: Option<Instant>,
    buf: Vec<u8>,
    acc: Vec<f32>,
}

/// The time of a frame: the display's rhythm with the jitter of waking up taken out.
#[derive(Default)]
struct Clock {
    last: Option<Instant>,
    period: f64,
}

impl Clock {
    fn frame(&mut self, now: Instant) -> Instant {
        let Some(l) = self.last else {
            self.last = Some(now);
            return now;
        };
        let gap = (now - l).as_secs_f64();
        if (0.003..0.045).contains(&gap) {
            self.period = if self.period == 0.0 { gap } else { self.period * 0.9 + gap * 0.1 };
        }
        let off = gap - self.period;
        let t = if self.period > 0.0 && off.abs() < self.period * 0.45 { l + Duration::from_secs_f64(self.period + off * 0.15) } else { now };
        self.last = Some(t);
        t
    }
    fn rest(&mut self) {
        self.last = None;
    }
}

/// A frame-sequence effect on its own layer (click pulse, chevrons).
struct Anim {
    layer: Layer,
    at: (i32, i32),
    start: Option<Instant>,
    frames: Arc<Vec<Sprite>>,
    shown_frame: usize,
    dur_ms: u64,
}

impl Anim {
    fn new(layer: Layer) -> Anim {
        Anim { layer, at: (0, 0), start: None, frames: Arc::new(Vec::new()), shown_frame: usize::MAX, dur_ms: 1 }
    }
    fn play(&mut self, frames: Arc<Vec<Sprite>>, at: (i32, i32), now: Instant, dur_ms: u64) {
        self.frames = frames;
        self.at = at;
        self.start = Some(now);
        self.shown_frame = usize::MAX;
        self.dur_ms = dur_ms.max(1);
    }
    /// Returns true while running.
    fn tick(&mut self, now: Instant) -> bool {
        let Some(start) = self.start else { return false };
        if now < start {
            return true;
        }
        let n = self.frames.len().max(1);
        let el = (now - start).as_millis() as u64;
        let idx = (el * n as u64 / self.dur_ms) as usize;
        if idx >= n || self.frames.is_empty() {
            self.layer.hide();
            self.start = None;
            return false;
        }
        if idx != self.shown_frame {
            let s = &self.frames[idx];
            self.layer.set_image(&s.pixmap, self.at.0 - s.hot.0, self.at.1 - s.hot.1, 255);
            self.shown_frame = idx;
        }
        true
    }
}

/// A single sprite that appears, lingers and fades (click dot).
struct Linger {
    layer: Layer,
    until: Option<Instant>,
    fade: Option<Fade>,
}

impl Linger {
    fn show(&mut self, s: &Sprite, at: (i32, i32), now: Instant, ms: u64) {
        self.layer.set_image(&s.pixmap, at.0 - s.hot.0, at.1 - s.hot.1, 0);
        self.fade = Some(Fade::new(0.0, 255.0, now, 90, false));
        self.until = Some(now + Duration::from_millis(ms));
    }
    fn hide_soon(&mut self, now: Instant, ms: u64) {
        if self.layer.visible && !self.fade.as_ref().is_some_and(|f| f.hide_at_end) {
            self.fade = Some(Fade::new(self.layer.alpha as f64, 0.0, now, ms, true));
            self.until = None;
        }
    }
    /// Returns the next wake-up need.
    fn tick(&mut self, now: Instant) -> Option<Duration> {
        if let Some(f) = &self.fade {
            let (a, done) = f.value(now);
            self.layer.set_alpha(a);
            if done {
                if f.hide_at_end {
                    self.layer.hide();
                    self.until = None;
                }
                self.fade = None;
            } else {
                return Some(FRAME);
            }
        }
        if let Some(u) = self.until {
            if now >= u {
                self.fade = Some(Fade::new(self.layer.alpha as f64, 0.0, now, 220, true));
                self.until = None;
                return Some(FRAME);
            }
            return Some(u - now);
        }
        None
    }
}

/// v1.5: the corners of a viewfinder closing in on what was photographed.
struct Snap {
    layers: Vec<Layer>,
    rect: Rect,
    start: Option<Instant>,
}

struct CaretState {
    layer: Layer,
    on: bool,
    at: (i32, i32),
    since: Instant,
    fade: Option<Fade>,
    sprite: Option<(i32, u32)>,
    hot: (i32, i32),
    polled: Option<Instant>,
}

struct PathState {
    layer: Layer,
    from: (i32, i32),
    to: (i32, i32),
    start: Option<Instant>,
    dur: Duration,
    rendered: Option<Instant>,
    done_at: Option<Instant>,
    fade: Option<Fade>,
}

struct Highlight {
    layer: Layer,
    until: Option<Instant>,
    fade: Option<Fade>,
    used: Instant,
}

struct Note {
    layer: Layer,
    shape: NoteShape,
    rect: Rect,
    label: String,
    scale: f32,
    /// drawing on: started at
    start: Option<Instant>,
    rendered: Option<Instant>,
    hold: Duration,
    until: Option<Instant>,
    fade: Option<Fade>,
    used: Instant,
    busy: bool,
}

/// An answer as running words, and the clock (phase 1).
struct Running {
    layer: Layer,
    text: Option<(Lyric, Pace)>,
    /// where its middle is
    at: (i32, i32),
    since: Instant,
    /// lines scrolled, and how fast
    top: (f64, f64),
    drawn: Option<(f64, f64)>,
    last: Instant,
    stay: Duration,
    done: Option<Instant>,
    fade: Option<Fade>,
    buf: Vec<u8>,
}

impl Running {
    fn now(&self, t: Instant) -> f64 {
        (t - self.since).as_secs_f64()
    }

    fn go(&mut self, now: Instant) {
        self.done = None;
        if self.layer.visible && !self.fade.as_ref().is_some_and(|f| f.hide_at_end) {
            self.fade = Some(Fade::new(self.layer.alpha as f64, 0.0, now, 260, true));
        }
    }

    fn tick(&mut self, now: Instant) -> Option<Duration> {
        let t = self.now(now);
        let dt = (now - self.last).as_secs_f64().clamp(0.001, 0.05);
        self.last = now;
        let mut busy = false;
        if let Some((l, pace)) = &self.text {
            let pos = pace.pos(l, t);
            // a soft spring to the line that is read
            let to = l.top_for(l.line_of(pos));
            let (x, v) = self.top;
            let k = 9.0;
            let a = k * k * (to - x) - 2.0 * k * v;
            let v = v + a * dt;
            let x = x + v * dt;
            self.top = if (to - x).abs() < 0.002 && v.abs() < 0.01 { (to, 0.0) } else { (x, v) };
            let want = (pos, self.top.0);
            if self.drawn != Some(want) {
                l.draw(pos, self.top.0, &mut self.buf);
                let (w, h) = l.size();
                let rise = ((1.0 - (t / 0.32).clamp(0.0, 1.0)).powi(3) * 12.0) as i32;
                self.layer.set_rows(&self.buf, w, h, self.at.0 - w as i32 / 2, self.at.1 - h as i32 / 2 + rise, self.layer.alpha);
                self.drawn = Some(want);
            }
            busy = pos < l.words() as f64 || self.top.1 != 0.0 || t < 0.4;
            if !busy && self.done.is_none() && self.fade.as_ref().is_none_or(|f| !f.hide_at_end) {
                self.done = Some(now + self.stay);
            }
        }
        if let Some(f) = &self.fade {
            let (a, done) = f.value(now);
            self.layer.set_alpha(a);
            if done {
                let hide = f.hide_at_end;
                self.fade = None;
                if hide {
                    self.layer.hide();
                    self.text = None;
                    self.done = None;
                    self.buf = Vec::new();
                    return None;
                }
            } else {
                busy = true;
            }
        }
        if let Some(d) = self.done {
            if now >= d {
                self.done = None;
                self.fade = Some(Fade::new(self.layer.alpha as f64, 0.0, now, 420, true));
                busy = true;
            } else if !busy {
                return Some(d - now);
            }
        }
        busy.then_some(FRAME)
    }
}

struct Dial {
    layer: Layer,
    show: Option<TimeShow>,
    at: (i32, i32),
    light: bool,
    text: String,
    due: Option<Instant>,
    fade: Option<Fade>,
}

fn unix_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

struct Edges {
    layers: Vec<(Layer, Side)>,
    on: bool,
    fade: Option<Fade>,
    built_for: Option<Rect>,
}

struct State {
    desk: Box<dyn Desk>,
    fonts: Fonts,
    cursor: CursorState,
    pulses: [Anim; 2],
    next_pulse: usize,
    /// Second pulse of a double-click: (when, at, kind).
    pending_pulse: Option<(Instant, (i32, i32), CursorKind)>,
    /// a thin outline of what is about to be clicked
    lock: Linger,
    snap: Snap,
    caret: CaretState,
    chevrons: Anim,
    path: PathState,
    highlights: Vec<Highlight>,
    notes: Vec<Note>,
    running: Running,
    dial: Dial,
    edges: Edges,
    pointers: HashMap<u32, Arc<Pointer>>,
    pulse_cache: HashMap<(u8, u32), Arc<Vec<Sprite>>>,
    chevron_cache: HashMap<(u8, u32), Arc<Vec<Sprite>>>,
}

fn kind_id(k: CursorKind) -> u8 {
    k as u8
}

fn dir_id(d: Dir) -> u8 {
    d as u8
}

fn pct(s: f32) -> u32 {
    (s * 100.0).round() as u32
}

impl State {
    fn pointer_for(&mut self, scale: f32) -> Arc<Pointer> {
        self.pointers.entry(pct(scale)).or_insert_with(|| Arc::new(Pointer::new(scale))).clone()
    }

    /// One frame of the pointer. Returns true while it is moving, leaning or fading.
    fn tick_cursor(&mut self, now: Instant) -> bool {
        let c = &mut self.cursor;
        if !c.shown {
            return false;
        }
        let dt = c.drawn.map(|d| (now - d.1).as_secs_f64()).unwrap_or(0.016).clamp(0.001, 0.05);
        let mut vel = (0.0, 0.0);
        let mut busy = false;
        if let Some((t, start)) = &c.travel {
            let s = (now - *start).as_secs_f64();
            if s >= t.secs() {
                c.pos = t.target();
                c.travel = None;
            } else {
                let (p, v, _) = t.at(s);
                (c.pos, vel) = (p, v);
                busy = true;
            }
        }
        if c.pressed_until.is_some_and(|u| now >= u) {
            c.pressed_until = None;
        }
        let down = c.pressed_until.is_some();
        let (tilt, size) = c.feel.step(vel, down, dt);
        busy |= down || !c.feel.at_rest();
        let mut alpha = 255;
        if let Some(f) = &c.fade {
            let (a, done) = f.value(now);
            alpha = a;
            if done {
                let hide = f.hide_at_end;
                c.fade = None;
                if hide {
                    c.layer.hide();
                    c.pill.hide();
                    c.shown = false;
                    c.drawn = None;
                    return false;
                }
            } else {
                busy = true;
            }
        }
        let head = Pose { x: c.pos.0, y: c.pos.1, tilt, size, alpha: 1.0 };
        // the streak covers the way since the last frame (only while frames follow each other)
        let trail = match c.drawn {
            Some((p, at)) if (now - at) < Duration::from_millis(40) => Pointer::trail(p, head),
            _ => Vec::new(),
        };
        let ((x, y), (w, h)) = c.pointer.draw(head, &trail, &mut c.buf, &mut c.acc);
        c.layer.set_rows(&c.buf, w as u32, h as u32, x, y, alpha);
        c.drawn = Some((c.pos, now));
        if c.pill_key.is_some() {
            c.pill.move_to(c.pos.0.round() as i32 + c.pill_off.0, c.pos.1.round() as i32 + c.pill_off.1);
            c.pill.set_alpha(alpha);
        }
        busy
    }

    /// The label beside the pointer (only when labels are switched on).
    fn refresh_pill(&mut self, scale: f32) {
        let c = &mut self.cursor;
        let key = (c.label.clone(), kind_id(c.kind), c.flip);
        if c.label.trim().is_empty() {
            c.pill.hide();
            c.pill_key = None;
            return;
        }
        if c.pill_key.as_ref() == Some(&key) {
            return;
        }
        let (pix, off) = render::label_beside(&c.label, c.kind, scale, c.flip.0, c.flip.1, &self.fonts);
        c.pill_off = off;
        c.pill.set_image(&pix, c.pos.0.round() as i32 + off.0, c.pos.1.round() as i32 + off.1, 255);
        c.pill_key = Some(key);
    }

    fn pulse(&mut self, x: i32, y: i32, kind: CursorKind, now: Instant) {
        let scale = self.desk.scale_at(x, y);
        let key = (kind_id(kind), pct(scale));
        let frames = self
            .pulse_cache
            .entry(key)
            .or_insert_with(|| Arc::new(render::pulse_frames(scale, PULSE_FRAMES, kind)))
            .clone();
        let i = self.next_pulse % self.pulses.len();
        self.next_pulse += 1;
        self.pulses[i].play(frames, (x, y), now, PULSE_MS);
        self.cursor.layer.raise();
    }

    fn fx(&mut self, fx: Fx, now: Instant) {
        match fx {
            Fx::Lock { x, y, rect } => {
                // what is about to be clicked, outlined; a bare point needs no crosshair — the
                // pointer is on it
                if let Some(r) = rect.filter(|r| r.w > 3 && r.h > 3) {
                    let sp = render::render_lock_rect(r.w, r.h, 3.0 * self.desk.scale_at(x, y), self.desk.scale_at(x, y));
                    self.lock.show(&sp, (r.x, r.y), now, LOCK_MAX_MS);
                    self.cursor.layer.raise(); // the pointer stays on top of it
                }
            }
            Fx::Snap { rect } => {
                let scale = self.desk.scale_at(rect.x + rect.w / 2, rect.y + rect.h / 2);
                for (i, l) in self.snap.layers.iter_mut().enumerate() {
                    let sp = render::render_corner(i, scale);
                    l.set_image(&sp.pixmap, rect.x, rect.y, 0);
                }
                self.snap.rect = rect;
                self.snap.start = Some(now);
            }
            Fx::Caret { x, y, on } => {
                if on {
                    if !self.caret.on {
                        self.caret.since = now;
                        self.caret.fade = Some(Fade::new(0.0, 1.0, now, 140, false));
                    }
                    self.caret.on = true;
                    self.caret.at = (x, y);
                    self.caret.polled = None;
                } else if self.caret.on {
                    self.caret.on = false;
                    self.caret.fade = Some(Fade::new(1.0, 0.0, now, 220, true));
                }
            }
            Fx::Scroll { x, y, dir } => {
                let scale = self.desk.scale_at(x, y);
                let frames = self
                    .chevron_cache
                    .entry((dir_id(dir), pct(scale)))
                    .or_insert_with(|| Arc::new(render::chevron_frames(dir, scale, CHEVRON_FRAMES)))
                    .clone();
                self.chevrons.play(frames, (x, y), now, CHEVRON_MS);
            }
            Fx::DragPath { x1, y1, x2, y2, .. } if (x2 - x1).abs().max(60) as i64 * (y2 - y1).abs().max(60) as i64 > PATH_MAX_PX => {}
            Fx::DragPath { x1, y1, x2, y2, ms } => {
                self.path.from = (x1, y1);
                self.path.to = (x2, y2);
                self.path.start = Some(now);
                self.path.dur = Duration::from_millis(ms.max(60) as u64);
                self.path.rendered = None;
                self.path.done_at = None;
                self.path.fade = None;
            }
            Fx::Note { shape, rect, label, ms } => {
                let idx = self.notes.iter().position(|n| !n.busy).unwrap_or_else(|| {
                    self.notes.iter().enumerate().min_by_key(|(_, n)| n.used).map(|(i, _)| i).unwrap_or(0)
                });
                let scale = self.desk.scale_at(rect.x + rect.w / 2, rect.y + rect.h / 2);
                if let Some(n) = self.notes.get_mut(idx) {
                    n.shape = shape;
                    n.rect = rect;
                    n.label = label;
                    n.scale = scale;
                    n.start = Some(now);
                    n.rendered = None;
                    n.hold = Duration::from_millis(ms.clamp(800, 120_000) as u64);
                    n.until = None;
                    n.fade = None;
                    n.used = now;
                    n.busy = true;
                    let sp = render::render_note(n.shape, rect.w, rect.h, 0.0, &n.label, scale, &self.fonts);
                    n.layer.set_image(&sp.pixmap, rect.x - sp.hot.0, rect.y - sp.hot.1, 255);
                }
            }
            Fx::ClearNotes => {
                for n in self.notes.iter_mut().filter(|n| n.busy) {
                    n.start = None;
                    n.until = None;
                    n.fade = Some(Fade::new(n.layer.alpha as f64, 0.0, now, 180, true));
                }
                self.running.go(now);
            }
            Fx::Lyric { rect, text, light, voice, stay } => {
                let scale = self.desk.scale_at(rect.x + rect.w / 2, rect.y + rect.h / 2);
                let (fonts, desk) = (&self.fonts, &self.desk);
                // (letters its own font does not have: the system draws all of it)
                let own = fonts.semibold.as_ref().is_some_and(|f| text.chars().all(|c| c.is_whitespace() || f.lookup_glyph_index(c) != 0));
                let draw = |t: &str, px: f32| if own { crate::lyric::mask(fonts, t, px) } else { desk.text(t, px) };
                let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| Lyric::new(&text, rect.w as f32, scale, light, &draw)));
                let Ok(l) = made else {
                    log::warn!("overlay: the answer could not be drawn");
                    return;
                };
                if l.words() == 0 {
                    return;
                }
                let r = &mut self.running;
                r.since = now;
                r.last = now;
                r.text = Some((l, Pace::new(0.0, voice)));
                r.at = (rect.x + rect.w / 2, rect.y + rect.h / 2);
                r.top = (0.0, 0.0);
                r.drawn = None;
                r.done = None;
                r.stay = Duration::from_millis(stay.clamp(600, 300_000) as u64);
                r.layer.alpha = 0;
                r.fade = Some(Fade::new(0.0, 255.0, now, 280, false));
            }
            Fx::LyricAt { at } => {
                let t = self.running.now(now);
                if let Some((l, p)) = self.running.text.as_mut() {
                    p.at(l.word_at(at as usize), t);
                }
            }
            Fx::LyricEnd => {
                let t = self.running.now(now);
                if let Some((_, p)) = self.running.text.as_mut() {
                    p.end(t);
                }
            }
            Fx::Time { x, y, light, show } => {
                let d = &mut self.dial;
                if d.show.is_none() {
                    d.fade = Some(Fade::new(0.0, 255.0, now, 260, false));
                    d.layer.alpha = 0;
                }
                (d.show, d.at, d.light, d.due) = (Some(show), (x, y), light, Some(now));
                d.text.clear();
            }
            Fx::TimeOff => {
                let d = &mut self.dial;
                if d.show.take().is_some() {
                    d.due = None;
                    d.fade = Some(Fade::new(d.layer.alpha as f64, 0.0, now, 260, true));
                }
            }
            Fx::Clear => {
                self.lock.hide_soon(now, 120);
                if self.caret.on {
                    self.caret.on = false;
                    self.caret.fade = Some(Fade::new(1.0, 0.0, now, 160, true));
                }
                if self.path.start.is_some() || self.path.layer.visible {
                    self.path.start = None;
                    self.path.fade = Some(Fade::new(self.path.layer.alpha as f64, 0.0, now, 160, true));
                }
            }
        }
    }

    fn handle(&mut self, cmd: Cmd, now: Instant) -> bool {
        match cmd {
            Cmd::Quit => return false,
            Cmd::Fx(fx) => self.fx(fx, now),
            Cmd::Glide { x, y, ms, kind, label } => {
                let c = &mut self.cursor;
                if !c.shown {
                    let (cx, cy) = self.desk.cursor_pos();
                    c.pos = (cx as f64, cy as f64);
                    c.shown = true;
                    c.drawn = None;
                    c.travel = None;
                    c.feel = Feel::default();
                    c.pill_key = None;
                    c.fade = Some(Fade::new(0.0, 255.0, now, FADE_IN_MS, false));
                } else if c.fade.as_ref().is_some_and(|f| f.hide_at_end) {
                    c.fade = Some(Fade::new(c.layer.alpha as f64, 255.0, now, FADE_IN_MS, false));
                }
                c.layer.raise();
                c.kind = kind;
                c.label = label;
                let scale = self.desk.scale_at(x, y);
                let (bw, bh) = if c.label.trim().is_empty() { (0, 0) } else { render::bubble_size(&c.label, scale, &self.fonts) };
                let area = self.desk.work_area(x, y);
                c.flip = bubble_flip(x, y, bw, bh, area);
                if kind == CursorKind::RightClick {
                    // a context menu opens down-right of the click (up-left near the screen's
                    // edges): put the label on the opposite side so it never covers the menu
                    let (fx, fy) = c.flip;
                    c.flip = (!fx && x - 8 - bw >= area.x, !fy && y - 12 - bh >= area.y);
                }
                let to = (x as f64, y as f64);
                if self.edges.on {
                    self.build_edges((x, y));
                }
                let c = &mut self.cursor;
                if ms == 0 {
                    c.travel = None;
                    c.pos = to;
                    c.drawn = None;
                } else {
                    // from where it is and as fast as it is going: a new target on the way bends
                    // the move, it does not start over
                    let (pos, vel, acc) = match &c.travel {
                        Some((t, start)) => t.at((now - *start).as_secs_f64()),
                        None => (c.pos, (0.0, 0.0), (0.0, 0.0)),
                    };
                    let there = (pos.0 - to.0).hypot(pos.1 - to.1) < 0.6 && vel.0.hypot(vel.1) < 20.0;
                    c.travel = (!there).then(|| (Travel::new(pos, vel, acc, to, ms as f64 / 1000.0), now));
                }
                self.cursor.pointer = self.pointer_for(scale);
                self.refresh_pill(scale);
            }
            Cmd::Click { x, y, kind } => {
                if self.cursor.shown {
                    self.cursor.pressed_until = Some(now + Duration::from_millis(PRESS_MS));
                }
                // the lock hands over to the pulse
                self.lock.hide_soon(now, 160);
                self.pulse(x, y, kind, now);
                if kind == CursorKind::DoubleClick {
                    self.pending_pulse = Some((now + Duration::from_millis(DOUBLE_GAP_MS), (x, y), kind));
                }
            }
            Cmd::Highlight { rect, label, ms } => {
                let scale = self.desk.scale_at(rect.x, rect.y);
                let s = render::render_highlight(rect.w, rect.h, &label, scale, &self.fonts);
                let idx = self.highlights.iter().position(|h| h.until.is_none()).unwrap_or_else(|| {
                    self.highlights.iter().enumerate().min_by_key(|(_, h)| h.used).map(|(i, _)| i).unwrap_or(0)
                });
                if let Some(h) = self.highlights.get_mut(idx) {
                    h.layer.set_image(&s.pixmap, rect.x - s.hot.0, rect.y - s.hot.1, 0);
                    h.fade = Some(Fade::new(0.0, 255.0, now, FADE_IN_MS + 60, false));
                    h.until = Some(now + Duration::from_millis(ms.max(300) as u64));
                    h.used = now;
                }
            }
            Cmd::Working(on) => {
                if on != self.edges.on {
                    self.edges.on = on;
                    if on {
                        let at = if self.cursor.shown { (self.cursor.pos.0 as i32, self.cursor.pos.1 as i32) } else { self.desk.cursor_pos() };
                        self.build_edges(at);
                        self.edges.fade = Some(Fade::new(0.0, 1.0, now, 320, false));
                    } else {
                        self.edges.fade = Some(Fade::new(1.0, 0.0, now, 380, true));
                        self.fx(Fx::Clear, now);
                    }
                }
            }
            Cmd::HideCursor => {
                if self.cursor.shown {
                    self.cursor.travel = None;
                    self.cursor.fade = Some(Fade::new(self.cursor.layer.alpha as f64, 0.0, now, FADE_OUT_MS, true));
                }
                self.fx(Fx::Clear, now);
            }
        }
        true
    }

    /// The glow, around the monitor this point is on.
    fn build_edges(&mut self, (x, y): (i32, i32)) {
        let mon = self.desk.monitor_rect(x, y);
        if self.edges.built_for == Some(mon) {
            return;
        }
        let t = (10.0 * self.desk.scale_at(mon.x, mon.y)).round() as u32;
        for (layer, side) in self.edges.layers.iter_mut() {
            let (len, x, y) = match side {
                Side::Top => (mon.w as u32, mon.x, mon.y),
                Side::Bottom => (mon.w as u32, mon.x, mon.y + mon.h - t as i32),
                Side::Left => (mon.h as u32, mon.x, mon.y),
                Side::Right => (mon.h as u32, mon.x + mon.w - t as i32, mon.y),
            };
            let pix = render::render_edge(len, t, *side);
            layer.set_image(&pix, x, y, 0);
        }
        self.edges.built_for = Some(mon);
    }

    fn tick_caret(&mut self, now: Instant) -> Option<Duration> {
        let c = &mut self.caret;
        if !c.on && c.fade.is_none() {
            return None;
        }
        // follow the system caret (polled ~30×/s)
        if c.on && c.polled.is_none_or(|p| now - p >= Duration::from_millis(33)) {
            c.polled = Some(now);
            let scale = self.desk.scale_at(c.at.0, c.at.1);
            let (pos, h) = match self.desk.caret() {
                Some(r) => ((r.x + r.w / 2, r.y), r.h),
                None => ((c.at.0, c.at.1 - (9.0 * scale) as i32), (18.0 * scale) as i32),
            };
            let want = (h, pct(scale));
            if c.sprite != Some(want) {
                let s = render::render_caret(h, scale);
                c.hot = s.hot;
                c.layer.set_image(&s.pixmap, pos.0 - s.hot.0, pos.1 - s.hot.1, c.layer.alpha);
                c.sprite = Some(want);
            } else {
                c.layer.move_to(pos.0 - c.hot.0, pos.1 - c.hot.1);
            }
        }
        let level = match &c.fade {
            Some(f) => {
                let t = ((now - f.start).as_secs_f64() / f.dur.as_secs_f64()).clamp(0.0, 1.0);
                let v = f.from + (f.to - f.from) * t;
                if t >= 1.0 {
                    let hide = f.hide_at_end;
                    c.fade = None;
                    if hide {
                        c.layer.hide();
                        c.sprite = None;
                        return None;
                    }
                }
                v
            }
            None => 1.0,
        };
        // soft breathing blink (never fully off — it is a glow, not a terminal cursor)
        let ph = (now - c.since).as_secs_f64() * std::f64::consts::TAU / 1.1;
        let blink = 0.62 + 0.38 * (0.5 + 0.5 * ph.cos());
        c.layer.set_alpha((level * blink * 255.0).round().clamp(0.0, 255.0) as u8);
        Some(Duration::from_millis(16))
    }

    fn tick_path(&mut self, now: Instant) -> Option<Duration> {
        let p = &mut self.path;
        if let Some(start) = p.start {
            let t = ((now - start).as_secs_f64() / p.dur.as_secs_f64().max(1e-3)).min(1.0);
            if p.rendered.is_none_or(|r| now - r >= Duration::from_millis(24)) || t >= 1.0 {
                let scale = self.desk.scale_at(p.from.0, p.from.1);
                let s = render::render_path(p.from.0, p.from.1, p.to.0, p.to.1, t as f32, scale);
                p.layer.set_image(&s.pixmap, p.from.0 - s.hot.0, p.from.1 - s.hot.1, 255);
                p.rendered = Some(now);
            }
            if t >= 1.0 {
                p.start = None;
                p.done_at = Some(now + Duration::from_millis(PATH_HOLD_MS));
            }
            return Some(FRAME);
        }
        if let Some(d) = p.done_at {
            if now >= d {
                p.done_at = None;
                p.fade = Some(Fade::new(p.layer.alpha as f64, 0.0, now, 260, true));
            } else {
                return Some(d - now);
            }
        }
        if let Some(f) = &p.fade {
            let (a, done) = f.value(now);
            p.layer.set_alpha(a);
            if done {
                if f.hide_at_end {
                    p.layer.hide();
                }
                p.fade = None;
                return None;
            }
            return Some(FRAME);
        }
        None
    }

    /// Advance animations. Returns how soon the next frame is needed (None = idle).
    fn tick(&mut self, now: Instant) -> Option<Duration> {
        let mut next: Option<Duration> = None;
        let mut want = |d: Option<Duration>| {
            if let Some(d) = d {
                next = Some(next.map_or(d, |n: Duration| n.min(d)));
            }
        };

        if self.tick_cursor(now) {
            want(Some(FRAME));
        }

        // pulses (+ the delayed second pulse of a double-click)
        if let Some((at, p, k)) = self.pending_pulse {
            if now >= at {
                self.pending_pulse = None;
                self.pulse(p.0, p.1, k, now);
            } else {
                want(Some(at - now));
            }
        }
        for a in self.pulses.iter_mut() {
            if a.tick(now) {
                want(Some(FRAME));
            }
        }
        want(self.lock.tick(now));

        // the viewfinder's corners close in and go
        if let Some(start) = self.snap.start {
            let t = ((now - start).as_secs_f64() / (SNAP_MS as f64 / 1000.0)).min(1.0);
            let e = 1.0 - (1.0 - (t / 0.45).min(1.0)).powi(4);
            let a = if t < 0.12 { t / 0.12 } else if t > 0.55 { (1.0 - t) / 0.45 } else { 1.0 };
            let r = self.snap.rect;
            for (i, l) in self.snap.layers.iter_mut().enumerate() {
                let inset = (34.0 - 22.0 * e) as i32;
                let (w, h) = l.size;
                let x = if i % 2 == 0 { r.x + inset } else { r.x + r.w - inset - w };
                let y = if i < 2 { r.y + inset } else { r.y + r.h - inset - h };
                l.move_to(x, y);
                l.set_alpha((a * 255.0).clamp(0.0, 255.0) as u8);
                if t >= 1.0 {
                    l.hide();
                }
            }
            if t >= 1.0 {
                self.snap.start = None;
            } else {
                want(Some(FRAME));
            }
        }

        want(self.tick_caret(now));
        if self.chevrons.tick(now) {
            want(Some(FRAME));
        }
        want(self.tick_path(now));

        // highlights
        for h in self.highlights.iter_mut() {
            if let Some(f) = &h.fade {
                let (a, done) = f.value(now);
                h.layer.set_alpha(a);
                if done {
                    if f.hide_at_end {
                        h.layer.hide();
                        h.until = None;
                    }
                    h.fade = None;
                } else {
                    want(Some(FRAME));
                }
            } else if let Some(u) = h.until {
                if now >= u {
                    h.fade = Some(Fade::new(h.layer.alpha as f64, 0.0, now, 240, true));
                    want(Some(FRAME));
                } else {
                    want(Some(u - now));
                }
            }
        }

        // notes: drawn on like a pen, held, then faded
        for n in self.notes.iter_mut().filter(|n| n.busy) {
            if let Some(start) = n.start {
                let t = ((now - start).as_secs_f64() / (NOTE_DRAW_MS as f64 / 1000.0)).min(1.0) as f32;
                if n.rendered.is_none_or(|r| now - r >= NOTE_FRAME) || t >= 1.0 {
                    let sp = render::render_note(n.shape, n.rect.w, n.rect.h, t, &n.label, n.scale, &self.fonts);
                    n.layer.set_image(&sp.pixmap, n.rect.x - sp.hot.0, n.rect.y - sp.hot.1, 255);
                    n.rendered = Some(now);
                }
                if t >= 1.0 {
                    n.start = None;
                    n.until = Some(now + n.hold);
                } else {
                    want(Some(NOTE_FRAME));
                }
                continue;
            }
            if let Some(f) = &n.fade {
                let (a, done) = f.value(now);
                n.layer.set_alpha(a);
                if done {
                    if f.hide_at_end {
                        n.layer.hide();
                        n.busy = false;
                    }
                    n.fade = None;
                } else {
                    want(Some(FRAME));
                }
            } else if let Some(u) = n.until {
                if now >= u {
                    n.until = None;
                    n.fade = Some(Fade::new(n.layer.alpha as f64, 0.0, now, 420, true));
                    want(Some(FRAME));
                } else {
                    want(Some(u - now));
                }
            }
        }

        want(self.running.tick(now));
        // the clock: drawn anew only when it shows something else
        {
            let d = &mut self.dial;
            if let (Some(show), Some(due)) = (d.show, d.due) {
                if now >= due {
                    let ms = unix_ms();
                    let text = show.text(ms, self.desk.local_hm());
                    if text != d.text {
                        let fonts = &self.fonts;
                        let (pix, w, h) = crate::lyric::dial(&text, 46.0 * self.desk.scale_at(d.at.0, d.at.1), d.light, &|t: &str, px: f32| crate::lyric::mask(fonts, t, px));
                        d.layer.set_rows(&pix, w, h, d.at.0 - w as i32 / 2, d.at.1 - h as i32 / 2, d.layer.alpha);
                        d.text = text;
                    }
                    d.due = Some(now + Duration::from_millis(show.next(ms).clamp(20, 60_000) as u64));
                }
                want(d.due.map(|x| x.saturating_duration_since(now)));
            }
            if let Some(f) = &d.fade {
                let (a, done) = f.value(now);
                d.layer.set_alpha(a);
                if done {
                    if f.hide_at_end {
                        d.layer.hide();
                    }
                    d.fade = None;
                } else {
                    want(Some(FRAME));
                }
            }
        }

        // edge glow: fades in and out
        if self.edges.on || self.edges.fade.is_some() {
            let level = match &self.edges.fade {
                Some(f) => {
                    let t = ((now - f.start).as_secs_f64() / f.dur.as_secs_f64()).clamp(0.0, 1.0);
                    let v = f.from + (f.to - f.from) * t;
                    if t >= 1.0 {
                        let hide = f.hide_at_end;
                        self.edges.fade = None;
                        if hide {
                            for (l, _) in self.edges.layers.iter_mut() {
                                l.hide();
                            }
                        }
                    }
                    v
                }
                None => 1.0,
            };
            if self.edges.on || self.edges.fade.is_some() {
                // v1.5: it stands still once it is there (its breathing resubmitted four
                // full-length strips 25 times a second, in the middle of every move)
                let a = (level * 0.86 * 255.0).round().clamp(0.0, 255.0) as u8;
                for (l, _) in self.edges.layers.iter_mut() {
                    l.set_alpha(a);
                }
                if self.edges.fade.is_some() {
                    want(Some(FRAME));
                }
            }
        }
        next
    }
}

fn run(mut desk: Box<dyn Desk>, rx: Receiver<Cmd>, ready: Sender<Result<Vec<isize>, String>>) {
    let mut make = || desk.surface().map(Layer::new);
    // z-order: later windows are created on top → effects first, cursor last
    let mut layers: Vec<Layer> = Vec::new();
    for _ in 0..(HIGHLIGHTS + 4 + 4 + NOTES + 4 + 2) {
        match make() {
            Some(l) => layers.push(l),
            None => {
                let _ = ready.send(Err("no window for the agent cursor".into()));
                return;
            }
        }
    }
    let mut it = layers.into_iter();
    let mut take = || it.next().expect("layer");
    let mut highlights = Vec::new();
    for _ in 0..HIGHLIGHTS {
        highlights.push(Highlight { layer: take(), until: None, fade: None, used: Instant::now() });
    }
    let mut edges = Vec::new();
    for side in [Side::Top, Side::Bottom, Side::Left, Side::Right] {
        edges.push((take(), side));
    }
    let mut notes = Vec::new();
    for _ in 0..NOTES {
        notes.push(Note {
            layer: take(),
            shape: NoteShape::Circle,
            rect: Rect::default(),
            label: String::new(),
            scale: 1.0,
            start: None,
            rendered: None,
            hold: Duration::ZERO,
            until: None,
            fade: None,
            used: Instant::now(),
            busy: false,
        });
    }
    let running = Running {
        layer: take(),
        text: None,
        at: (0, 0),
        since: Instant::now(),
        top: (0.0, 0.0),
        drawn: None,
        last: Instant::now(),
        stay: Duration::ZERO,
        done: None,
        fade: None,
        buf: Vec::new(),
    };
    let dial = Dial { layer: take(), show: None, at: (0, 0), light: true, text: String::new(), due: None, fade: None };
    let path = PathState { layer: take(), from: (0, 0), to: (0, 0), start: None, dur: Duration::ZERO, rendered: None, done_at: None, fade: None };
    let lock = Linger { layer: take(), until: None, fade: None };
    let chevrons = Anim::new(take());
    let caret = CaretState { layer: take(), on: false, at: (0, 0), since: Instant::now(), fade: None, sprite: None, hot: (0, 0), polled: None };
    let snap = Snap { layers: (0..4).map(|_| take()).collect(), rect: Rect::default(), start: None };
    let (Some(p1), Some(p2), Some(pill), Some(cur)) = (make(), make(), make(), make()) else {
        let _ = ready.send(Err("no window for the agent cursor".into()));
        return;
    };
    let s0 = desk.scale_at(0, 0);
    let mut st = State {
        desk,
        fonts: Fonts::load(),
        cursor: CursorState {
            layer: cur,
            pointer: Arc::new(Pointer::new(s0)),
            pos: (0.0, 0.0),
            drawn: None,
            shown: false,
            travel: None,
            feel: Feel::default(),
            fade: None,
            kind: CursorKind::Point,
            label: String::new(),
            flip: (false, false),
            pill,
            pill_key: None,
            pill_off: (0, 0),
            pressed_until: None,
            buf: Vec::new(),
            acc: Vec::new(),
        },
        pulses: [Anim::new(p1), Anim::new(p2)],
        next_pulse: 0,
        pending_pulse: None,
        lock,
        snap,
        caret,
        chevrons,
        path,
        highlights,
        notes,
        running,
        dial,
        edges: Edges { layers: edges, on: false, fade: None, built_for: None },
        pointers: HashMap::new(),
        pulse_cache: HashMap::new(),
        chevron_cache: HashMap::new(),
    };
    let mut ids: Vec<isize> = [&st.cursor.layer, &st.cursor.pill, &st.lock.layer, &st.caret.layer, &st.chevrons.layer, &st.path.layer, &st.running.layer, &st.dial.layer]
        .into_iter()
        .chain(st.snap.layers.iter())
        .chain(st.pulses.iter().map(|p| &p.layer))
        .chain(st.highlights.iter().map(|h| &h.layer))
        .chain(st.edges.layers.iter().map(|(l, _)| l))
        .chain(st.notes.iter().map(|n| &n.layer))
        .map(|l| l.s.id())
        .filter(|id| *id != 0)
        .collect();
    ids.dedup();
    // the click pulse is ready before the first click
    st.pointers.insert(pct(s0), st.cursor.pointer.clone());
    st.pulse_cache.insert((kind_id(CursorKind::Click), pct(s0)), Arc::new(render::pulse_frames(s0, PULSE_FRAMES, CursorKind::Click)));
    let _ = ready.send(Ok(ids));

    let mut moving = false;
    let mut clock = Clock::default();
    'stage: loop {
        if !st.desk.pump() {
            break;
        }
        let now = Instant::now();
        while let Ok(cmd) = rx.try_recv() {
            if !st.handle(cmd, now) {
                break 'stage;
            }
        }
        let next = st.tick(clock.frame(Instant::now()));
        let on = next.is_some_and(|d| d <= Duration::from_millis(20));
        if on != moving {
            st.desk.moving(on);
            moving = on;
        }
        if next.is_some_and(|d| d <= FRAME) {
            st.desk.next_frame();
            continue;
        }
        clock.rest();
        st.desk.wait(next.map(|d| d.clamp(Duration::from_millis(1), Duration::from_secs(60))));
    }
    if moving {
        st.desk.moving(false);
    }
    // the surfaces go with the state; the waker stays valid: Stage may still call it
}
