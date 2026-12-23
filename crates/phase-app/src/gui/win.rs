//! Thin, defensive Win32 helpers (windows-sys). Every call tolerates failure: the shell must
//! never crash because a cosmetic API is missing on an older Windows build.

use crate::shell_core::{Insets, Rect, RegionRect};
use std::ffi::{c_void, OsStr};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM, POINT, RECT,
};
use windows_sys::Win32::Graphics::Dwm::{DwmFlush, DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE};
use windows_sys::Win32::Graphics::Gdi::{
    ClientToScreen, CombineRgn, CreateRectRgn, CreateRoundRectRgn, DeleteObject, EnumDisplayMonitors, GetMonitorInfoW,
    MonitorFromPoint, MonitorFromWindow, SetWindowRgn, HDC, HMONITOR, HRGN, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    MONITOR_DEFAULTTOPRIMARY, RGN_ERROR, RGN_OR,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, GetFileType, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TYPE_UNKNOWN, OPEN_EXISTING,
};
use windows_sys::Win32::System::Console::{
    AttachConsole, GetStdHandle, SetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE, VK_LBUTTON, VK_RBUTTON};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetWindowLongPtrW, SetWindowLongPtrW, GWL_EXSTYLE, GWL_STYLE, HWND_TOPMOST, SWP_FRAMECHANGED, SWP_NOMOVE,
    SWP_NOSIZE, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_ACCEPTFILES, WS_EX_APPWINDOW, WS_EX_CLIENTEDGE,
    WS_EX_DLGMODALFRAME, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_WINDOWEDGE, WS_POPUP, WS_VISIBLE,
    AllowSetForegroundWindow, FindWindowW, GetClientRect, GetCursorPos, GetSystemMetrics, SM_SWAPBUTTON, GetForegroundWindow, GetWindowRect, IsIconic,
    IsWindowVisible, MessageBoxW, PostMessageW, RegisterWindowMessageW, SetForegroundWindow,
    SetWindowDisplayAffinity, SetWindowPos, ShowWindow, ASFW_ANY, MB_ICONERROR, MB_OK, MB_SETFOREGROUND,
    MB_TOPMOST, MONITORINFOF_PRIMARY, SWP_NOACTIVATE, SWP_NOZORDER, SW_HIDE, SW_RESTORE, SW_SHOW,
    SW_SHOWNOACTIVATE, SW_SHOWNORMAL, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
};

/// Window class of the main window; used for single-instance activation.
pub const MAIN_CLASS: &str = "PhaseAppMainWindow";
const MUTEX_NAME: &str = "Local\\phase-app-single-instance-v4";
const SUMMON_MESSAGE: &str = "phase-app-summon-v4";

pub fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(std::iter::once(0)).collect()
}

#[inline]
pub fn hwnd(raw: isize) -> HWND {
    raw as HWND
}

// ───────────── handles ─────────────

/// An owned kernel handle, closed on drop.
pub struct OwnedHandle(pub HANDLE);
unsafe impl Send for OwnedHandle {}
impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CloseHandle(self.0) };
        }
    }
}

// ───────────── single instance ─────────────

/// Returns `Some(mutex)` if we are the first instance (keep it alive for the process lifetime),
/// `None` if another instance already owns it.
pub fn acquire_single_instance() -> Option<OwnedHandle> {
    let name = wide(MUTEX_NAME);
    let h = unsafe { CreateMutexW(null(), 0, name.as_ptr()) };
    let already = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    if h.is_null() {
        // could not create (very unusual) — behave as first instance rather than refusing to start
        return Some(OwnedHandle(null_mut()));
    }
    if already {
        unsafe { CloseHandle(h) };
        None
    } else {
        Some(OwnedHandle(h))
    }
}

/// Message the second instance posts to the first one ("show yourself").
pub fn summon_message() -> u32 {
    let name = wide(SUMMON_MESSAGE);
    unsafe { RegisterWindowMessageW(name.as_ptr()) }
}

/// Ask the first instance to show its window. Falls back to showing it directly.
pub fn summon_existing_instance() -> bool {
    let class = wide(MAIN_CLASS);
    let h = unsafe { FindWindowW(class.as_ptr(), null()) };
    if h.is_null() {
        return false;
    }
    unsafe {
        AllowSetForegroundWindow(ASFW_ANY);
        if PostMessageW(h, summon_message(), 0, 0) == 0 {
            ShowWindow(h, if IsIconic(h) != 0 { SW_RESTORE } else { SW_SHOW });
            SetForegroundWindow(h);
        }
    }
    true
}

