//! `phase_types::Backend` for Windows.

use super::capture::Capturer;
use super::uia::Uia;
use super::{clipboard, dpi, input, wide, windows as win};
use crate::geom::{assign_ids, select_elements};
use anyhow::{anyhow, Result};
use phase_types::{Backend, Element, Frame, MouseButton, Rect, Snapshot, TypeMode, WindowInfo};
use std::sync::mpsc::channel;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows_sys::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, SW_SHOWNORMAL};

/// Wait after the move before pressing, so hover states register (menus, web buttons).
const HOVER_MS: u64 = 12;
/// Delay after Ctrl+V before the previous clipboard text is restored.
const PASTE_SETTLE_MS: u64 = 250;

pub struct WinBackend {
    capturer: Capturer,
    uia: Uia,
    uia_error: parking_lot::Mutex<String>,
}

impl WinBackend {
    /// Initializes DPI awareness, starts the capture thread (DXGI, GDI fallback) and prepares the
    /// UI Automation worker (created lazily on the first snapshot).
    pub fn new() -> Result<Arc<WinBackend>> {
        dpi::init_process();
        let b = Arc::new(WinBackend { capturer: Capturer::start(), uia: Uia::new(), uia_error: Default::default() });
        // COM session + taskbar read happen now, not on the agent's first observe
        b.uia.warm(taskbar_hwnd());
        Ok(b)
    }

    /// Last UI Automation problem ("" = the last snapshot read the tree fine). For `doctor`.
    pub fn uia_error(&self) -> String {
        self.uia_error.lock().clone()
    }
}

impl WinBackend {
    /// `several`: only what is on the monitor `screen` counts, else the foreground window does.
    fn read(&self, max_elements: usize, screen: Rect, several: bool) -> Result<Snapshot> {
        let t0 = Instant::now();
        let (sw, sh) = (screen.w as u32, screen.h as u32);
        let fg: Option<WindowInfo> = win::foreground();
        let fg_hwnd = fg.as_ref().map(|w| w.hwnd).unwrap_or(0);
        // several monitors: the window in front on the one that is looked at
        let shown: Option<WindowInfo> = match &fg {
            Some(w) if !several || !w.rect.intersect(&screen).is_empty() => fg.clone(),
            _ if several => win::topmost_on(screen).or_else(|| fg.clone()),
            _ => None,
        };
        let shown_hwnd = shown.as_ref().map(|w| w.hwnd).unwrap_or(0);
        let tb = if several { win::taskbar_on(screen) } else { taskbar_hwnd() };
        // UI Automation runs on its worker while this thread enumerates the windows
        let pending = self.uia.start_read(shown_hwnd, tb);
        let windows = win::list(40);
        let raw = self.uia.finish_read(pending);

        let max = max_elements.max(1);
        let fg_clip = shown
            .as_ref()
            .map(|w| w.rect.intersect(&screen))
            .filter(|r| !r.is_empty())
            .unwrap_or(screen);
        let tb_clip = win::outer_rect(tb as _).map(|r| r.intersect(&screen)).unwrap_or(screen);
        let tb_budget = if raw.taskbar.is_empty() { 0 } else { (max / 5).clamp(4, 24).min(max / 2) };
        let mut tb_sel = select_elements(raw.taskbar, tb_clip, tb_budget);
        let mut fg_sel: Vec<Element> = select_elements(raw.window, fg_clip, max.saturating_sub(tb_sel.len()));
        if fg_sel.len() + tb_sel.len() > max {
            tb_sel.truncate(max.saturating_sub(fg_sel.len()));
        }

        // focus from GetFocusedElement when the cached HasKeyboardFocus did not mark one
        if let Some(f) = raw.focused.as_ref() {
            if !fg_sel.iter().any(|e| e.focused) {
                let (cx, cy) = f.rect.center();
                if let Some(m) = fg_sel.iter_mut().find(|e| e.role == f.role && e.rect.contains(cx, cy)) {
                    m.focused = true;
                }
            }
        }
        assign_ids(&mut fg_sel, 1);
        let next = fg_sel.len() as u32 + 1;
        assign_ids(&mut tb_sel, next);
        let focused = fg_sel.iter().chain(tb_sel.iter()).find(|e| e.focused).map(|e| e.id);
        let mut elements = fg_sel;
        elements.extend(tb_sel);
        if !raw.error.is_empty() {
            log::debug!("snapshot: {}", raw.error);
        }
        *self.uia_error.lock() = raw.error;
        Ok(Snapshot {
            active_window: fg.as_ref().map(|w| w.title.clone()).unwrap_or_default(),
            active_process: fg.as_ref().map(|w| w.process.clone()).unwrap_or_default(),
            active_hwnd: fg_hwnd,
            focused,
            elements,
            windows,
            screen: (sw, sh),
            uia_ms: t0.elapsed().as_millis() as u32,
        })
    }
}

