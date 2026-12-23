//! Windows of all programs: the window server's list for what there is, the Accessibility API for
//! doing something with them.

use crate::ax::{self, El};
use crate::{shell, sys};
use objc2::rc::Retained;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication, NSScreen};
use objc2_application_services::AXUIElement;
use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained, CFString, CFType, CGRect};
use objc2_core_graphics::{CGWindowListCopyWindowInfo, CGWindowListOption};
use objc2_foundation::NSString;
use parking_lot::Mutex;
use phase_types::{Rect, WinOp, WinSel, WindowInfo};
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Duration;

type Dict = CFDictionary<CFString, CFType>;

fn entry(d: &Dict, key: &'static str) -> Option<CFRetained<CFType>> {
    d.get(&CFString::from_static_str(key))
}

fn int(d: &Dict, key: &'static str) -> i64 {
    entry(d, key).and_then(|v| v.downcast_ref::<CFNumber>().and_then(|n| n.as_i64())).unwrap_or(0)
}

fn string(d: &Dict, key: &'static str) -> String {
    entry(d, key).and_then(|v| v.downcast_ref::<CFString>().map(|s| s.to_string())).unwrap_or_default()
}

fn bounds(d: &Dict) -> Option<CGRect> {
    let b = entry(d, "kCGWindowBounds")?;
    let b = b.downcast_ref::<CFDictionary>()?;
    let b: &Dict = unsafe { b.cast_unchecked() };
    let f = |k: &'static str| entry(b, k).and_then(|v| v.downcast_ref::<CFNumber>().and_then(|n| n.as_f64()));
    let mut r = CGRect::ZERO;
    (r.origin.x, r.origin.y, r.size.width, r.size.height) = (f("X")?, f("Y")?, f("Width")?, f("Height")?);
    Some(r)
}

/// One window as the window server tells about it.
struct Seen {
    id: u32,
    pid: i32,
    title: String,
    layer: i64,
    alpha: bool,
    on_screen: bool,
    frame: CGRect,
}

fn ask(option: CGWindowListOption, id: u32) -> Vec<Seen> {
    let Some(a) = CGWindowListCopyWindowInfo(option, id) else { return Vec::new() };
    let a: &objc2_core_foundation::CFArray<CFType> = unsafe { a.cast_unchecked() };
    a.iter()
        .filter_map(|v| {
            let d = v.downcast_ref::<CFDictionary>()?;
            let d: &Dict = unsafe { d.cast_unchecked() };
            Some(Seen {
                id: int(d, "kCGWindowNumber") as u32,
                pid: int(d, "kCGWindowOwnerPID") as i32,
                title: string(d, "kCGWindowName"),
                layer: int(d, "kCGWindowLayer"),
                alpha: entry(d, "kCGWindowAlpha").and_then(|v| v.downcast_ref::<CFNumber>().and_then(|n| n.as_f64())).unwrap_or(1.0) > 0.01,
                on_screen: entry(d, "kCGWindowIsOnscreen").and_then(|v| v.downcast_ref::<objc2_core_foundation::CFBoolean>().map(|b| b.as_bool())).unwrap_or(false),
                frame: bounds(d)?,
            })
        })
        .collect()
}

// ───────────────────────────── programs ─────────────────────────────

fn running(pid: i32) -> Option<Retained<NSRunningApplication>> {
    NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
}

struct App {
    name: String,
    bundle: String,
    /// has windows a person switches to (no helper, no menu bar extra)
    regular: bool,
}