/// Who moved the bar, when it was not its shell.
#[allow(dead_code)]
pub enum Mover {
    /// slid aside for a click
    Engine,
    WindowManager,
    User,
}

/// Nobody else moves windows here.
pub fn who_moved(_h: isize, _at: (i32, i32)) -> Mover {
    Mover::Engine
}

/// What helps when the window does not open.
pub const WINDOW_HELP: &str = "WebView2 Runtime gerekli olabilir · may be required:\nhttps://go.microsoft.com/fwlink/p/?LinkId=2124703";

pub fn handle_of(w: &tao::window::Window) -> isize {
    use tao::platform::windows::WindowExtWindows;
    w.hwnd()
}

pub fn show_window(w: &tao::window::Window, activate: bool) {
    let h = handle_of(w);
    unsafe {
        if IsIconic(hwnd(h)) != 0 {
            ShowWindow(hwnd(h), SW_RESTORE);
        } else {
            ShowWindow(hwnd(h), if activate { SW_SHOW } else { SW_SHOWNOACTIVATE });
        }
        if activate {
            SetForegroundWindow(hwnd(h));
        }
    }
}

/// Pixels per CSS pixel of the bar's page.
pub fn scale_of(w: &tao::window::Window) -> f64 {
    w.scale_factor()
}

pub fn hide_window(w: &tao::window::Window) {
    unsafe { ShowWindow(hwnd(handle_of(w)), SW_HIDE) };
}

pub fn is_visible(h: isize) -> bool {
    unsafe { IsWindowVisible(hwnd(h)) != 0 }
}

fn rgn_of(r: &RegionRect) -> HRGN {
    unsafe {
        if r.ellipse > 1 {
            CreateRoundRectRgn(r.left, r.top, r.right, r.bottom, r.ellipse, r.ellipse)
        } else {
            // CreateRectRgn's right/bottom are exclusive already
            CreateRectRgn(r.left, r.top, r.right - 1, r.bottom - 1)
        }
    }
}

/// v0.5: the window's visible/clickable area = union of the page's rounded rects (window
/// coordinates, physical px, already offset by the non-client insets). Everything outside is
/// click-through, and a window with a region gets no DWM border or shadow. Empty list → no-op.
pub fn set_shape_region(h: isize, rects: &[RegionRect]) -> bool {
    let Some(first) = rects.first() else { return false };
    unsafe {
        let acc = rgn_of(first);
        if acc.is_null() {
            return false;
        }
        for r in &rects[1..] {
            let part = rgn_of(r);
            if part.is_null() {
                continue;
            }
            let ok = CombineRgn(acc, acc, part, RGN_OR) != RGN_ERROR;
            DeleteObject(part as _);
            if !ok {
                DeleteObject(acc as _);
                return false;
            }
        }
        // on success the system owns the region
        if SetWindowRgn(hwnd(h), acc, 1) == 0 {
            DeleteObject(acc as _);
            return false;
        }
        true
    }
}

// ───────────── console (CLI subcommands of a GUI-subsystem exe) ─────────────

fn handle_usable(h: HANDLE) -> bool {
    !h.is_null() && h != INVALID_HANDLE_VALUE && unsafe { GetFileType(h) } != FILE_TYPE_UNKNOWN
}

/// `phase.exe doctor` from cmd/PowerShell: a GUI-subsystem process has no console, so attach to
/// the parent's and point stdout/stderr at it. Redirected handles (pipes, files) are kept as is.
pub fn attach_parent_console() {
    unsafe {
        if handle_usable(GetStdHandle(STD_OUTPUT_HANDLE)) {
            return;
        }
        if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
            return;
        }
        let name = wide("CONOUT$");
        let h = CreateFileW(
            name.as_ptr(),
            0x8000_0000 | 0x4000_0000, // GENERIC_READ | GENERIC_WRITE
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            null(),
            OPEN_EXISTING,
            0,
            null_mut(),
        );
        if handle_usable(h) {
            SetStdHandle(STD_OUTPUT_HANDLE, h);
            SetStdHandle(STD_ERROR_HANDLE, h);
        }
    }
    // the shell already printed its prompt; start on a fresh line
    println!();
}

/// Is this window the foreground (active) window? More reliable than tracking focus, because
/// keyboard focus usually sits in the WebView2 child window.
pub fn is_foreground(h: isize) -> bool {
    unsafe { GetForegroundWindow() == hwnd(h) }
}

