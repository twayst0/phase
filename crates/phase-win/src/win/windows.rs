//! Top-level windows: enumeration, process names, focus, geometry, capture exclusion.

use super::{from_wide, wide};
use parking_lot::Mutex;
use phase_types::{Rect, WindowInfo, INJECT_TAG};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows_sys::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_MOVE, MOUSEINPUT};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, EnumWindows, GetClassNameW, GetForegroundWindow, GetSystemMetrics, GetWindow, GetWindowLongW,
    GetWindowRect, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow,
    IsWindowVisible, SetForegroundWindow, SetWindowDisplayAffinity, SetWindowPos, ShowWindow, GWL_EXSTYLE, GW_OWNER,
    SM_CXSCREEN, SM_CYSCREEN, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SW_RESTORE, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW,
};

const WDA_EXCLUDEFROMCAPTURE: u32 = 0x11;
const WDA_MONITOR: u32 = 0x01;

pub(crate) fn h(hwnd: isize) -> HWND {
    hwnd as HWND
}

/// Hide a window of THIS process from screen capture (Windows 10 2004+; falls back to
/// WDA_MONITOR which blacks it out on older builds). Returns false if neither worked.
pub fn exclude_from_capture(hwnd: isize) -> bool {
    if qa_mode() {
        // PHASE_QA=1: screenshots / recordings must show the bar and the agent cursor
        return true;
    }
    unsafe {
        if SetWindowDisplayAffinity(h(hwnd), WDA_EXCLUDEFROMCAPTURE) != 0 {
            return true;
        }
        SetWindowDisplayAffinity(h(hwnd), WDA_MONITOR) != 0
    }
}

/// `PHASE_QA=1` in the environment: never hide phase's windows from capture (QA screenshots).
pub fn qa_mode() -> bool {
    static Q: OnceLock<bool> = OnceLock::new();
    *Q.get_or_init(|| std::env::var("PHASE_QA").map(|v| v == "1" || v.eq_ignore_ascii_case("true")).unwrap_or(false))
}

/// The foreground window's text caret in screen pixels (Win32 carets: Notepad, edit boxes, …).
pub fn system_caret() -> Option<Rect> {
    use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetGUIThreadInfo, GUITHREADINFO};
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_null() {
            return None;
        }
        let tid = GetWindowThreadProcessId(fg, std::ptr::null_mut());
        let mut gi: GUITHREADINFO = std::mem::zeroed();
        gi.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
        if GetGUIThreadInfo(tid, &mut gi) == 0 || gi.hwndCaret.is_null() {
            return None;
        }
        let r = gi.rcCaret;
        if r.bottom - r.top <= 0 {
            return None;
        }
        let mut p = POINT { x: r.left, y: r.top };
        if ClientToScreen(gi.hwndCaret, &mut p) == 0 {
            return None;
        }
        Some(Rect::new(p.x, p.y, (r.right - r.left).max(1), r.bottom - r.top))
    }
}

/// Windows phase must never report (its bar, overlay windows).
pub(crate) fn excluded() -> &'static Mutex<HashSet<isize>> {
    static E: OnceLock<Mutex<HashSet<isize>>> = OnceLock::new();
    E.get_or_init(|| Mutex::new(HashSet::new()))
}

pub fn screen_size() -> (u32, u32) {
    unsafe { (GetSystemMetrics(SM_CXSCREEN).max(1) as u32, GetSystemMetrics(SM_CYSCREEN).max(1) as u32) }
}

