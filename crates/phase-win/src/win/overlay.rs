//! The stage's surfaces on Windows: per-pixel-alpha layered windows (UpdateLayeredWindow). All are
//! click-through, never activate, stay topmost and are excluded from capture (except with
//! PHASE_QA=1). What is drawn on them: [`crate::stage`].

use super::dpi::dpi_at;
use super::input::cursor_pos;
use super::windows::{exclude_from_capture, monitor_rect, system_caret, work_area};
use super::wide;
use crate::lyric::TextMask;
use crate::stage::{Desk, Stage, Surface};
use phase_types::Rect;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Dwm::DwmFlush;
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC,
};
use windows_sys::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{CreateEventW, GetCurrentThread, SetEvent, SetThreadPriority, THREAD_PRIORITY_HIGHEST};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, MsgWaitForMultipleObjects, PeekMessageW, RegisterClassExW, SetWindowPos, ShowWindow, TranslateMessage,
    UpdateLayeredWindow, HTTRANSPARENT, HWND_TOPMOST, MA_NOACTIVATE, MSG, PM_REMOVE, QS_ALLINPUT, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE,
    SW_SHOWNOACTIVATE, ULW_ALPHA, WM_MOUSEACTIVATE, WM_NCHITTEST, WM_QUIT, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

const CLASS: &str = "PhaseOverlayLayer";

struct Wake(HANDLE);
unsafe impl Send for Wake {}
unsafe impl Sync for Wake {}

/// Start the agent cursor. Fails if its windows cannot be created.
pub fn start() -> anyhow::Result<Arc<Stage>> {
    let event = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
    if event.is_null() {
        anyhow::bail!("CreateEventW failed");
    }
    let (raw, wake) = (event as isize, Wake(event));
    let ring = Box::new(move || {
        let w = &wake;
        unsafe { SetEvent(w.0) };
    });
    let stage = Stage::start(move || Ok(Box::new(WinDesk::new(raw)) as Box<dyn Desk>), ring);
    match &stage {
        Ok(s) => super::windows::excluded().lock().extend(phase_types::Overlay::hwnds(&**s)),
        Err(_) => unsafe {
            CloseHandle(event);
        },
    }
    stage
}

struct WinDesk {
    wake: isize,
}

impl WinDesk {
    fn new(wake: isize) -> WinDesk {
        unsafe {
            let cls = wide(CLASS);
            let mut wc: WNDCLASSEXW = std::mem::zeroed();
            wc.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
            wc.lpfnWndProc = Some(wndproc);
            wc.hInstance = GetModuleHandleW(std::ptr::null());
            wc.lpszClassName = cls.as_ptr();
            RegisterClassExW(&wc); // fails harmlessly if already registered
            // a frame that comes late is seen; the work of one is a millisecond
            SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        }
        WinDesk { wake }
    }
}

impl Desk for WinDesk {
    fn surface(&mut self) -> Option<Box<dyn Surface>> {
        create_layer_window().map(|h| Box::new(Layer::new(h)) as Box<dyn Surface>)
    }
    fn scale_at(&self, x: i32, y: i32) -> f32 {
        (dpi_at(x, y) as f32 / 96.0).clamp(1.0, 4.0)
    }
    fn cursor_pos(&self) -> (i32, i32) {
        cursor_pos()
    }
    fn work_area(&self, x: i32, y: i32) -> Rect {
        work_area(x, y)
    }
    fn monitor_rect(&self, x: i32, y: i32) -> Rect {
        monitor_rect(x, y)
    }
    fn caret(&self) -> Option<Rect> {
        system_caret()
    }
    fn local_hm(&self) -> (u32, u32) {
        unsafe {
            let mut t: windows_sys::Win32::Foundation::SYSTEMTIME = std::mem::zeroed();
            windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t);
            (t.wHour as u32, t.wMinute as u32)
        }
    }
    fn text(&self, text: &str, px: f32) -> TextMask {
        gdi_mask(text, px)
    }
    fn pump(&mut self) -> bool {
        let mut on = true;
        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                on &= msg.message != WM_QUIT;
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        on
    }
    fn next_frame(&mut self) {
        let t = Instant::now();
        let ok = unsafe { DwmFlush() } == 0;
        if !ok || t.elapsed() < Duration::from_micros(900) {
            std::thread::sleep(Duration::from_millis(7));
        }
    }
    fn wait(&mut self, d: Option<Duration>) {
        let timeout = d.map(|d| d.as_millis().clamp(1, 60_000) as u32).unwrap_or(u32::MAX); // INFINITE
        let wake = self.wake as HANDLE;
        unsafe { MsgWaitForMultipleObjects(1, &wake, 0, timeout, QS_ALLINPUT) };
    }
    fn moving(&mut self, on: bool) {
        unsafe {
            if on {
                timeBeginPeriod(1);
            } else {
                timeEndPeriod(1);
            }
        }
    }
}