// ───────────── window cosmetics ─────────────

/// Exclude the window from screen capture (the model never sees phase while it works).
/// Falls back silently on Windows < 10 2004.
pub fn exclude_from_capture(h: isize) -> bool {
    unsafe { SetWindowDisplayAffinity(hwnd(h), WDA_EXCLUDEFROMCAPTURE) != 0 }
}

/// Make the window visible to screenshots / screen sharing again.
pub fn include_in_capture(h: isize) -> bool {
    unsafe { SetWindowDisplayAffinity(hwnd(h), WDA_NONE) != 0 }
}

fn dwm_set<T>(h: isize, attr: i32, value: &T) -> bool {
    unsafe {
        DwmSetWindowAttribute(
            hwnd(h),
            attr as u32,
            value as *const T as *const c_void,
            std::mem::size_of::<T>() as u32,
        ) >= 0
    }
}

/// v0.5: the page paints the whole look (warm surfaces + shadows); ask DWM not to round or
/// outline the window on Windows 11 (the region already prevents both, this is belt and braces).
pub fn style_window(h: isize) {
    // DWMWCP_DONOTROUND = 1
    let corners: i32 = 1;
    dwm_set(h, DWMWA_WINDOW_CORNER_PREFERENCE, &corners);
    // DWMWA_COLOR_NONE
    let border: u32 = 0xFFFF_FFFE;
    dwm_set(h, DWMWA_BORDER_COLOR, &border);
}

/// Running under Wine? (ntdll exports wine_get_version there.)
pub fn is_wine() -> bool {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    unsafe {
        let ntdll = wide("ntdll.dll");
        let m = GetModuleHandleW(ntdll.as_ptr());
        !m.is_null() && GetProcAddress(m, b"wine_get_version\0".as_ptr()).is_some()
    }
}

/// v0.5: the bar is a floating popup, not an app window: no caption/frame/system buttons (with a
/// window region Windows would otherwise draw the classic title bar), not minimizable, not in the
/// taskbar or Alt+Tab (tool window; the tray icon is the way back), always on top.
/// tao re-applies its own styles only when its window flags change — we never use tao's
/// visibility/minimize APIs on this window, so this sticks. Called again after DPI changes.
pub fn make_floating_popup(h: isize) {
    unsafe {
        let hw = hwnd(h);
        let style = GetWindowLongPtrW(hw, GWL_STYLE) as u32;
        let new_style = WS_POPUP | WS_CLIPCHILDREN | WS_CLIPSIBLINGS | (style & WS_VISIBLE);
        if style != new_style {
            SetWindowLongPtrW(hw, GWL_STYLE, new_style as isize);
        }
        let ex = GetWindowLongPtrW(hw, GWL_EXSTYLE) as u32;
        let new_ex = (ex | WS_EX_TOOLWINDOW | WS_EX_TOPMOST)
            & !(WS_EX_APPWINDOW | WS_EX_WINDOWEDGE | WS_EX_CLIENTEDGE | WS_EX_DLGMODALFRAME | WS_EX_ACCEPTFILES);
        if ex != new_ex {
            SetWindowLongPtrW(hw, GWL_EXSTYLE, new_ex as isize);
        }
        SetWindowPos(hw, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED);
    }
}

// ───────────── geometry ─────────────

fn rect_from(r: RECT) -> Rect {
    Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top)
}

fn work_of(mon: HMONITOR) -> Option<(Rect, bool)> {
    if mon.is_null() {
        return None;
    }
    unsafe {
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(mon, &mut mi) == 0 {
            return None;
        }
        Some((rect_from(mi.rcWork), mi.dwFlags & MONITORINFOF_PRIMARY != 0))
    }
}

/// Work area (desktop minus taskbar) of the monitor the window is on.
pub fn work_area_for_window(h: isize) -> Option<Rect> {
    work_of(unsafe { MonitorFromWindow(hwnd(h), MONITOR_DEFAULTTONEAREST) }).map(|w| w.0)
}

pub fn primary_work_area() -> Option<Rect> {
    work_of(unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) }).map(|w| w.0)
}

