//! The main thread, the display's scale, and small things everything else needs.

use dispatch2::DispatchQueue;
use objc2::MainThreadMarker;
use objc2_core_foundation::{CGPoint, CGRect};
use objc2_core_graphics::{CGDisplayBounds, CGDisplayCopyDisplayMode, CGDisplayMode, CGMainDisplayID};
use phase_types::Rect;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::channel;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Something that is handed to another thread as a whole and used by one thread at a time.
pub(crate) struct Carry<T>(T);
unsafe impl<T> Send for Carry<T> {}
unsafe impl<T> Sync for Carry<T> {}

impl<T> Carry<T> {
    pub fn new(t: T) -> Carry<T> {
        Carry(t)
    }
    pub fn take(self) -> T {
        self.0
    }
    pub fn get(&self) -> &T {
        &self.0
    }
}

/// `PHASE_QA=1` in the environment: phase's windows stay visible in every picture.
pub fn qa_mode() -> bool {
    static Q: OnceLock<bool> = OnceLock::new();
    *Q.get_or_init(|| std::env::var("PHASE_QA").map(|v| v == "1" || v.eq_ignore_ascii_case("true")).unwrap_or(false))
}

/// `PHASE_NO_ASK` in the environment: never make macOS show its permission dialogs (tests).
pub(crate) fn may_ask() -> bool {
    std::env::var_os("PHASE_NO_ASK").is_none()
}

/// AppKit wants some calls on the main thread. Runs `f` there and waits, but not for ever: a
/// process without a main loop (or with a busy one) gets None, and `f` may still run later.
pub fn on_main<R: Send + 'static>(wait: Duration, f: impl FnOnce(MainThreadMarker) -> R + Send + 'static) -> Option<R> {
    if let Some(m) = MainThreadMarker::new() {
        return Some(f(m));
    }
    let (tx, rx) = channel();
    main_async(move |m| {
        let _ = tx.send(f(m));
    });
    rx.recv_timeout(wait).ok()
}

/// Runs `f` on the main thread as soon as its loop gets to it (at once when this is the main thread).
pub(crate) fn main_soon(f: impl FnOnce(MainThreadMarker) + Send + 'static) {
    match MainThreadMarker::new() {
        Some(m) => f(m),
        None => main_async(f),
    }
}

/// Like [`main_soon`], but never right away: for what has to wait until the event loop is set up.
pub(crate) fn main_async(f: impl FnOnce(MainThreadMarker) + Send + 'static) {
    DispatchQueue::main().exec_async(move || {
        if let Some(m) = MainThreadMarker::new() {
            f(m);
        }
    });
}

/// For `phase mcp --standalone` and `phase engine --headless`: no window, but the agent cursor and
/// some system calls need a main loop. Call it on the main thread; it does not come back.
pub fn run_main_loop() {
    let Some(m) = MainThreadMarker::new() else {
        log::error!("the main loop belongs on the main thread");
        return;
    };
    let app = objc2_app_kit::NSApplication::sharedApplication(m);
    app.setActivationPolicy(objc2_app_kit::NSApplicationActivationPolicy::Accessory);
    app.run();
}

// ───────────────────────────── the main display ─────────────────────────────

pub(crate) fn main_bounds() -> CGRect {
    CGDisplayBounds(CGMainDisplayID())
}

/// All displays together, in points.
pub(crate) fn all_bounds() -> CGRect {
    let (mut l, mut t, mut r, mut b) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    for d in display_ids().into_iter().chain([CGMainDisplayID()]) {
        let f = CGDisplayBounds(d);
        (l, t) = (l.min(f.origin.x), t.min(f.origin.y));
        (r, b) = (r.max(f.origin.x + f.size.width), b.max(f.origin.y + f.size.height));
    }
    CGRect::new(CGPoint::new(l, t), objc2_core_foundation::CGSize::new(r - l, b - t))
}

/// The displays that show something, the main one first.
pub(crate) fn display_ids() -> Vec<u32> {
    let (mut ids, mut n) = ([0u32; 16], 0u32);
    let ok = unsafe { objc2_core_graphics::CGGetActiveDisplayList(16, ids.as_mut_ptr(), &mut n) } == objc2_core_graphics::CGError::Success;
    if ok { ids[..(n as usize).min(16)].to_vec() } else { vec![CGMainDisplayID()] }
}

/// Pixels per point of the main display (2.0 on Retina), looked up once a second at most.
pub(crate) fn scale() -> f64 {
    static AT: AtomicU64 = AtomicU64::new(0);
    static BITS: AtomicU64 = AtomicU64::new(0);
    let now = ms();
    let last = AT.load(Ordering::Relaxed);
    if last != 0 && now.saturating_sub(last) < 1000 {
        return f64::from_bits(BITS.load(Ordering::Relaxed));
    }
    let mode = CGDisplayCopyDisplayMode(CGMainDisplayID());
    let (w, p) = (CGDisplayMode::width(mode.as_deref()), CGDisplayMode::pixel_width(mode.as_deref()));
    let s = if w > 0 && p > 0 { (p as f64 / w as f64).clamp(1.0, 4.0) } else { 1.0 };
    BITS.store(s.to_bits(), Ordering::Relaxed);
    AT.store(now, Ordering::Relaxed);
    s
}

/// Main display in pixels.
pub(crate) fn screen() -> Rect {
    let b = main_bounds();
    crate::px::rect(0.0, 0.0, b.size.width, b.size.height, scale())
}

pub(crate) fn to_rect(r: CGRect) -> Rect {
    crate::px::rect(r.origin.x, r.origin.y, r.size.width, r.size.height, scale())
}

pub(crate) fn to_point(x: i32, y: i32) -> CGPoint {
    let s = scale();
    CGPoint::new(crate::px::mid(x, s), crate::px::mid(y, s))
}

/// Milliseconds since phase started (never 0).
pub(crate) fn ms() -> u64 {
    static T0: OnceLock<Instant> = OnceLock::new();
    T0.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
}

/// Sleep until the display's next frame is due. Core Animation shows changes with the next refresh
/// anyway; this only keeps the rhythm.
pub(crate) fn next_frame() {
    static RATE: AtomicU64 = AtomicU64::new(0);
    static BUSY: AtomicBool = AtomicBool::new(false);
    if RATE.load(Ordering::Relaxed) == 0 && !BUSY.swap(true, Ordering::Relaxed) {
        let hz = CGDisplayMode::refresh_rate(CGDisplayCopyDisplayMode(CGMainDisplayID()).as_deref());
        // (built-in displays say 0)
        let hz = if (24.0..=240.0).contains(&hz) { hz } else { 60.0 };
        RATE.store((1e9 / hz) as u64, Ordering::Relaxed);
    }
    let period = RATE.load(Ordering::Relaxed).max(4_000_000);
    static T0: OnceLock<Instant> = OnceLock::new();
    let n = T0.get_or_init(Instant::now).elapsed().as_nanos() as u64;
    let left = period - n % period;
    // just missed one: that would be two pictures for one refresh
    let left = if left < period / 8 { left + period } else { left };
    std::thread::sleep(Duration::from_nanos(left));
}
