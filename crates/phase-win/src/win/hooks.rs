//! Low-level keyboard/mouse hooks: Esc stops the agent, human input while it acts = takeover.
//! The hook procedures never block: they only touch atomics and push to a channel; a separate
//! notifier thread runs the callback.

use parking_lot::Mutex;
use phase_types::{HumanSignal, InputWatch, INJECT_TAG};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, HC_ACTION, KBDLLHOOKSTRUCT,
    LLKHF_INJECTED, LLMHF_INJECTED, MSG, MSLLHOOKSTRUCT, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_MBUTTONDOWN, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_QUIT, WM_RBUTTONDOWN, WM_SYSKEYDOWN, WM_XBUTTONDOWN,
};

const VK_ESCAPE: u32 = 0x1B;
const MOVE_THRESHOLD_PX: i32 = 7;
const ANCHOR_RESET: Duration = Duration::from_millis(400);
const TAKEOVER_DEBOUNCE_MS: u64 = 400;

/// v1.0 ghost mode: the user's mouse moves are theirs (no takeover); while phase uses the
/// pointer for a click (a few ms) the user's mouse input is held back.
static GHOST: AtomicBool = AtomicBool::new(false);
static HOLD: AtomicBool = AtomicBool::new(false);
static HOLD_SINCE: AtomicU64 = AtomicU64::new(0);
/// v1.7: a count of the user's key presses — which key it was is not looked at here
static KEYS: AtomicU64 = AtomicU64::new(0);

pub fn set_ghost(on: bool) {
    GHOST.store(on, Ordering::SeqCst);
}

/// Hold back (swallow) the user's own mouse input while phase clicks.
pub fn hold_user_mouse(on: bool) {
    HOLD_SINCE.store(if on { now_ms().max(1) } else { 0 }, Ordering::SeqCst);
    HOLD.store(on, Ordering::SeqCst);
}

/// Global hook state (low-level hook procedures have no user-data pointer).
struct Shared {
    active: AtomicBool,
    tx: Mutex<Option<Sender<HumanSignal>>>,
    anchor_x: AtomicI32,
    anchor_y: AtomicI32,
    anchor_ms: AtomicU64,
    last_takeover_ms: AtomicU64,
    epoch: Instant,
}

fn shared() -> &'static Shared {
    static S: OnceLock<Shared> = OnceLock::new();
    S.get_or_init(|| Shared {
        active: AtomicBool::new(false),
        tx: Mutex::new(None),
        anchor_x: AtomicI32::new(i32::MIN),
        anchor_y: AtomicI32::new(0),
        anchor_ms: AtomicU64::new(0),
        last_takeover_ms: AtomicU64::new(0),
        epoch: Instant::now(),
    })
}

fn now_ms() -> u64 {
    shared().epoch.elapsed().as_millis() as u64
}

fn emit(sig: HumanSignal) {
    let s = shared();
    if sig == HumanSignal::Takeover {
        let now = now_ms();
        let last = s.last_takeover_ms.load(Ordering::Relaxed);
        if last != 0 && now.saturating_sub(last) < TAKEOVER_DEBOUNCE_MS {
            return;
        }
        s.last_takeover_ms.store(now.max(1), Ordering::Relaxed);
    }
    // try_lock: never wait inside a hook
    if let Some(g) = s.tx.try_lock() {
        if let Some(tx) = g.as_ref() {
            let _ = tx.send(sig);
        }
    }
}