/// Work areas of all monitors.
pub fn all_work_areas() -> Vec<Rect> {
    unsafe extern "system" fn cb(mon: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> i32 {
        let v = &mut *(data as *mut Vec<Rect>);
        if let Some((w, _)) = work_of(mon) {
            v.push(w);
        }
        1
    }
    let mut v: Vec<Rect> = Vec::new();
    unsafe { EnumDisplayMonitors(null_mut(), null(), Some(cb), &mut v as *mut _ as LPARAM) };
    v
}

/// Outer window rect and client rect (screen coordinates) → per-side insets. With tao's
/// "undecorated shadow" the outer rect includes invisible resize borders.
pub fn window_insets(h: isize) -> Option<(Insets, Rect)> {
    unsafe {
        let mut wr: RECT = std::mem::zeroed();
        let mut cr: RECT = std::mem::zeroed();
        if GetWindowRect(hwnd(h), &mut wr) == 0 || GetClientRect(hwnd(h), &mut cr) == 0 {
            return None;
        }
        let mut tl = POINT {
            x: cr.left,
            y: cr.top,
        };
        let mut br = POINT {
            x: cr.right,
            y: cr.bottom,
        };
        if ClientToScreen(hwnd(h), &mut tl) == 0 || ClientToScreen(hwnd(h), &mut br) == 0 {
            return None;
        }
        let ins = Insets {
            left: (tl.x - wr.left).max(0),
            top: (tl.y - wr.top).max(0),
            right: (wr.right - br.x).max(0),
            bottom: (wr.bottom - br.y).max(0),
        };
        Some((ins, Rect::new(tl.x, tl.y, br.x - tl.x, br.y - tl.y)))
    }
}

pub fn outer_rect(h: isize) -> Option<Rect> {
    let mut r: RECT = unsafe { std::mem::zeroed() };
    (unsafe { GetWindowRect(hwnd(h), &mut r) } != 0).then(|| rect_from(r))
}

pub fn outer_pos(h: isize) -> Option<(i32, i32)> {
    outer_rect(h).map(|r| (r.x, r.y))
}

/// Move without resizing, activating or reordering.
pub fn move_to(h: isize, p: (i32, i32)) -> bool {
    unsafe { SetWindowPos(hwnd(h), null_mut(), p.0, p.1, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) != 0 }
}

pub fn cursor() -> Option<(i32, i32)> {
    let mut p = POINT { x: 0, y: 0 };
    (unsafe { GetCursorPos(&mut p) } != 0).then_some((p.x, p.y))
}

/// Is the (logical) left mouse button down right now?
pub fn left_button_down() -> bool {
    unsafe {
        let vk = if GetSystemMetrics(SM_SWAPBUTTON) != 0 { VK_RBUTTON } else { VK_LBUTTON };
        GetAsyncKeyState(vk as i32) as u16 & 0x8000 != 0
    }
}

pub fn escape_down() -> bool {
    unsafe { GetAsyncKeyState(VK_ESCAPE as i32) as u16 & 0x8000 != 0 }
}

/// Wait for the next composed frame (≈ the display's refresh); never a busy loop.
pub fn next_frame() {
    let t = std::time::Instant::now();
    let ok = unsafe { DwmFlush() } == 0;
    if !ok || t.elapsed().as_micros() < 900 {
        std::thread::sleep(std::time::Duration::from_millis(7));
    }
}

/// Move+resize atomically (one SetWindowPos) using an outer rectangle.
pub fn set_outer_rect(h: isize, r: Rect) -> bool {
    unsafe {
        SetWindowPos(
            hwnd(h),
            null_mut(),
            r.x,
            r.y,
            r.w,
            r.h,
            SWP_NOZORDER | SWP_NOACTIVATE,
        ) != 0
    }
}

// ───────────── shell ─────────────

/// Open an http(s) URL in the default browser or a folder in Explorer.
pub fn shell_open(target: &str) -> bool {
    let op = wide("open");
    let file = wide(target);
    let r = unsafe {
        ShellExecuteW(
            null_mut(),
            op.as_ptr(),
            file.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    };
    (r as isize) > 32
}

pub fn shell_open_path(p: &Path) -> bool {
    shell_open(&p.to_string_lossy())
}

pub fn message_box(title: &str, text: &str) {
    let t = wide(title);
    let m = wide(text);
    unsafe {
        MessageBoxW(
            null_mut(),
            m.as_ptr(),
            t.as_ptr(),
            MB_OK | MB_ICONERROR | MB_SETFOREGROUND | MB_TOPMOST,
        )
    };
}

/// Windows build number (e.g. 22631), 0 if unknown.
pub fn os_build() -> u32 {
    windows_version::OsVersion::current().build
}