/// Every monitor of the desktop: the primary one first, the others from left to right.
pub fn monitors() -> Vec<phase_types::Monitor> {
    use windows_sys::Win32::Foundation::{LPARAM, RECT};
    use windows_sys::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR};
    unsafe extern "system" fn each(_: HMONITOR, _: HDC, r: *mut RECT, out: LPARAM) -> i32 {
        let (r, out) = (&*r, &mut *(out as *mut Vec<Rect>));
        out.push(Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top));
        1
    }
    let mut v: Vec<Rect> = Vec::new();
    unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(each), &mut v as *mut _ as LPARAM) };
    v.retain(|r| !r.is_empty());
    v.sort_by_key(|r| ((r.x, r.y) != (0, 0), r.x, r.y));
    if v.first().is_none_or(|r| (r.x, r.y) != (0, 0)) {
        let (w, h) = screen_size();
        v.insert(0, Rect::new(0, 0, w as i32, h as i32));
    }
    v.into_iter().map(|rect| phase_types::Monitor { rect, scale: super::dpi::scale_at(rect.x + rect.w / 2, rect.y + rect.h / 2) }).collect()
}

/// The taskbar on this monitor (0 = it has none).
pub fn taskbar_on(monitor: Rect) -> isize {
    use windows_sys::Win32::UI::WindowsAndMessaging::FindWindowExW;
    let find = |class: &str, after: HWND| unsafe { FindWindowExW(std::ptr::null_mut(), after, wide(class).as_ptr(), std::ptr::null()) };
    let on = |w: HWND| outer_rect(w).is_some_and(|r| { let (x, y) = r.center(); monitor.contains(x, y) });
    let main = find("Shell_TrayWnd", std::ptr::null_mut());
    if !main.is_null() && on(main) {
        return main as isize;
    }
    let mut w = std::ptr::null_mut();
    for _ in 0..16 {
        w = find("Shell_SecondaryTrayWnd", w);
        if w.is_null() || on(w) {
            break;
        }
    }
    w as isize
}

pub fn title(hwnd: HWND) -> String {
    unsafe {
        let n = GetWindowTextLengthW(hwnd);
        if n <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; n as usize + 1];
        let got = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        from_wide(&buf[..got.max(0) as usize])
    }
}

pub fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    from_wide(&buf[..n.max(0) as usize])
}

pub fn pid_of(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    pid
}

/// Executable file name of a process ("notepad.exe"), cached.
pub fn process_name(pid: u32) -> String {
    static CACHE: OnceLock<Mutex<HashMap<u32, String>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(n) = cache.lock().get(&pid) {
        return n.clone();
    }
    let mut name = String::new();
    unsafe {
        let hp = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if !hp.is_null() {
            let mut buf = vec![0u16; 1024];
            let mut size = buf.len() as u32;
            if QueryFullProcessImageNameW(hp, 0, buf.as_mut_ptr(), &mut size) != 0 {
                let full = from_wide(&buf[..size as usize]);
                name = full.rsplit(['\\', '/']).next().unwrap_or("").to_string();
            }
            CloseHandle(hp);
        }
    }
    let mut c = cache.lock();
    if c.len() > 512 {
        c.clear();
    }
    c.insert(pid, name.clone());
    name
}

fn is_cloaked(hwnd: HWND) -> bool {
    let mut v: u32 = 0;
    let hr = unsafe {
        DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED as u32, &mut v as *mut u32 as *mut _, std::mem::size_of::<u32>() as u32)
    };
    hr == 0 && v != 0
}

/// Visible frame rect (without the invisible resize borders on Windows 10+).
pub fn rect_of(hwnd: HWND) -> Option<Rect> {
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        let hr = DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS as u32,
            &mut r as *mut RECT as *mut _,
            std::mem::size_of::<RECT>() as u32,
        );
        if hr != 0 && GetWindowRect(hwnd, &mut r) == 0 {
            return None;
        }
        Some(Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top))
    }
}

/// Raw outer rect (what SetWindowPos uses).
pub fn outer_rect(hwnd: HWND) -> Option<Rect> {
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        (GetWindowRect(hwnd, &mut r) != 0).then(|| Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top))
    }
}