unsafe extern "system" fn kb_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && (wparam as u32 == WM_KEYDOWN || wparam as u32 == WM_SYSKEYDOWN) {
        let k = &*(lparam as *const KBDLLHOOKSTRUCT);
        let ours = k.dwExtraInfo == INJECT_TAG;
        if !ours {
            // Shift, Ctrl, Alt, Win alone and Alt combinations (push-to-talk) type nothing
            if !matches!(k.vkCode, 0x10..=0x12 | 0x14 | 0x1B | 0x5B | 0x5C | 0xA0..=0xB7) && wparam as u32 == WM_KEYDOWN {
                KEYS.fetch_add(1, Ordering::Relaxed);
            }
            if k.vkCode == VK_ESCAPE {
                emit(HumanSignal::Escape);
            } else if shared().active.load(Ordering::Relaxed) && k.flags & LLKHF_INJECTED == 0 && !GHOST.load(Ordering::Relaxed) {
                // v1.2: in ghost mode the user keeps their keyboard (a push-to-talk key, a
                // shortcut) — that is not taking over; only Esc stops the agent
                emit(HumanSignal::Takeover);
            }
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
}

unsafe extern "system" fn ms_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let s = shared();
        let m = &*(lparam as *const MSLLHOOKSTRUCT);
        let human = m.dwExtraInfo != INJECT_TAG && m.flags & LLMHF_INJECTED == 0;
        if human && HOLD.load(Ordering::Relaxed) {
            // never longer than a drag can take (a stuck flag must not freeze the user's mouse)
            let since = HOLD_SINCE.load(Ordering::Relaxed);
            if since != 0 && now_ms().saturating_sub(since) < 4000 {
                return 1;
            }
            HOLD.store(false, Ordering::Relaxed);
        }
        if human && GHOST.load(Ordering::Relaxed) {
            // ghost mode: the user's own mouse (moves, clicks, the wheel) is not taking over —
            // phase borrows the pointer only for the instant of its own click (v1.2)
            return CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam);
        }
        if human && s.active.load(Ordering::Relaxed) {
            let msg = wparam as u32;
            match msg {
                WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN | WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                    emit(HumanSignal::Takeover)
                }
                WM_MOUSEMOVE => {
                    let (x, y) = (m.pt.x, m.pt.y);
                    let now = now_ms();
                    let ax = s.anchor_x.load(Ordering::Relaxed);
                    let stale = now.saturating_sub(s.anchor_ms.load(Ordering::Relaxed)) > ANCHOR_RESET.as_millis() as u64;
                    if ax == i32::MIN || stale {
                        s.anchor_x.store(x, Ordering::Relaxed);
                        s.anchor_y.store(y, Ordering::Relaxed);
                        s.anchor_ms.store(now, Ordering::Relaxed);
                    } else {
                        let (dx, dy) = (x - ax, y - s.anchor_y.load(Ordering::Relaxed));
                        if dx * dx + dy * dy >= MOVE_THRESHOLD_PX * MOVE_THRESHOLD_PX {
                            s.anchor_x.store(i32::MIN, Ordering::Relaxed);
                            emit(HumanSignal::Takeover);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
}

/// `phase_types::InputWatch` backed by WH_KEYBOARD_LL + WH_MOUSE_LL.
pub struct HookWatch {
    thread_id: Arc<AtomicU32>,
    started: Mutex<bool>,
}

impl HookWatch {
    pub fn new() -> Arc<HookWatch> {
        Arc::new(HookWatch { thread_id: Arc::new(AtomicU32::new(0)), started: Mutex::new(false) })
    }
}

impl InputWatch for HookWatch {
    fn start(&self, cb: Arc<dyn Fn(HumanSignal) + Send + Sync>) -> anyhow::Result<()> {
        let mut started = self.started.lock();
        if *started {
            return Ok(());
        }
        let (tx, rx) = channel::<HumanSignal>();
        *shared().tx.lock() = Some(tx);
        std::thread::Builder::new().name("phase-input-notify".into()).spawn(move || {
            while let Ok(sig) = rx.recv() {
                cb(sig);
            }
        })?;
        let tid = self.thread_id.clone();
        let (ready_tx, ready_rx) = channel::<Result<(), String>>();
        std::thread::Builder::new().name("phase-hooks".into()).spawn(move || unsafe {
            tid.store(GetCurrentThreadId(), Ordering::SeqCst);
            let hmod = GetModuleHandleW(std::ptr::null());
            let kb = SetWindowsHookExW(WH_KEYBOARD_LL, Some(kb_proc), hmod, 0);
            let ms = SetWindowsHookExW(WH_MOUSE_LL, Some(ms_proc), hmod, 0);
            let _ = ready_tx.send(if kb.is_null() && ms.is_null() {
                Err("SetWindowsHookExW failed".into())
            } else {
                Ok(())
            });
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {}
            if !kb.is_null() {
                UnhookWindowsHookEx(kb);
            }
            if !ms.is_null() {
                UnhookWindowsHookEx(ms);
            }
        })?;
        match ready_rx.recv_timeout(Duration::from_secs(2)) {
            Ok(Ok(())) => {
                *started = true;
                Ok(())
            }
            Ok(Err(e)) => Err(anyhow::anyhow!(e)),
            Err(_) => Err(anyhow::anyhow!("input hooks did not start in 2 s")),
        }
    }

    fn set_agent_active(&self, active: bool) {
        let s = shared();
        s.active.store(active, Ordering::Relaxed);
        s.anchor_x.store(i32::MIN, Ordering::Relaxed);
    }

    fn keys_seen(&self) -> u64 {
        KEYS.load(Ordering::Relaxed)
    }

    fn stop(&self) {
        let tid = self.thread_id.swap(0, Ordering::SeqCst);
        if tid != 0 {
            unsafe { PostThreadMessageW(tid, WM_QUIT, 0, 0) };
        }
        *shared().tx.lock() = None; // ends the notifier thread
        *self.started.lock() = false;
    }
}
