//! Moving the bar's window (v1.4): the user's own drag and short glides.
//!
//! 1.3 used Windows' built-in move loop (`WM_NCLBUTTONDOWN`). That loop starts one IPC trip after
//! the button went down — released meanwhile, the bar stuck to the mouse — and blocks the event
//! loop while it runs. Here a thread follows the pointer once per composed frame (`next_frame`),
//! only while the button really is down; Esc puts the bar back where it was.

use super::win;
use crate::shell_core::{ease, Rect};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub struct Mover {
    hwnd: isize,
    /// a newer move (or a cancel) ends the one that is running
    gen: AtomicU64,
    dragging: AtomicBool,
    /// where this shell put the window a moment ago (those `Moved` events say nothing new)
    own: Mutex<VecDeque<((i32, i32), Instant)>>,
}

impl Mover {
    pub fn new(hwnd: isize) -> Arc<Mover> {
        Arc::new(Mover { hwnd, gen: AtomicU64::new(0), dragging: AtomicBool::new(false), own: Mutex::new(VecDeque::new()) })
    }

    pub fn dragging(&self) -> bool {
        self.dragging.load(Ordering::SeqCst)
    }

    /// Did this shell just put the window at this position?
    pub fn is_own(&self, at: (i32, i32)) -> bool {
        let fresh = Duration::from_millis(1200);
        self.dragging() || self.own.lock().map(|o| o.iter().any(|(p, t)| *p == at && t.elapsed() < fresh)).unwrap_or(false)
    }

    fn note(&self, at: (i32, i32)) {
        if let Ok(mut o) = self.own.lock() {
            o.push_back((at, Instant::now()));
            if o.len() > 160 {
                o.pop_front();
            }
        }
    }

    pub fn cancel(&self) {
        self.gen.fetch_add(1, Ordering::SeqCst);
    }

    /// Put the window there at once (outer rect, size included).
    pub fn set(&self, r: Rect) -> bool {
        self.cancel();
        self.note((r.x, r.y));
        win::set_outer_rect(self.hwnd, r)
    }

    /// Glide to `to` (outer top-left) in `ms`, in step with the page's own easing.
    pub fn glide(self: &Arc<Self>, to: (i32, i32), ms: u64) {
        let gen = self.gen.fetch_add(1, Ordering::SeqCst) + 1;
        let Some(from) = win::outer_pos(self.hwnd) else { return };
        if from == to {
            return;
        }
        self.note(to);
        if ms == 0 {
            win::move_to(self.hwnd, to);
            return;
        }
        let me = self.clone();
        let _ = std::thread::Builder::new().name("phase-glide".into()).spawn(move || {
            let t0 = Instant::now();
            loop {
                win::next_frame();
                if me.gen.load(Ordering::SeqCst) != gen {
                    return;
                }
                let t = t0.elapsed().as_secs_f64() * 1000.0 / ms as f64;
                let k = ease(t);
                let p = if t >= 1.0 {
                    to
                } else {
                    (from.0 + ((to.0 - from.0) as f64 * k).round() as i32, from.1 + ((to.1 - from.1) as f64 * k).round() as i32)
                };
                me.note(p);
                win::move_to(me.hwnd, p);
                if t >= 1.0 {
                    return;
                }
            }
        });
    }