/// Bounding box of the window's region (its visible part) in screen coordinates; the whole
/// window when it has no region. phase's bar window is tall and mostly clipped away.
pub fn visible_rect(hwnd: HWND) -> Option<Rect> {
    use windows_sys::Win32::Graphics::Gdi::{GetWindowRgnBox, COMPLEXREGION, NULLREGION, SIMPLEREGION};
    let outer = outer_rect(hwnd)?;
    unsafe {
        let mut r: RECT = std::mem::zeroed();
        let kind = GetWindowRgnBox(hwnd, &mut r);
        if kind == SIMPLEREGION || kind == COMPLEXREGION {
            // region coordinates are relative to the window's top-left corner
            return Some(Rect::new(outer.x + r.left, outer.y + r.top, r.right - r.left, r.bottom - r.top));
        }
        if kind == NULLREGION {
            return Some(Rect::new(outer.x, outer.y, 0, 0));
        }
    }
    Some(outer)
}

fn info(hwnd: HWND, fg: HWND) -> WindowInfo {
    let pid = pid_of(hwnd);
    WindowInfo {
        hwnd: hwnd as isize,
        title: title(hwnd),
        process: process_name(pid),
        pid,
        rect: rect_of(hwnd).unwrap_or_default(),
        minimized: unsafe { IsIconic(hwnd) != 0 },
        foreground: hwnd == fg,
    }
}

/// Is this a "real" app window the user would see in Alt+Tab?
fn is_app_window(hwnd: HWND) -> bool {
    unsafe {
        if IsWindowVisible(hwnd) == 0 || !GetWindow(hwnd, GW_OWNER).is_null() {
            return false;
        }
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if ex & WS_EX_TOOLWINDOW != 0 || (ex & WS_EX_NOACTIVATE != 0) {
            return false;
        }
    }
    let t = title(hwnd);
    if t.is_empty() || t == "Program Manager" || t == "Windows Input Experience" {
        return false;
    }
    !is_cloaked(hwnd)
}

/// Visible top-level windows in z-order (topmost first), excluding phase's own.
pub fn list(limit: usize) -> Vec<WindowInfo> {
    struct Ctx {
        out: Vec<HWND>,
        limit: usize,
    }
    unsafe extern "system" fn cb(hwnd: HWND, lp: LPARAM) -> i32 {
        let ctx = &mut *(lp as *mut Ctx);
        if is_app_window(hwnd) && !excluded().lock().contains(&(hwnd as isize)) {
            ctx.out.push(hwnd);
        }
        (ctx.out.len() < ctx.limit) as i32
    }
    let mut ctx = Ctx { out: Vec::new(), limit: limit.max(1) };
    unsafe { EnumWindows(Some(cb), &mut ctx as *mut Ctx as LPARAM) };
    let fg = unsafe { GetForegroundWindow() };
    ctx.out.into_iter().map(|w| info(w, fg)).collect()
}

/// The foreground window, unless it is one of ours (then the topmost app window below it).
pub fn foreground() -> Option<WindowInfo> {
    let fg = unsafe { GetForegroundWindow() };
    if !fg.is_null() && !excluded().lock().contains(&(fg as isize)) {
        let t = title(fg);
        let cls = class_name(fg);
        if !t.is_empty() || cls == "Shell_TrayWnd" || cls == "WorkerW" || cls == "Progman" {
            return Some(info(fg, fg));
        }
    }
    list(1).into_iter().next()
}

/// The topmost app window that is mostly on this monitor.
pub fn topmost_on(monitor: Rect) -> Option<WindowInfo> {
    let area = |r: Rect| r.w as i64 * r.h as i64;
    list(40).into_iter().find(|w| !w.minimized && !w.rect.is_empty() && area(w.rect.intersect(&monitor)) * 2 > area(w.rect))
}

/// Let the app we are about to start come to the front: become "the last input source" (a tagged
/// zero-length mouse move, ignored by the takeover hooks) and pass the right on to any process.
/// Without it an app started while phase is in the background (hands-free voice) can open
/// behind the current window with only a flashing taskbar button.
pub fn grant_foreground() {
    unsafe {
        let nudge = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: 0, dwFlags: MOUSEEVENTF_MOVE, time: 0, dwExtraInfo: INJECT_TAG },
            },
        };
        SendInput(1, &nudge, std::mem::size_of::<INPUT>() as i32);
        windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(u32::MAX); // ASFW_ANY
    }
}