fn app(pid: i32) -> App {
    static CACHE: OnceLock<Mutex<HashMap<i32, (String, String, bool)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some((n, b, r)) = cache.lock().get(&pid) {
        return App { name: n.clone(), bundle: b.clone(), regular: *r };
    }
    let a = running(pid);
    let bundle = a.as_ref().and_then(|a| a.bundleIdentifier()).map(|s| s.to_string()).unwrap_or_default();
    // the bundle's name is the one people know and does not change with the language ("Visual
    // Studio Code"; its program file is called "Electron")
    let name = a
        .as_ref()
        .and_then(|a| a.bundleURL())
        .and_then(|u| u.lastPathComponent())
        .map(|s| s.to_string().trim_end_matches(".app").to_string())
        .or_else(|| a.as_ref().and_then(|a| a.localizedName()).map(|s| s.to_string()))
        .unwrap_or_else(|| crate::system::process_name(pid));
    let regular = a.as_ref().is_some_and(|a| a.activationPolicy() == objc2_app_kit::NSApplicationActivationPolicy::Regular);
    let mut c = cache.lock();
    if c.len() > 512 {
        c.clear();
    }
    if !name.is_empty() {
        c.insert(pid, (name.clone(), bundle.clone(), regular));
    }
    App { name, bundle, regular }
}

/// "TextEdit", "Google Chrome".
pub fn app_name(pid: i32) -> String {
    app(pid).name
}

pub fn bundle_id(pid: i32) -> String {
    app(pid).bundle
}

pub fn pid_of_bundle(id: &str) -> Option<i32> {
    NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(id)).iter().next().map(|a| a.processIdentifier())
}

/// The program that has the keyboard. (NSWorkspace knows it only where a main loop runs.)
fn front_pid() -> Option<i32> {
    let by_ax = || {
        let app = ax::element(&ax::system(), "AXFocusedApplication")?;
        let mut pid = 0i32;
        let e = unsafe { app.pid(std::ptr::NonNull::from(&mut pid)) };
        (e == objc2_application_services::AXError::Success && pid > 0).then_some(pid)
    };
    by_ax().or_else(front_by_process_manager)
}

/// The old Process Manager still knows it, from any thread and without a loop.
fn front_by_process_manager() -> Option<i32> {
    #[repr(C)]
    #[derive(Default)]
    struct Psn {
        high: u32,
        low: u32,
    }
    type Front = unsafe extern "C" fn(*mut Psn) -> i32;
    type PidOf = unsafe extern "C" fn(*const Psn, *mut i32) -> i32;
    static AT: OnceLock<(usize, usize)> = OnceLock::new();
    let (front, pid_of) = *AT.get_or_init(|| unsafe {
        (libc::dlsym(libc::RTLD_DEFAULT, c"GetFrontProcess".as_ptr()) as usize, libc::dlsym(libc::RTLD_DEFAULT, c"GetProcessPID".as_ptr()) as usize)
    });
    if front == 0 || pid_of == 0 {
        return None;
    }
    let (front, pid_of): (Front, PidOf) = unsafe { (std::mem::transmute::<usize, Front>(front), std::mem::transmute::<usize, PidOf>(pid_of)) };
    let (mut p, mut pid) = (Psn::default(), 0i32);
    (unsafe { front(&mut p) == 0 && pid_of(&p, &mut pid) == 0 } && pid > 0).then_some(pid)
}

/// Is phase itself in front (its bar has the keyboard)?
pub fn own_in_front() -> bool {
    front_pid() == Some(std::process::id() as i32)
}

/// Does the app answer the Accessibility API?
pub fn answers(pid: i32) -> bool {
    pid > 0 && ax::text(&ax::app(pid), "AXRole").is_some()
}

/// For the probe: what the system says about an app and its surroundings, in plain lines.
pub fn explain(pid: i32) -> Vec<String> {
    let app = ax::app(pid);
    let mut v = vec![format!(
        "keyboard: by Accessibility {:?}, by Process Manager {:?}, by NSWorkspace {:?}",
        ax::element(&ax::system(), "AXFocusedApplication").map(|a| {
            let mut p = 0i32;
            let _ = unsafe { a.pid(std::ptr::NonNull::from(&mut p)) };
            format!("{p} {}", app_name(p))
        }),
        front_by_process_manager().map(|p| format!("{p} {}", app_name(p))),
        objc2_app_kit::NSWorkspace::sharedWorkspace().frontmostApplication().map(|a| format!("{} {}", a.processIdentifier(), app_name(a.processIdentifier()))),
    )];
    for a in ["AXRole", "AXWindows", "AXFocusedWindow", "AXMainWindow", "AXFrontmost", "AXFocusedUIElement"] {
        v.push(format!("{pid} {}: {a} → {}", app_name(pid), ax::answer(&app, a)));
    }
    for s in ask(CGWindowListOption::OptionOnScreenOnly, 0).iter().take(14) {
        v.push(format!("on screen: {} {} “{}” layer {} {:?}", s.pid, app_name(s.pid), s.title, s.layer, sys::to_rect(s.frame)));
    }
    v
}