    /// The user pulls the bar: follow the pointer until the button is up. `done(moved)` runs on
    /// the drag's thread. Does nothing when the button is up already.
    pub fn drag(self: &Arc<Self>, done: impl FnOnce(bool) + Send + 'static) {
        if self.dragging.swap(true, Ordering::SeqCst) {
            return;
        }
        let start = (win::left_button_down(), win::cursor(), win::outer_rect(self.hwnd));
        let (true, Some(c0), Some(r0)) = start else {
            self.dragging.store(false, Ordering::SeqCst);
            done(false);
            return;
        };
        let gen = self.gen.fetch_add(1, Ordering::SeqCst) + 1;
        let me = self.clone();
        let spawned = std::thread::Builder::new().name("phase-drag".into()).spawn(move || {
            let grab = ((c0.0 - r0.x) as f64 / r0.w.max(1) as f64, (c0.1 - r0.y) as f64 / r0.h.max(1) as f64);
            let mut last = (r0.x, r0.y);
            let mut moved = false;
            let t0 = Instant::now();
            loop {
                let down = win::left_button_down();
                if let (Some(c), Some(r)) = (win::cursor(), win::outer_rect(me.hwnd)) {
                    // the size changes on a monitor with another scale: keep hold of the same spot
                    let p = (c.0 - (grab.0 * r.w as f64).round() as i32, c.1 - (grab.1 * r.h as f64).round() as i32);
                    if p != last {
                        last = p;
                        moved = true;
                        me.note(p);
                        win::move_to(me.hwnd, p);
                    }
                }
                if !down || me.gen.load(Ordering::SeqCst) != gen || t0.elapsed() > Duration::from_secs(120) {
                    break;
                }
                if win::escape_down() {
                    me.note((r0.x, r0.y));
                    win::move_to(me.hwnd, (r0.x, r0.y));
                    moved = false;
                    break;
                }
                win::next_frame();
            }
            me.dragging.store(false, Ordering::SeqCst);
            done(moved);
        });
        if spawned.is_err() {
            self.dragging.store(false, Ordering::SeqCst);
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEINPUT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DispatchMessageW, PeekMessageW, SetCursorPos, MSG, PM_REMOVE, WS_EX_TOOLWINDOW, WS_POPUP, WS_VISIBLE};

    fn button(flags: u32) {
        let i = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 } } };
        unsafe { SendInput(1, &i, std::mem::size_of::<INPUT>() as i32) };
    }

    /// Messages of this thread's window, for `ms`.
    fn pump(ms: u64) {
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(ms) {
            let mut m: MSG = unsafe { std::mem::zeroed() };
            while unsafe { PeekMessageW(&mut m, std::ptr::null_mut(), 0, 0, PM_REMOVE) } != 0 {
                unsafe { DispatchMessageW(&m) };
            }
            std::thread::sleep(Duration::from_millis(3));
        }
    }

    /// Runs on Windows and under Wine: the window follows the pointer while the button is down,
    /// stays where it is let go, and does nothing when the button is up already.
    #[test]
    fn the_window_follows_the_hand() {
        let cls = win::wide("Static");
        let h = unsafe {
            CreateWindowExW(WS_EX_TOOLWINDOW, cls.as_ptr(), cls.as_ptr(), WS_POPUP | WS_VISIBLE, 100, 100, 200, 80, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null())
        } as isize;
        assert!(h != 0);
        let m = Mover::new(h);
        let (tx, rx) = std::sync::mpsc::channel();
        // the button is up: no drag, the window does not stick to the mouse
        let t = tx.clone();
        m.drag(move |moved| t.send(moved).unwrap());
        assert_eq!(rx.recv_timeout(Duration::from_secs(1)), Ok(false));
        assert!(!m.dragging());

        unsafe { SetCursorPos(150, 120) };
        pump(30);
        button(MOUSEEVENTF_LEFTDOWN);
        pump(30);
        if !win::left_button_down() {
            eprintln!("this desktop has no synthetic mouse; skipped");
            return;
        }
        m.drag(move |moved| tx.send(moved).unwrap());
        for k in 1..=20 {
            unsafe { SetCursorPos(150 + k * 10, 120 + k * 4) };
            pump(12);
        }
        pump(40);
        assert!(m.dragging() && m.is_own((5, 5)));
        assert_eq!(win::outer_pos(h), Some((300, 180)), "it hangs from the point it was grabbed at");
        button(MOUSEEVENTF_LEFTUP);
        pump(60);
        assert_eq!(rx.recv_timeout(Duration::from_secs(1)), Ok(true));
        unsafe { SetCursorPos(600, 400) };
        pump(60);
        assert_eq!(win::outer_pos(h), Some((300, 180)), "let go: it stays");
        // a glide ends exactly at its goal; a newer one replaces it
        m.glide((500, 300), 400);
        pump(120);
        let mid = win::outer_pos(h).unwrap();
        assert!(mid.0 > 300 && mid.0 < 500, "{mid:?}");
        m.glide((20, 30), 160);
        pump(420);
        assert_eq!(win::outer_pos(h), Some((20, 30)));
        assert!(m.is_own((20, 30)) && !m.is_own((900, 900)));
    }
}