// ───────────────────────────── layered window ─────────────────────────────

struct Layer {
    hwnd: HWND,
    mem: HDC,
    bmp: HBITMAP,
    bits: *mut u8,
    cap: (u32, u32),
    size: (i32, i32),
    pos: (i32, i32),
}

impl Layer {
    fn new(hwnd: HWND) -> Layer {
        Layer {
            hwnd,
            mem: std::ptr::null_mut(),
            bmp: std::ptr::null_mut(),
            bits: std::ptr::null_mut(),
            cap: (0, 0),
            size: (0, 0),
            pos: (0, 0),
        }
    }

    fn ensure_buffer(&mut self, w: u32, h: u32) -> bool {
        if self.cap.0 >= w && self.cap.1 >= h && !self.bits.is_null() {
            return true;
        }
        self.free_buffer();
        let (cw, ch) = (w.max(self.cap.0).max(1), h.max(self.cap.1).max(1));
        unsafe {
            let screen = GetDC(std::ptr::null_mut());
            let mem = CreateCompatibleDC(screen);
            ReleaseDC(std::ptr::null_mut(), screen);
            if mem.is_null() {
                return false;
            }
            let mut bmi: BITMAPINFO = std::mem::zeroed();
            bmi.bmiHeader = BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: cw as i32,
                biHeight: -(ch as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            };
            let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
            let bmp = CreateDIBSection(mem, &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
            if bmp.is_null() || bits.is_null() {
                DeleteDC(mem);
                return false;
            }
            SelectObject(mem, bmp);
            self.mem = mem;
            self.bmp = bmp;
            self.bits = bits as *mut u8;
            self.cap = (cw, ch);
        }
        true
    }

    fn free_buffer(&mut self) {
        unsafe {
            if !self.mem.is_null() {
                DeleteDC(self.mem);
            }
            if !self.bmp.is_null() {
                DeleteObject(self.bmp);
            }
        }
        self.mem = std::ptr::null_mut();
        self.bmp = std::ptr::null_mut();
        self.bits = std::ptr::null_mut();
        self.cap = (0, 0);
    }
}

impl Drop for Layer {
    fn drop(&mut self) {
        self.free_buffer();
        unsafe { DestroyWindow(self.hwnd) };
    }
}

impl Layer {
    /// Hand the uploaded bitmap over: its place, size and opacity in one step.
    fn submit(&self, alpha: u8) {
        unsafe {
            let screen = GetDC(std::ptr::null_mut());
            let pt = POINT { x: self.pos.0, y: self.pos.1 };
            let sz = SIZE { cx: self.size.0, cy: self.size.1 };
            let src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: alpha, AlphaFormat: AC_SRC_ALPHA as u8 };
            UpdateLayeredWindow(self.hwnd, screen, &pt, &sz, self.mem, &src, 0, &blend, ULW_ALPHA);
            ReleaseDC(std::ptr::null_mut(), screen);
        }
    }
}

impl Surface for Layer {
    fn id(&self) -> isize {
        self.hwnd as isize
    }

