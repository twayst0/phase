//! An event tap: Esc stops the agent, human input while it acts = takeover. The callback never
//! blocks: it only touches atomics and pushes to a channel; a notifier thread runs the caller's
//! function. Same rules as the hooks on Windows (`phase-win/src/win/hooks.rs`).

use crate::sys::{self, Carry};
use objc2_core_foundation::{kCFRunLoopCommonModes, CFMachPort, CFRetained, CFRunLoop};
use objc2_core_graphics::{CGEvent, CGEventField, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement, CGEventTapProxy, CGEventType};
use parking_lot::Mutex;
use phase_types::{HumanSignal, InputWatch, INJECT_TAG};
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;
use std::time::Duration;

const MOVE_THRESHOLD_PT: f64 = 6.0;
const ANCHOR_RESET_MS: u64 = 400;
const TAKEOVER_DEBOUNCE_MS: u64 = 400;
/// A stuck flag must not freeze the user's mouse.
const HOLD_MAX_MS: u64 = 4000;

static GHOST: AtomicBool = AtomicBool::new(false);
static HOLD: AtomicBool = AtomicBool::new(false);
static HOLD_SINCE: AtomicU64 = AtomicU64::new(0);
static ACTIVE: AtomicBool = AtomicBool::new(false);
static LAST_TAKEOVER: AtomicU64 = AtomicU64::new(0);
/// a count of the user's key presses — which key it was is not looked at here
static KEYS: AtomicU64 = AtomicU64::new(0);
/// where the user's hand began to move: x, y (bits of f64), when (0 = nowhere yet)
static ANCHOR: [AtomicU64; 3] = [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)];
static TX: Mutex<Option<Sender<HumanSignal>>> = Mutex::new(None);
/// The tap itself, for switching it on again from its own callback.
static PORT: Mutex<Option<Carry<CFRetained<CFMachPort>>>> = Mutex::new(None);

pub fn set_ghost(on: bool) {
    GHOST.store(on, Ordering::SeqCst);
}

/// Hold back (swallow) the user's own mouse input while phase clicks.
pub fn hold_user_mouse(on: bool) {
    HOLD_SINCE.store(if on { sys::ms() } else { 0 }, Ordering::SeqCst);
    HOLD.store(on, Ordering::SeqCst);
}

fn emit(sig: HumanSignal) {
    if sig == HumanSignal::Takeover {
        let now = sys::ms();
        let last = LAST_TAKEOVER.load(Ordering::Relaxed);
        if last != 0 && now.saturating_sub(last) < TAKEOVER_DEBOUNCE_MS {
            return;
        }
        LAST_TAKEOVER.store(now, Ordering::Relaxed);
    }
    // try_lock: never wait inside the tap
    if let Some(g) = TX.try_lock() {
        if let Some(tx) = g.as_ref() {
            let _ = tx.send(sig);
        }
    }
}

/// Keys that type nothing by themselves: modifiers, function keys, Esc.
fn silent(key: i64) -> bool {
    matches!(key, 0x35..=0x3F | 0x40 | 0x4F | 0x50 | 0x5A | 0x60..=0x71 | 0x76 | 0x78 | 0x7A)
}

unsafe extern "C-unwind" fn callback(_: CGEventTapProxy, kind: CGEventType, event: NonNull<CGEvent>, _: *mut c_void) -> *mut CGEvent {
    let pass = event.as_ptr();
    // macOS switches a tap off that was slow once (or while a password is typed)
    if kind == CGEventType::TapDisabledByTimeout || kind == CGEventType::TapDisabledByUserInput {
        if let Some(p) = PORT.try_lock().as_ref().and_then(|p| p.as_ref()) {
            CGEvent::tap_enable(p.get(), true);
        }
        return pass;
    }
    let e = Some(event.as_ref());
    let field = |f: CGEventField| CGEvent::integer_value_field(e, f);
    if field(CGEventField::EventSourceUserData) == INJECT_TAG as i64 {
        return pass;
    }
    // sent by another program, not by a hand
    let made = field(CGEventField::EventSourceUnixProcessID) != 0;
    let ghost = GHOST.load(Ordering::Relaxed);
    if kind == CGEventType::KeyDown {
        let key = field(CGEventField::KeyboardEventKeycode);
        let again = field(CGEventField::KeyboardEventAutorepeat) != 0;
        let shortcut = CGEvent::flags(e).0 & (crate::keymap::flag::OPTION | crate::keymap::flag::COMMAND | crate::keymap::flag::CONTROL);
        // ⌥ alone writes letters on a Mac (@, €): only with a second modifier it is a shortcut
        if !silent(key) && (shortcut == 0 || shortcut == crate::keymap::flag::OPTION) {
            KEYS.fetch_add(1, Ordering::Relaxed);
        }
        if key == crate::keymap::code::ESCAPE as i64 {
            if !again {
                emit(HumanSignal::Escape);
            }
        } else if ACTIVE.load(Ordering::Relaxed) && !made && !ghost {
            // in ghost mode the user keeps their keyboard; only Esc stops the agent
            emit(HumanSignal::Takeover);
        }
        return pass;
    }
    if made {
        return pass;
    }
    // (a button the user let go of is let go of, whoever holds the pointer)
    let up = matches!(kind, CGEventType::LeftMouseUp | CGEventType::RightMouseUp | CGEventType::OtherMouseUp);
    if HOLD.load(Ordering::Relaxed) && !up {
        let since = HOLD_SINCE.load(Ordering::Relaxed);
        if since != 0 && sys::ms().saturating_sub(since) < HOLD_MAX_MS {
            return std::ptr::null_mut();
        }
        HOLD.store(false, Ordering::Relaxed);
    }
    if ghost || !ACTIVE.load(Ordering::Relaxed) {
        return pass;
    }
    match kind {
        CGEventType::MouseMoved | CGEventType::LeftMouseDragged | CGEventType::RightMouseDragged | CGEventType::OtherMouseDragged => {
            let p = CGEvent::location(e);
            let now = sys::ms();
            let at = ANCHOR[2].load(Ordering::Relaxed);
            if at == 0 || now.saturating_sub(at) > ANCHOR_RESET_MS {
                ANCHOR[0].store(p.x.to_bits(), Ordering::Relaxed);
                ANCHOR[1].store(p.y.to_bits(), Ordering::Relaxed);
                ANCHOR[2].store(now, Ordering::Relaxed);
            } else {
                let (x, y) = (f64::from_bits(ANCHOR[0].load(Ordering::Relaxed)), f64::from_bits(ANCHOR[1].load(Ordering::Relaxed)));
                if (p.x - x).hypot(p.y - y) >= MOVE_THRESHOLD_PT {
                    ANCHOR[2].store(0, Ordering::Relaxed);
                    emit(HumanSignal::Takeover);
                }
            }
        }
        CGEventType::LeftMouseDown | CGEventType::RightMouseDown | CGEventType::OtherMouseDown | CGEventType::ScrollWheel => emit(HumanSignal::Takeover),
        _ => {}
    }
    pass
}

