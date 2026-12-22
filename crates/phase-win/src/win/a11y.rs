//! Waking up browsers that show UI Automation nothing (v1.4).
//!
//! Chromium builds its accessibility tree only once it believes that somebody reads it. Screen
//! readers prove that by answering a probe: `WM_GETOBJECT` with object id 1 sent to the window
//! that draws the page. phase does the same when a Chromium window (Chrome, Edge, Opera, Discord
//! and other Electron apps) comes back empty; from the next look on the page's buttons and links
//! have names. An app that ignores it stays as it was: OCR reads it.

use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HWND, LPARAM};
use windows_sys::Win32::UI::WindowsAndMessaging::{EnumChildWindows, SendMessageTimeoutW, SMTO_ABORTIFHUNG, SMTO_BLOCK, WM_GETOBJECT};

/// Not more often than this per window.
const AGAIN: Duration = Duration::from_secs(40);
/// Chromium's own probe id (`kIdScreenReaderHoneyPot`).
const PROBE: LPARAM = 1;
const OBJID_CLIENT: LPARAM = -4;

fn asked() -> &'static Mutex<HashMap<isize, Instant>> {
    static A: OnceLock<Mutex<HashMap<isize, Instant>>> = OnceLock::new();
    A.get_or_init(Default::default)
}

unsafe extern "system" fn collect(h: HWND, out: LPARAM) -> i32 {
    if super::windows::class_name(h).starts_with("Chrome_") {
        (*(out as *mut Vec<isize>)).push(h as isize);
    }
    1
}

/// `n` = how many elements the window showed. Does its work on its own thread.
pub fn wake(hwnd: isize, n: usize) {
    if hwnd == 0 || !super::windows::class_name(hwnd as _).starts_with("Chrome_") {
        return;
    }
    {
        let mut a = asked().lock();
        if a.get(&hwnd).is_some_and(|t| t.elapsed() < AGAIN) {
            return;
        }
        a.retain(|_, t| t.elapsed() < AGAIN * 4);
        a.insert(hwnd, Instant::now());
    }
    let _ = std::thread::Builder::new().name("phase-a11y".into()).spawn(move || {
        let mut all: Vec<isize> = vec![hwnd];
        unsafe { EnumChildWindows(hwnd as _, Some(collect), &mut all as *mut _ as LPARAM) };
        for h in &all {
            for id in [PROBE, OBJID_CLIENT] {
                let mut r: usize = 0;
                unsafe { SendMessageTimeoutW(*h as _, WM_GETOBJECT, 0, id, SMTO_ABORTIFHUNG | SMTO_BLOCK, 200, &mut r) };
            }
        }
        log::info!("a11y: “{}” showed {n} elements; asked its {} window(s) for more", super::windows::title(hwnd as _).chars().take(50).collect::<String>(), all.len());
    });
}