// ───────────────────────────── the list ─────────────────────────────

fn info(s: &Seen, front: u32) -> WindowInfo {
    let name = app_name(s.pid);
    WindowInfo {
        hwnd: s.id as isize,
        // without the Screen Recording permission titles are missing
        title: if s.title.is_empty() { name.clone() } else { s.title.clone() },
        process: name,
        pid: s.pid as u32,
        rect: sys::to_rect(s.frame),
        minimized: !s.on_screen,
        foreground: s.id == front,
    }
}

/// Windows a person would call one: on the usual layer, of a sensible size, not phase's own.
fn normal(s: &Seen) -> bool {
    s.layer == 0 && s.alpha && s.frame.size.width >= 40.0 && s.frame.size.height >= 30.0 && s.pid != std::process::id() as i32
}

fn on_screen() -> Vec<Seen> {
    ask(CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements, 0).into_iter().filter(normal).collect()
}

/// Top-level windows, topmost first, then those that are minimized or on another space.
pub fn list(limit: usize) -> Vec<WindowInfo> {
    let mut all = on_screen();
    let shown: Vec<u32> = all.iter().map(|s| s.id).collect();
    if all.len() < limit {
        let hidden = ask(CGWindowListOption::OptionAll | CGWindowListOption::ExcludeDesktopElements, 0);
        // apps keep many windows nobody ever sees; the ones that count have a title
        all.extend(hidden.into_iter().filter(|s| !s.on_screen && normal(s) && !s.title.trim().is_empty() && s.frame.size.height > 80.0 && !shown.contains(&s.id) && app(s.pid).regular));
    }
    all.truncate(limit.max(1));
    let front = front_of(&all).unwrap_or(0);
    all.iter().map(|s| info(s, front)).collect()
}

/// Which of these has the keyboard: the topmost one of the app in front.
fn front_of(all: &[Seen]) -> Option<u32> {
    let pid = front_pid().filter(|p| *p != std::process::id() as i32);
    match pid {
        Some(p) => all.iter().find(|s| s.pid == p && s.on_screen).map(|s| s.id),
        None => all.iter().find(|s| s.on_screen).map(|s| s.id),
    }
}

/// The window in front, unless it is phase's own (then the topmost one below it). An app without a
/// window (Finder's desktop) is told with hwnd 0.
pub fn foreground() -> Option<WindowInfo> {
    let all = on_screen();
    let front = front_of(&all);
    if let Some(s) = front.and_then(|f| all.iter().find(|s| s.id == f)) {
        return Some(info(s, s.id));
    }
    let pid = front_pid().filter(|p| *p != std::process::id() as i32);
    match pid {
        Some(p) => {
            let name = app_name(p);
            Some(WindowInfo { hwnd: 0, title: name.clone(), process: name, pid: p as u32, rect: sys::screen(), minimized: false, foreground: true })
        }
        None => all.first().map(|s| info(s, s.id)),
    }
}

pub fn rect_of(hwnd: isize) -> Option<Rect> {
    if let Some(r) = shell::known_rect(hwnd) {
        return Some(r);
    }
    let id = u32::try_from(hwnd).ok().filter(|h| *h != 0)?;
    ask(CGWindowListOption::OptionIncludingWindow, id).into_iter().find(|s| s.id == id).map(|s| sys::to_rect(s.frame))
}