/// `phase_types::InputWatch` on a CGEventTap.
pub struct TapWatch {
    run: Mutex<Option<Carry<CFRetained<CFRunLoop>>>>,
    started: Mutex<bool>,
}

impl TapWatch {
    pub fn new() -> Arc<TapWatch> {
        Arc::new(TapWatch { run: Mutex::new(None), started: Mutex::new(false) })
    }
}

impl InputWatch for TapWatch {
    fn start(&self, cb: Arc<dyn Fn(HumanSignal) + Send + Sync>) -> anyhow::Result<()> {
        let mut started = self.started.lock();
        if *started {
            return Ok(());
        }
        let (tx, rx) = channel::<HumanSignal>();
        *TX.lock() = Some(tx);
        std::thread::Builder::new().name("phase-input-notify".into()).spawn(move || {
            while let Ok(sig) = rx.recv() {
                cb(sig);
            }
        })?;
        let (ready_tx, ready_rx) = channel::<Result<Carry<CFRetained<CFRunLoop>>, String>>();
        std::thread::Builder::new().name("phase-tap".into()).spawn(move || {
            let bit = |t: CGEventType| 1u64 << t.0;
            let mask = [
                CGEventType::KeyDown,
                CGEventType::MouseMoved,
                CGEventType::LeftMouseDown,
                CGEventType::LeftMouseUp,
                CGEventType::LeftMouseDragged,
                CGEventType::RightMouseDown,
                CGEventType::RightMouseUp,
                CGEventType::RightMouseDragged,
                CGEventType::OtherMouseDown,
                CGEventType::OtherMouseUp,
                CGEventType::OtherMouseDragged,
                CGEventType::ScrollWheel,
            ]
            .into_iter()
            .fold(0, |m, t| m | bit(t));
            let port = unsafe { CGEvent::tap_create(CGEventTapLocation::SessionEventTap, CGEventTapPlacement::HeadInsertEventTap, CGEventTapOptions::Default, mask, Some(callback), std::ptr::null_mut()) };
            let (Some(port), Some(run)) = (port, CFRunLoop::current()) else {
                let _ = ready_tx.send(Err(format!("Esc and your own mouse cannot be watched: {}", crate::backend::ALLOW_CONTROL)));
                return;
            };
            let src = CFMachPort::new_run_loop_source(None, Some(&port), 0);
            run.add_source(src.as_deref(), unsafe { kCFRunLoopCommonModes });
            CGEvent::tap_enable(&port, true);
            *PORT.lock() = Some(Carry::new(port.clone()));
            let _ = ready_tx.send(Ok(Carry::new(run)));
            CFRunLoop::run();
            *PORT.lock() = None;
            port.invalidate();
        })?;
        match ready_rx.recv_timeout(Duration::from_secs(2)) {
            Ok(Ok(run)) => {
                *self.run.lock() = Some(run);
                *started = true;
                Ok(())
            }
            Ok(Err(e)) => Err(anyhow::anyhow!(e)),
            Err(_) => Err(anyhow::anyhow!("the input watch did not start in 2 s")),
        }
    }

    fn set_agent_active(&self, active: bool) {
        ACTIVE.store(active, Ordering::Relaxed);
        ANCHOR[2].store(0, Ordering::Relaxed);
    }

    fn keys_seen(&self) -> u64 {
        KEYS.load(Ordering::Relaxed)
    }

    fn stop(&self) {
        if let Some(run) = self.run.lock().take() {
            run.get().stop();
        }
        hold_user_mouse(false);
        *TX.lock() = None; // ends the notifier thread
        *self.started.lock() = false;
    }
}