    fn put(&mut self, data: &[u8], w: u32, h: u32, x: i32, y: i32, alpha: u8) -> bool {
        if !self.ensure_buffer(w, h) {
            return false;
        }
        let stride = (self.cap.0 * 4) as usize;
        // only the top-left w×h of the buffer is handed over; the rest may hold anything
        for row in 0..h as usize {
            unsafe { std::ptr::copy_nonoverlapping(data.as_ptr().add(row * w as usize * 4), self.bits.add(row * stride), w as usize * 4) };
        }
        self.size = (w as i32, h as i32);
        self.pos = (x, y);
        self.submit(alpha);
        true
    }

    fn place(&mut self, x: i32, y: i32) {
        unsafe { SetWindowPos(self.hwnd, std::ptr::null_mut(), x, y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER) };
        self.pos = (x, y);
    }

    /// Re-submits the bitmap that is there. (Passing a NULL source DC is allowed by Windows but
    /// not honoured everywhere, e.g. Wine.)
    fn fade(&mut self, alpha: u8) {
        if !self.mem.is_null() {
            self.submit(alpha);
        }
    }

    fn show(&mut self) {
        unsafe { ShowWindow(self.hwnd, SW_SHOWNOACTIVATE) };
        self.raise();
    }

    fn raise(&mut self) {
        unsafe { SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE) };
    }

    fn hide(&mut self) {
        unsafe { ShowWindow(self.hwnd, SW_HIDE) };
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => HTTRANSPARENT as LRESULT,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn create_layer_window() -> Option<HWND> {
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let cls = wide(CLASS);
        let title = wide("phase overlay");
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            cls.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            0,
            0,
            1,
            1,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return None;
        }
        exclude_from_capture(hwnd as isize);
        Some(hwnd)
    }
}

/// A word drawn by Windows itself: it finds a font for every script and joins letters that belong
/// together (Arabic, Hindi, Chinese …), which the overlay's own rasterizer does not.
fn gdi_mask(text: &str, px: f32) -> TextMask {
    use windows_sys::Win32::Graphics::Gdi::*;
    let t: Vec<u16> = text.encode_utf16().collect();
    let empty = TextMask { w: 1, h: 1, adv: px * 0.3, base: px * 0.8, a: vec![0] };
    unsafe {
        let dc = CreateCompatibleDC(std::ptr::null_mut());
        if dc.is_null() {
            return empty;
        }
        let face = wide("Segoe UI");
        let font = CreateFontW(-(px.round() as i32), 0, 0, 0, 600, 0, 0, 0, DEFAULT_CHARSET as u32, OUT_TT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32, ANTIALIASED_QUALITY as u32, 0, face.as_ptr());
        let old_font = SelectObject(dc, font as _);
        let mut size = SIZE { cx: 0, cy: 0 };
        GetTextExtentPoint32W(dc, t.as_ptr(), t.len() as i32, &mut size);
        let mut tm: TEXTMETRICW = std::mem::zeroed();
        GetTextMetricsW(dc, &mut tm);
        let (w, h) = ((size.cx + (px * 0.3) as i32).max(1), size.cy.max(1));
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = w;
        bmi.bmiHeader.biHeight = -h;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let bmp = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        let mut out = empty;
        if !bmp.is_null() && !bits.is_null() {
            let old = SelectObject(dc, bmp as _);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, 0x00FF_FFFF);
            TextOutW(dc, 0, 0, t.as_ptr(), t.len() as i32);
            GdiFlush();
            let d = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize);
            out = TextMask { w: w as usize, h: h as usize, adv: size.cx as f32, base: tm.tmAscent as f32, a: d.chunks_exact(4).map(|c| c[0].max(c[1]).max(c[2])).collect() };
            SelectObject(dc, old);
            DeleteObject(bmp as _);
        }
        SelectObject(dc, old_font);
        DeleteObject(font as _);
        DeleteDC(dc);
        out
    }
}