/// Best match: exact title > title contains > app's name > app's name contains (any case).
pub fn find(query: &str) -> Option<WindowInfo> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return None;
    }
    let bare = q.trim_end_matches(".exe").trim_end_matches(".app").to_string();
    let wins = list(80);
    wins.iter()
        .find(|w| w.title.to_lowercase() == q)
        .or_else(|| wins.iter().find(|w| w.title.to_lowercase().contains(&q)))
        .or_else(|| wins.iter().find(|w| w.process.to_lowercase() == bare))
        .or_else(|| wins.iter().find(|w| w.process.to_lowercase().contains(&bare)))
        .cloned()
}

/// The window a [`WinSel`] means: handle > pid > words > the one in front.
fn select(sel: &WinSel) -> Option<WindowInfo> {
    if sel.hwnd != 0 {
        return list(80).into_iter().find(|w| w.hwnd == sel.hwnd);
    }
    if sel.pid != 0 {
        let mut of: Vec<WindowInfo> = list(80).into_iter().filter(|w| w.pid == sel.pid).collect();
        of.sort_by_key(|w| (w.minimized, -(w.rect.w as i64 * w.rect.h as i64)));
        return of.into_iter().next();
    }
    if sel.query.trim().is_empty() {
        return foreground();
    }
    find(&sel.query)
}

// ───────────────────────────── doing something ─────────────────────────────

/// The Accessibility API's element for a window of the list.
pub fn ax_window(app: &AXUIElement, id: u32) -> Option<El> {
    if id == 0 {
        return None;
    }
    let all = ax::elements(app, "AXWindows");
    if let Some(i) = all.iter().position(|w| ax::window_number(w) == id) {
        return all.into_iter().nth(i);
    }
    // no numbers to be had: the same place and size will do
    let want = ask(CGWindowListOption::OptionIncludingWindow, id).into_iter().find(|s| s.id == id)?.frame;
    all.into_iter().find(|w| {
        ax::frame(w).is_some_and(|f| {
            (f.origin.x - want.origin.x).abs() < 2.0 && (f.origin.y - want.origin.y).abs() < 2.0 && (f.size.width - want.size.width).abs() < 2.0 && (f.size.height - want.size.height).abs() < 2.0
        })
    })
}

fn ax_of(w: &WindowInfo) -> Option<El> {
    ax_window(&ax::app(w.pid as i32), w.hwnd as u32)
}

pub fn bring_to_front(w: &WindowInfo) -> bool {
    let pid = w.pid as i32;
    let app = ax::app(pid);
    if let Some(win) = ax_window(&app, w.hwnd as u32) {
        if ax::flag(&win, "AXMinimized") == Some(true) {
            ax::set_flag(&win, "AXMinimized", false);
        }
        ax::set_flag(&win, "AXMain", true);
        ax::act(&win, "AXRaise");
    }
    // the Accessibility API may switch apps from the background; NSRunningApplication only when
    // phase itself is in front (macOS 14)
    let ok = ax::set_flag(&app, "AXFrontmost", true);
    let also = running(pid).is_some_and(|a| {
        if a.isHidden() {
            a.unhide();
        }
        a.activateWithOptions(NSApplicationActivationOptions::empty())
    });
    ok || also
}

/// Keys go to the app in front. When that is phase's own bar, hand the front to the app below it
/// first: a whole message used to land in phase's text box.
pub fn leave_own() {
    if front_pid() != Some(std::process::id() as i32) {
        return;
    }
    if let Some(w) = on_screen().first().map(|s| info(s, 0)) {
        bring_to_front(&w);
        for _ in 0..20 {
            std::thread::sleep(Duration::from_millis(15));
            if front_pid() == Some(w.pid as i32) {
                break;
            }
        }
    }
}

/// Where a window was before it was maximized.
fn before() -> &'static Mutex<HashMap<isize, Rect>> {
    static B: OnceLock<Mutex<HashMap<isize, Rect>>> = OnceLock::new();
    B.get_or_init(Default::default)
}