/// v1.4: keys go to the window in front. When that is phase's own bar (the user typed the task
/// there, or tapped the logo), hand the front to the app below it first — "ctrl+t" or a whole
/// message used to land in phase's text box and nothing happened on the screen.
pub fn leave_own() {
    let fg = unsafe { GetForegroundWindow() };
    if fg.is_null() || !excluded().lock().contains(&(fg as isize)) {
        return;
    }
    if let Some(w) = list(1).into_iter().next() {
        bring_to_front(w.hwnd as _);
        std::thread::sleep(std::time::Duration::from_millis(35));
    }
}

/// Bring a window to the foreground, defeating the foreground lock (Alt tap + AttachThreadInput).
pub fn bring_to_front(hwnd: HWND) -> bool {
    unsafe {
        if IsWindow(hwnd) == 0 {
            return false;
        }
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        // A (tagged) zero-length mouse move makes this process "the last input source", which
        // lets SetForegroundWindow through the foreground lock. (The classic Alt tap would also
        // work but pops the menu bar of the current app.)
        let nudge = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: 0, dwFlags: MOUSEEVENTF_MOVE, time: 0, dwExtraInfo: INJECT_TAG },
            },
        };
        SendInput(1, &nudge, std::mem::size_of::<INPUT>() as i32);
        let fg = GetForegroundWindow();
        let cur = GetCurrentThreadId();
        let fg_tid = if fg.is_null() { 0 } else { GetWindowThreadProcessId(fg, std::ptr::null_mut()) };
        let attached = fg_tid != 0 && fg_tid != cur && AttachThreadInput(cur, fg_tid, 1) != 0;
        BringWindowToTop(hwnd);
        let ok = SetForegroundWindow(hwnd) != 0;
        if attached {
            AttachThreadInput(cur, fg_tid, 0);
        }
        ok || GetForegroundWindow() == hwnd
    }
}

/// Best match: exact title > title contains > process name contains (case-insensitive).
pub fn find(query: &str) -> Option<WindowInfo> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return None;
    }
    let q_noexe = q.trim_end_matches(".exe").to_string();
    let wins = list(80);
    wins.iter()
        .find(|w| w.title.to_lowercase() == q)
        .or_else(|| wins.iter().find(|w| w.title.to_lowercase().contains(&q)))
        .or_else(|| wins.iter().find(|w| w.process.to_lowercase().trim_end_matches(".exe") == q_noexe))
        .or_else(|| wins.iter().find(|w| w.process.to_lowercase().contains(&q_noexe)))
        .cloned()
}

/// The window a [`phase_types::WinSel`] means: hwnd > pid > query > the foreground window.
pub fn select(sel: &phase_types::WinSel) -> Option<WindowInfo> {
    let wins = list(80);
    if sel.hwnd != 0 {
        return wins.into_iter().find(|w| w.hwnd == sel.hwnd);
    }
    if sel.pid != 0 {
        // prefer the visible, non-minimized main window of that process
        let mut of: Vec<WindowInfo> = wins.into_iter().filter(|w| w.pid == sel.pid).collect();
        of.sort_by_key(|w| (w.minimized, -(w.rect.w as i64 * w.rect.h as i64)));
        return of.into_iter().next();
    }
    if sel.query.trim().is_empty() {
        return foreground();
    }
    find(&sel.query)
}