fn taskbar_hwnd() -> isize {
    let cls = wide("Shell_TrayWnd");
    unsafe { FindWindowW(cls.as_ptr(), std::ptr::null()) as isize }
}

impl Backend for WinBackend {
    fn name(&self) -> &'static str {
        "windows"
    }

    fn capture_kind(&self) -> &'static str {
        self.capturer.kind()
    }

    fn screen_size(&self) -> (u32, u32) {
        win::screen_size()
    }

    fn scale_factor(&self) -> f64 {
        dpi::scale_factor()
    }

    fn capture(&self) -> Result<Frame> {
        self.capturer.capture(None)
    }

    fn monitors(&self) -> Vec<phase_types::Monitor> {
        win::monitors()
    }

    fn capture_monitor(&self, monitor: Rect) -> Result<Frame> {
        self.capturer.capture(Some(monitor).filter(|r| (r.x, r.y) != (0, 0)))
    }

    fn snapshot(&self, max_elements: usize) -> Result<Snapshot> {
        let (w, h) = win::screen_size();
        self.read(max_elements, Rect::new(0, 0, w as i32, h as i32), false)
    }

    fn snapshot_on(&self, max_elements: usize, monitor: Rect) -> Result<Snapshot> {
        self.read(max_elements, monitor, true)
    }

    fn cursor_pos(&self) -> (i32, i32) {
        input::cursor_pos()
    }

    fn mouse_move(&self, x: i32, y: i32) -> Result<()> {
        input::mouse_move(x, y)
    }

    fn click(&self, x: i32, y: i32, button: MouseButton, count: u32) -> Result<()> {
        input::click(x, y, button, count, HOVER_MS)
    }

    fn mouse_down(&self, button: MouseButton) -> Result<()> {
        input::mouse_button(button, true)
    }

    fn mouse_up(&self, button: MouseButton) -> Result<()> {
        input::mouse_button(button, false)
    }

    fn scroll(&self, x: i32, y: i32, dx: i32, dy: i32) -> Result<()> {
        input::scroll(x, y, dx, dy)
    }

    fn key_combo(&self, keys: &str) -> Result<()> {
        win::leave_own();
        input::key_combo(keys)
    }

    fn local_time(&self) -> Option<(u32, u32, u32, u32, u32, u32, u32)> {
        let mut t: windows_sys::Win32::Foundation::SYSTEMTIME = unsafe { std::mem::zeroed() };
        unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t) };
        let n = |v: u16| v as u32;
        Some((n(t.wYear), n(t.wMonth), n(t.wDay), n(t.wHour), n(t.wMinute), n(t.wSecond), n(t.wDayOfWeek)))
    }

    fn battery(&self) -> Option<(u8, bool)> {
        let mut s: windows_sys::Win32::System::Power::SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
        let ok = unsafe { windows_sys::Win32::System::Power::GetSystemPowerStatus(&mut s) } != 0;
        (ok && s.BatteryFlag & 128 == 0 && s.BatteryLifePercent <= 100).then_some((s.BatteryLifePercent, s.ACLineStatus == 1))
    }

    fn idle_ms(&self) -> Option<u64> {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
        let mut i = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
        if unsafe { GetLastInputInfo(&mut i) } == 0 {
            return None;
        }
        // (both wrap around after 49 days)
        Some(unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount() }.wrapping_sub(i.dwTime) as u64)
    }

    fn lock_screen(&self) -> Result<()> {
        if unsafe { windows_sys::Win32::System::Shutdown::LockWorkStation() } != 0 {
            Ok(())
        } else {
            Err(anyhow!("Windows refused to lock the computer"))
        }
    }

    fn type_text(&self, text: &str, mode: TypeMode) -> Result<()> {
        win::leave_own();
        match mode {
            TypeMode::Keys => input::type_keys(text),
            TypeMode::Paste => {
                let previous = clipboard::get_text();
                if !clipboard::set_text(text) {
                    return input::type_keys(text);
                }
                input::key_combo("ctrl+v")?;
                std::thread::sleep(Duration::from_millis(PASTE_SETTLE_MS));
                if let Some(p) = previous {
                    clipboard::set_text(&p);
                }
                Ok(())
            }
        }
    }

    fn release_modifiers(&self) {
        input::release_modifiers();
    }

    fn focus_window(&self, query: &str) -> Result<Option<WindowInfo>> {
        let Some(mut w) = win::find(query) else { return Ok(None) };
        win::bring_to_front(w.hwnd as _);
        std::thread::sleep(Duration::from_millis(30));
        w.foreground = true;
        w.minimized = false;
        Ok(Some(w))
    }

    fn shell_open(&self, target: &str) -> Result<()> {
        let t = target.trim().to_string();
        if t.is_empty() {
            return Err(anyhow!("nothing to open"));
        }
        win::grant_foreground();
        let (tx, rx) = channel();
        std::thread::Builder::new().name("phase-shell-open".into()).spawn(move || unsafe {
            CoInitializeEx(std::ptr::null(), (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as _);
            let verb = wide("open");
            let file = wide(&t);
            let r = ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), file.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL) as isize;
            CoUninitialize();
            let _ = tx.send(r);
        })?;
        match rx.recv_timeout(Duration::from_secs(15)) {
            Ok(r) if r > 32 => Ok(()),
            Ok(2) | Ok(3) => Err(anyhow!("could not find {target:?}")),
            Ok(5) => Err(anyhow!("access denied opening {target:?}")),
            Ok(r) => Err(anyhow!("ShellExecute failed for {target:?} (code {r})")),
            Err(_) => Ok(()), // still launching (slow app / UAC prompt)
        }
    }

    fn set_excluded_hwnds(&self, hwnds: &[isize]) {
        let mut set = win::excluded().lock();
        set.clear();
        for &h in hwnds {
            if h != 0 {
                set.insert(h);
                win::exclude_from_capture(h); // only works for windows of this process
            }
        }
    }

    fn window_rect(&self, hwnd: isize) -> Option<Rect> {
        win::outer_rect(hwnd as _)
    }

    fn visible_rect(&self, hwnd: isize) -> Option<Rect> {
        win::visible_rect(hwnd as _)
    }

    fn ocr(&self, region: Rect, lang: &str) -> Result<Vec<phase_types::OcrWord>> {
        let on = phase_types::monitor_at(&win::monitors(), region.center()).map(|m| m.rect).unwrap_or_default();
        let f = self.capture_monitor(on)?;
        let (at, local) = (f.at, f.local(region));
        Ok(phase_types::words_at(at, super::ocr::ocr(f, local, lang)?))
    }

    fn volume(&self) -> Option<u8> {
        use ::windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
        use ::windows::Win32::Media::Audio::{eMultimedia, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
        use ::windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};
        // on a thread of its own: whatever COM apartment the caller is in
        std::thread::spawn(|| unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let v: IAudioEndpointVolume = e.GetDefaultAudioEndpoint(eRender, eMultimedia).ok()?.Activate(CLSCTX_ALL, None).ok()?;
            let l = v.GetMasterVolumeLevelScalar().ok()?;
            Some((l * 100.0).round().clamp(0.0, 100.0) as u8)
        })
        .join()
        .ok()
        .flatten()
    }

    fn set_priority(&self, pid: u32, normal: bool) {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{OpenProcess, SetPriorityClass, BELOW_NORMAL_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, PROCESS_SET_INFORMATION};
        if pid == 0 {
            return;
        }
        unsafe {
            let h = OpenProcess(PROCESS_SET_INFORMATION, 0, pid);
            if !h.is_null() {
                SetPriorityClass(h, if normal { NORMAL_PRIORITY_CLASS } else { BELOW_NORMAL_PRIORITY_CLASS });
                CloseHandle(h);
            }
        }
    }

    fn has_url_handler(&self, scheme: &str) -> bool {
        use windows_sys::Win32::System::Registry::{RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CLASSES_ROOT, KEY_READ};
        let s = scheme.trim().trim_end_matches(':');
        if s.is_empty() || !s.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '+') {
            return false;
        }
        let key = wide(s);
        let val = wide("URL Protocol");
        unsafe {
            let mut h: HKEY = std::ptr::null_mut();
            if RegOpenKeyExW(HKEY_CLASSES_ROOT, key.as_ptr(), 0, KEY_READ, &mut h) != 0 {
                return false;
            }
            let r = RegQueryValueExW(h, val.as_ptr(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
            RegCloseKey(h);
            r == 0
        }
    }

    fn move_window(&self, hwnd: isize, x: i32, y: i32) -> Result<()> {
        if win::move_to(hwnd, x, y) {
            Ok(())
        } else {
            Err(anyhow!("SetWindowPos failed for window {hwnd:#x}"))
        }
    }

    fn work_area(&self, x: i32, y: i32) -> Rect {
        win::work_area(x, y)
    }

    fn key_down(&self, key: &str) -> Result<()> {
        win::leave_own();
        input::key_event(key, false)
    }

    fn key_up(&self, key: &str) -> Result<()> {
        input::key_event(key, true)
    }

    fn wheel(&self, x: i32, y: i32, dx: i32, dy: i32) -> Result<()> {
        input::wheel(x, y, dx, dy)
    }

    fn set_ghost(&self, on: bool) {
        input::set_ghost(on);
        super::hooks::set_ghost(on);
    }

    fn give_back_cursor(&self) {
        input::give_back();
    }

    fn wheel_lines(&self) -> u32 {
        use windows_sys::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETWHEELSCROLLLINES};
        let mut n: u32 = 3;
        unsafe { SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, &mut n as *mut u32 as *mut _, 0) };
        if n == 0 || n > 100 {
            3
        } else {
            n
        }
    }

    fn clipboard_get(&self) -> Result<String> {
        clipboard::get_text().ok_or_else(|| anyhow!("the clipboard has no text (or another app holds it open)"))
    }

    fn clipboard_set(&self, text: &str) -> Result<()> {
        if clipboard::set_text(text) {
            Ok(())
        } else {
            Err(anyhow!("could not open the clipboard (another app holds it open)"))
        }
    }

    fn window_op(&self, sel: &phase_types::WinSel, op: phase_types::WinOp) -> Result<Option<WindowInfo>> {
        Ok(win::window_op(sel, op))
    }

    fn caret_rect(&self) -> Option<Rect> {
        win::system_caret()
    }

    fn kill_tree(&self, pid: u32) -> bool {
        super::process::kill_tree(pid)
    }

    fn focused_element(&self) -> Option<Element> {
        // hwnd 0 + no taskbar: the worker only reads the focused element (a few ms)
        let pending = self.uia.start_read(0, 0);
        self.uia.finish_read(pending).focused
    }

    fn front(&self) -> Option<WindowInfo> {
        win::foreground()
    }

    fn clipboard_set_image(&self, w: u32, h: u32, bgra: &[u8]) -> Result<()> {
        anyhow::ensure!(clipboard::set_image(w, h, bgra), "the clipboard is busy");
        Ok(())
    }

    fn pictures_dir(&self) -> Option<std::path::PathBuf> {
        win::pictures_dir()
    }

    fn confirm_box(&self, title: &str, text: &str, timeout_s: u32) -> bool {
        win::confirm_box(title, text, timeout_s)
    }
}
