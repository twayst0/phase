//! DPI awareness and scale factors. All APIs are resolved at runtime so the exe also starts on
//! older Windows builds and under Wine.

use super::proc_address;
use std::sync::Once;
use windows_sys::Win32::Foundation::POINT;
use windows_sys::Win32::Graphics::Gdi::{GetDC, GetDeviceCaps, MonitorFromPoint, ReleaseDC, LOGPIXELSX, MONITOR_DEFAULTTOPRIMARY};

static INIT: Once = Once::new();

/// Make the process per-monitor-v2 DPI aware (physical pixels everywhere). Idempotent.
/// Falls back to per-monitor (8.1), then system aware (Vista). Call before creating any window.
pub fn init_process() {
    INIT.call_once(|| unsafe {
        // DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2 = -4, PER_MONITOR_AWARE = -3
        if let Some(f) = proc_address("user32.dll", "SetProcessDpiAwarenessContext") {
            let f: unsafe extern "system" fn(isize) -> i32 = std::mem::transmute(f);
            if f(-4) != 0 || f(-3) != 0 {
                return;
            }
            // already set (e.g. by the manifest) → ERROR_ACCESS_DENIED; that's fine
        }
        if let Some(f) = proc_address("shcore.dll", "SetProcessDpiAwareness") {
            let f: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(f);
            if f(2) == 0 {
                return;
            }
        }
        if let Some(f) = proc_address("user32.dll", "SetProcessDPIAware") {
            let f: unsafe extern "system" fn() -> i32 = std::mem::transmute(f);
            f();
        }
    });
}

/// Effective DPI of the monitor containing (x, y) (96 = 100 %).
pub fn dpi_at(x: i32, y: i32) -> u32 {
    unsafe {
        if let Some(f) = proc_address("shcore.dll", "GetDpiForMonitor") {
            let f: unsafe extern "system" fn(isize, i32, *mut u32, *mut u32) -> i32 = std::mem::transmute(f);
            let mon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTOPRIMARY);
            let (mut dx, mut dy) = (0u32, 0u32);
            if !mon.is_null() && f(mon as isize, 0, &mut dx, &mut dy) == 0 && dx > 0 {
                return dx;
            }
        }
        if let Some(f) = proc_address("user32.dll", "GetDpiForSystem") {
            let f: unsafe extern "system" fn() -> u32 = std::mem::transmute(f);
            let d = f();
            if d > 0 {
                return d;
            }
        }
        let dc = GetDC(std::ptr::null_mut());
        if dc.is_null() {
            return 96;
        }
        let d = GetDeviceCaps(dc, LOGPIXELSX as i32);
        ReleaseDC(std::ptr::null_mut(), dc);
        if d > 0 { d as u32 } else { 96 }
    }
}

/// Scale factor of the monitor containing (x, y).
pub fn scale_at(x: i32, y: i32) -> f64 {
    dpi_at(x, y) as f64 / 96.0
}

/// Scale factor of the primary monitor (1.0 = 96 dpi).
pub fn scale_factor() -> f64 {
    dpi_at(0, 0) as f64 / 96.0
}