/// Minimize / maximize / restore / close (WM_CLOSE) / move-resize / focus.
pub fn window_op(sel: &phase_types::WinSel, op: phase_types::WinOp) -> Option<WindowInfo> {
    use phase_types::WinOp;
    use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, SW_MAXIMIZE, SW_MINIMIZE, WM_CLOSE};
    let w = select(sel)?;
    let hw = h(w.hwnd);
    unsafe {
        match op {
            WinOp::Focus => {
                bring_to_front(hw);
            }
            WinOp::Minimize => {
                ShowWindow(hw, SW_MINIMIZE);
            }
            WinOp::Maximize => {
                ShowWindow(hw, SW_MAXIMIZE);
            }
            WinOp::Restore => {
                ShowWindow(hw, SW_RESTORE);
            }
            WinOp::Close => {
                PostMessageW(hw, WM_CLOSE, 0, 0);
            }
            WinOp::Place(r) => {
                if IsIconic(hw) != 0 {
                    ShowWindow(hw, SW_RESTORE);
                }
                let cur = rect_of(hw).unwrap_or(w.rect);
                let (x, y) = if r.x == i32::MIN { (cur.x, cur.y) } else { (r.x, r.y) };
                let (ww, hh) = if r.w > 0 && r.h > 0 { (r.w, r.h) } else { (cur.w, cur.h) };
                let flags = SWP_NOZORDER | SWP_NOACTIVATE | if r.w > 0 && r.h > 0 { 0 } else { SWP_NOSIZE };
                SetWindowPos(hw, std::ptr::null_mut(), x, y, ww, hh, flags);
            }
        }
    }
    Some(w)
}

pub fn move_to(hwnd: isize, x: i32, y: i32) -> bool {
    unsafe { SetWindowPos(h(hwnd), std::ptr::null_mut(), x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) != 0 }
}

pub fn work_area(x: i32, y: i32) -> Rect {
    unsafe {
        let mon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if !mon.is_null() && GetMonitorInfoW(mon, &mut mi) != 0 {
            let r = mi.rcWork;
            return Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top);
        }
    }
    let (w, h) = screen_size();
    Rect::new(0, 0, w as i32, h as i32)
}

/// Monitor rect (full) containing (x, y).
pub fn monitor_rect(x: i32, y: i32) -> Rect {
    unsafe {
        let mon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if !mon.is_null() && GetMonitorInfoW(mon, &mut mi) != 0 {
            let r = mi.rcMonitor;
            return Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top);
        }
    }
    let (w, h) = screen_size();
    Rect::new(0, 0, w as i32, h as i32)
}

/// Topmost Yes/No box; false on No or after `timeout_s` seconds. Focus goes back afterwards.
pub fn confirm_box(title_s: &str, text: &str, timeout_s: u32) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, IDYES, MB_ICONWARNING, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO,
    };
    let prev = unsafe { GetForegroundWindow() };
    let t = wide(title_s);
    let b = wide(text);
    let flags = MB_YESNO | MB_ICONWARNING | MB_TOPMOST | MB_SETFOREGROUND;
    let r = unsafe {
        match super::proc_address("user32.dll", "MessageBoxTimeoutW") {
            Some(f) if timeout_s > 0 => {
                let f: unsafe extern "system" fn(HWND, *const u16, *const u16, u32, u16, u32) -> i32 =
                    std::mem::transmute(f);
                f(std::ptr::null_mut(), b.as_ptr(), t.as_ptr(), flags, 0, timeout_s.saturating_mul(1000))
            }
            _ => MessageBoxW(std::ptr::null_mut(), b.as_ptr(), t.as_ptr(), flags),
        }
    };
    if !prev.is_null() {
        bring_to_front(prev);
    }
    r == IDYES
}

/// v1.5: the user's Pictures folder, wherever it is (OneDrive moves it).
pub fn pictures_dir() -> Option<std::path::PathBuf> {
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{FOLDERID_Pictures, SHGetKnownFolderPath};
    unsafe {
        let mut p: *mut u16 = std::ptr::null_mut();
        let hr = SHGetKnownFolderPath(&FOLDERID_Pictures, 0, std::ptr::null_mut(), &mut p);
        let mut out = None;
        if hr >= 0 && !p.is_null() {
            let mut n = 0;
            while *p.add(n) != 0 && n < 32_768 {
                n += 1;
            }
            out = Some(std::path::PathBuf::from(String::from_utf16_lossy(std::slice::from_raw_parts(p, n))));
        }
        CoTaskMemFree(p as _);
        out.filter(|d| !d.as_os_str().is_empty())
    }
}