fn place(el: &AXUIElement, r: Rect, size: bool) {
    let s = sys::scale();
    let p = |v: i32| crate::px::pt(v, s);
    ax::set_position(el, p(r.x), p(r.y));
    if size {
        ax::set_size(el, p(r.w), p(r.h));
        // a window that was too large for the place it came from is pushed around: once more
        ax::set_position(el, p(r.x), p(r.y));
    }
}

pub fn window_op(sel: &WinSel, op: WinOp) -> Option<WindowInfo> {
    let w = select(sel)?;
    if op == WinOp::Focus {
        bring_to_front(&w);
        return Some(w);
    }
    let el = ax_of(&w)?;
    let whole = ax::flag(&el, "AXFullScreen") == Some(true);
    match op {
        WinOp::Focus => {}
        WinOp::Minimize => {
            if whole {
                ax::set_flag(&el, "AXFullScreen", false);
                std::thread::sleep(Duration::from_millis(900)); // it slides back first
            }
            ax::set_flag(&el, "AXMinimized", true);
        }
        WinOp::Maximize => {
            // the green button means full screen or "as large as it likes": fill the space between
            // menu bar and Dock instead, which is what maximizing means elsewhere
            let (cx, cy) = w.rect.center();
            let area = work_area(cx, cy);
            if !whole && w.rect != area {
                before().lock().insert(w.hwnd, w.rect);
                place(&el, area, true);
            }
        }
        WinOp::Restore => {
            if whole {
                ax::set_flag(&el, "AXFullScreen", false);
            } else if ax::flag(&el, "AXMinimized") == Some(true) {
                ax::set_flag(&el, "AXMinimized", false);
            } else if let Some(r) = before().lock().remove(&w.hwnd) {
                place(&el, r, true);
            }
        }
        WinOp::Close => {
            let button = ax::element(&el, "AXCloseButton")?;
            ax::act(&button, "AXPress");
        }
        WinOp::Place(r) => {
            if ax::flag(&el, "AXMinimized") == Some(true) {
                ax::set_flag(&el, "AXMinimized", false);
            }
            let r = if r.x == i32::MIN { Rect::new(w.rect.x, w.rect.y, r.w, r.h) } else { r };
            place(&el, r, r.w > 0 && r.h > 0);
        }
    }
    Some(w)
}

pub fn move_to(hwnd: isize, x: i32, y: i32) -> bool {
    if shell::is_own(hwnd) {
        return shell::move_to(hwnd, (x, y));
    }
    let Some(w) = list(80).into_iter().find(|w| w.hwnd == hwnd) else { return false };
    ax_of(&w).is_some_and(|el| {
        let s = sys::scale();
        ax::set_position(&el, crate::px::pt(x, s), crate::px::pt(y, s))
    })
}

// ───────────────────────────── displays ─────────────────────────────

/// (whole display, display without menu bar and Dock), the main one first.
pub fn displays() -> Vec<(Rect, Rect)> {
    // reading the list is safe from any thread; AppKit only asks for the main one because it may
    // change under a reader's hands
    let m = unsafe { MainThreadMarker::new_unchecked() };
    let main_h = sys::main_bounds().size.height;
    let s = sys::scale();
    let of = |f: objc2_foundation::NSRect| crate::px::rect(f.origin.x, crate::px::flip(f.origin.y, f.size.height, main_h), f.size.width, f.size.height, s);
    NSScreen::screens(m).iter().map(|d| (of(d.frame()), of(d.visibleFrame()))).collect()
}

/// The display a point is on (the nearest one): without menu bar and Dock.
pub fn work_area(x: i32, y: i32) -> Rect {
    let all = displays();
    let far = |r: &Rect| {
        let d = |v: i32, a: i32, len: i32| (a - v).max(v - (a + len - 1)).max(0) as i64;
        let (dx, dy) = (d(x, r.x, r.w), d(y, r.y, r.h));
        dx * dx + dy * dy
    };
    all.iter().min_by_key(|(whole, _)| far(whole)).map(|(_, work)| *work).unwrap_or_else(sys::screen)
}
