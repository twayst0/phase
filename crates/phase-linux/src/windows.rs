//! Top-level windows: who is there, who is in front, bringing one to the front, moving it. On X11
//! through the window manager (EWMH). Under Wayland only the compositor knows; see `wayland.rs`.

use crate::x::{self, X};
use parking_lot::Mutex;
use phase_types::{Rect, WinOp, WinSel, WindowInfo};
use std::collections::HashSet;
use std::sync::OnceLock;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{AtomEnum, ConfigureWindowAux, ConnectionExt as _, InputFocus, MapState, Window};
use x11rb::CURRENT_TIME;

/// Windows phase must never report (its bar, the agent cursor).
pub fn excluded() -> &'static Mutex<HashSet<isize>> {
    static E: OnceLock<Mutex<HashSet<isize>>> = OnceLock::new();
    E.get_or_init(|| Mutex::new(HashSet::new()))
}

/// The name of a program ("firefox"), from its process id.
pub fn process_name(pid: u32) -> String {
    if pid == 0 {
        return String::new();
    }
    // the file behind it; for scripts and wrappers the name it gave itself says more
    let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default().trim().to_string();
    let exe = std::fs::read_link(format!("/proc/{pid}/exe"))
        .ok()
        .and_then(|p| p.file_name().map(|f| f.to_string_lossy().trim_end_matches(" (deleted)").to_string()))
        .unwrap_or_default();
    let runner = ["python", "perl", "node", "java", "bash", "sh", "dash", "gjs", "wine", "electron", "bwrap"].iter().any(|r| exe.starts_with(r));
    if exe.is_empty() || (runner && !comm.is_empty()) {
        comm
    } else {
        exe
    }
}

fn title(x: &X, w: Window) -> String {
    let t = x.text(w, x.atoms._NET_WM_NAME);
    if t.is_empty() {
        x.text(w, AtomEnum::WM_NAME.into())
    } else {
        t
    }
}

fn active(x: &X) -> Window {
    x.cards(x.root, x.atoms._NET_ACTIVE_WINDOW).first().copied().unwrap_or(0)
}

/// What the user sees of a window: with the frame the window manager put around it, without the
/// shadow a GTK program drew around itself.
fn seen(x: &X, w: Window) -> Option<Rect> {
    let r = x.rect(w)?;
    let f = x.cards(w, x.atoms._NET_FRAME_EXTENTS);
    let g = x.cards(w, x.atoms._GTK_FRAME_EXTENTS);
    let r = match (f.as_slice(), g.as_slice()) {
        (_, [l, ri, t, b]) if l + ri + t + b > 0 => Rect::new(r.x + *l as i32, r.y + *t as i32, r.w - (*l + *ri) as i32, r.h - (*t + *b) as i32),
        ([l, ri, t, b], _) => Rect::new(r.x - *l as i32, r.y - *t as i32, r.w + (*l + *ri) as i32, r.h + (*t + *b) as i32),
        _ => r,
    };
    Some(r)
}

/// The window itself (elements count from its corner), in screen pixels.
pub fn inner(id: isize) -> Option<Rect> {
    x::get()?.rect(id as Window).map(x::from_x)
}

/// How much of a window's own area is the shadow a GTK program draws: left, right, top, bottom.
pub fn shadow(id: isize) -> (i32, i32, i32, i32) {
    match x::get().map(|x| x.cards(id as Window, x.atoms._GTK_FRAME_EXTENTS)).as_deref() {
        Some([l, r, t, b]) => (*l as i32, *r as i32, *t as i32, *b as i32),
        _ => (0, 0, 0, 0),
    }
}

fn has_state(x: &X, w: Window, s: u32) -> bool {
    x.cards(w, x.atoms._NET_WM_STATE).contains(&s)
}

fn info(x: &X, w: Window, front: Window) -> Option<WindowInfo> {
    let pid = x.cards(w, x.atoms._NET_WM_PID).first().copied().unwrap_or(0);
    let mut process = process_name(pid);
    if process.is_empty() {
        // a program in a sandbox or on another machine: its class is what is left
        process = x.text(w, AtomEnum::WM_CLASS.into()).split('\0').next_back().unwrap_or("").to_lowercase();
    }
    Some(WindowInfo {
        hwnd: w as isize,
        title: title(x, w),
        process,
        pid,
        rect: x::from_x(seen(x, w)?),
        minimized: has_state(x, w, x.atoms._NET_WM_STATE_HIDDEN),
        foreground: w == front,
    })
}

fn is_app(x: &X, w: Window) -> bool {
    let ty = x.cards(w, x.atoms._NET_WM_WINDOW_TYPE);
    !(ty.contains(&x.atoms._NET_WM_WINDOW_TYPE_DOCK) || ty.contains(&x.atoms._NET_WM_WINDOW_TYPE_DESKTOP) || has_state(x, w, x.atoms._NET_WM_STATE_SKIP_TASKBAR))
}

/// Client windows, the topmost first.
fn stacking(x: &X) -> Vec<Window> {
    let mut v = x.cards(x.root, x.atoms._NET_CLIENT_LIST_STACKING);
    if v.is_empty() {
        v = x.cards(x.root, x.atoms._NET_CLIENT_LIST);
    }
    if v.is_empty() {
        // no window manager that keeps a list (a bare X server): what is mapped
        v = x
            .conn
            .query_tree(x.root)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|t| t.children)
            .unwrap_or_default()
            .into_iter()
            .filter(|w| {
                x.conn.get_window_attributes(*w).ok().and_then(|c| c.reply().ok()).is_some_and(|a| a.map_state == MapState::VIEWABLE && !a.override_redirect)
            })
            .collect();
    }
    v.reverse();
    v
}

/// Windows with a title in z-order (topmost first), without phase's own.
pub fn list(limit: usize) -> Vec<WindowInfo> {
    let Some(x) = x::get() else { return vec![] };
    let front = active(x);
    let ours = excluded().lock().clone();
    stacking(x)
        .into_iter()
        .filter(|w| !ours.contains(&(*w as isize)) && is_app(x, *w))
        .filter_map(|w| info(x, w, front))
        .filter(|w| !w.title.is_empty())
        .take(limit.max(1))
        .collect()
}

/// The window in front, unless it is one of ours (then the topmost one below it).
pub fn foreground() -> Option<WindowInfo> {
    let x = x::get()?;
    let a = active(x);
    if a != 0 && !excluded().lock().contains(&(a as isize)) {
        if let Some(i) = info(x, a, a).filter(|i| !i.title.is_empty() || !i.process.is_empty()) {
            return Some(i);
        }
    }
    list(1).into_iter().find(|w| !w.minimized)
}

/// Is one of phase's own windows in front?
pub fn own_in_front() -> bool {
    x::get().map(active).is_some_and(|a| a != 0 && excluded().lock().contains(&(a as isize)))
}

pub fn bring_to_front(id: isize) -> bool {
    let Some(x) = x::get() else { return false };
    let w = id as Window;
    // 2 = "a pager asks": window managers do not hold such a request back as a focus thief
    let cur = active(x);
    let _ = x.tell_wm(w, x.atoms._NET_ACTIVE_WINDOW, [2, CURRENT_TIME, cur, 0, 0]);
    for _ in 0..12 {
        std::thread::sleep(std::time::Duration::from_millis(15));
        if active(x) == w {
            return true;
        }
    }
    if x.cards(x.root, x.atoms._NET_CLIENT_LIST).is_empty() {
        let _ = x.conn.configure_window(w, &ConfigureWindowAux::new().stack_mode(x11rb::protocol::xproto::StackMode::ABOVE));
        let _ = x.conn.set_input_focus(InputFocus::PARENT, w, CURRENT_TIME);
        let _ = x.conn.flush();
        return true;
    }
    false
}

/// Keys go to the window in front. When that is phase's own bar, the app below it comes first.
pub fn leave_own() {
    if own_in_front() {
        if let Some(w) = list(1).into_iter().next() {
            bring_to_front(w.hwnd);
        }
    }
}

/// Best match: exact title > title contains > program name > program name contains.
pub fn find_in(wins: &[WindowInfo], query: &str) -> Option<WindowInfo> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return None;
    }
    let q_noexe = q.trim_end_matches(".exe").to_string();
    wins.iter()
        .find(|w| w.title.to_lowercase() == q)
        .or_else(|| wins.iter().find(|w| w.title.to_lowercase().contains(&q)))
        .or_else(|| wins.iter().find(|w| w.process.to_lowercase() == q_noexe))
        .or_else(|| wins.iter().find(|w| w.process.to_lowercase().contains(&q_noexe)))
        .cloned()
}

/// The window a [`WinSel`] means: id > pid > query > the window in front.
pub fn select_in(wins: Vec<WindowInfo>, sel: &WinSel, front: impl FnOnce() -> Option<WindowInfo>) -> Option<WindowInfo> {
    if sel.hwnd != 0 {
        return wins.into_iter().find(|w| w.hwnd == sel.hwnd);
    }
    if sel.pid != 0 {
        let mut of: Vec<WindowInfo> = wins.into_iter().filter(|w| w.pid == sel.pid).collect();
        of.sort_by_key(|w| (w.minimized, -(w.rect.w as i64 * w.rect.h as i64)));
        return of.into_iter().next();
    }
    if sel.query.trim().is_empty() {
        return front();
    }
    find_in(&wins, &sel.query)
}

pub fn window_op(sel: &WinSel, op: WinOp) -> Option<WindowInfo> {
    let x = x::get()?;
    let w = select_in(list(80), sel, foreground)?;
    let id = w.hwnd as Window;
    let (vert, horz) = (x.atoms._NET_WM_STATE_MAXIMIZED_VERT, x.atoms._NET_WM_STATE_MAXIMIZED_HORZ);
    let state = |on: u32| x.tell_wm(id, x.atoms._NET_WM_STATE, [on, vert, horz, 2, 0]);
    match op {
        WinOp::Focus => {
            bring_to_front(w.hwnd);
        }
        // 3 = IconicState
        WinOp::Minimize => {
            let _ = x.tell_wm(id, x.atoms.WM_CHANGE_STATE, [3, 0, 0, 0, 0]);
        }
        WinOp::Maximize => {
            let _ = state(1);
        }
        WinOp::Restore => {
            if w.minimized {
                bring_to_front(w.hwnd);
            } else {
                let _ = state(0);
            }
        }
        WinOp::Close => {
            let _ = x.tell_wm(id, x.atoms._NET_CLOSE_WINDOW, [CURRENT_TIME, 2, 0, 0, 0]);
        }
        WinOp::Place(r) => {
            let _ = state(0);
            let (px, py) = if r.x == i32::MIN { (w.rect.x, w.rect.y) } else { (r.x, r.y) };
            let (pw, ph) = if r.w > 0 && r.h > 0 { (r.w, r.h) } else { (w.rect.w, w.rect.h) };
            place(x, id, Rect::new(px, py, pw, ph));
        }
    }
    Some(w)
}

/// Put what the user sees of a window at `r`: the window manager is told the size without its own
/// frame (gravity NorthWest places the frame), with a GTK program's shadow.
fn place(x: &X, id: Window, r: Rect) {
    let f = x.cards(id, x.atoms._NET_FRAME_EXTENTS);
    let (sl, sr, st, sb) = shadow(id as isize);
    let (fw, fh) = match f.as_slice() {
        [l, ri, t, b] if sl + sr + st + sb == 0 => ((l + ri) as i32, (t + b) as i32),
        _ => (0, 0),
    };
    let (ox, oy) = x::to_x(r.x - sl, r.y - st);
    let (w, h) = ((r.w - fw + sl + sr).max(1), (r.h - fh + st + sb).max(1));
    // gravity 1 (NorthWest), x|y|width|height given, source 2
    let flags = 1u32 | 0b1111 << 8 | 2 << 12;
    let _ = x.tell_wm(id, x.atoms._NET_MOVERESIZE_WINDOW, [flags, ox as u32, oy as u32, w as u32, h as u32]);
}

/// Where the engine has put which of phase's windows last (X coordinates).
static MOVED: Mutex<Option<(isize, i32, i32)>> = Mutex::new(None);

pub fn moved_to(id: isize) -> Option<(i32, i32)> {
    MOVED.lock().filter(|m| m.0 == id).map(|m| (m.1, m.2))
}

/// Move one of phase's own windows (keeps its size).
pub fn move_to(id: isize, px: i32, py: i32) -> bool {
    let Some(x) = x::get() else { return false };
    let (ox, oy) = x::to_x(px, py);
    *MOVED.lock() = Some((id, ox, oy));
    if crate::wayland::place_bar(ox, oy) {
        return true;
    }
    let ok = x.conn.configure_window(id as Window, &ConfigureWindowAux::new().x(ox).y(oy)).is_ok();
    ok && x.conn.flush().is_ok()
}

/// The monitor under a point without the panels, in X coordinates in and out.
pub fn work_area_x(px: i32, py: i32) -> Rect {
    let mons = x::monitors();
    let mon = mons
        .iter()
        .map(|m| m.0)
        .find(|r| r.contains(px, py))
        .or_else(|| mons.first().map(|m| m.0))
        .unwrap_or(Rect::new(0, 0, 1280, 720));
    let Some(x) = x::get() else { return mon };
    // one rectangle per desktop, over all monitors: good for one monitor, and for the edge the
    // panel is on when there are more
    let desk = x.cards(x.root, x.atoms._NET_CURRENT_DESKTOP).first().copied().unwrap_or(0) as usize;
    let wa = x.cards(x.root, x.atoms._NET_WORKAREA);
    let r = wa.chunks_exact(4).nth(desk).or_else(|| wa.chunks_exact(4).next()).map(|c| Rect::new(c[0] as i32, c[1] as i32, c[2] as i32, c[3] as i32));
    match r.map(|r| r.intersect(&mon)) {
        Some(r) if r.w > mon.w / 2 && r.h > mon.h / 2 => r,
        _ => mon,
    }
}

pub fn work_area(px: i32, py: i32) -> Rect {
    let (ax, ay) = x::to_x(px, py);
    x::from_x(work_area_x(ax, ay))
}

pub fn is_viewable(id: isize) -> bool {
    x::get().and_then(|x| x.conn.get_window_attributes(id as Window).ok()?.reply().ok()).is_some_and(|a| a.map_state == MapState::VIEWABLE)
}

/// The part of a window that is there to see and to click (its shape), in screen pixels.
pub fn visible_rect(id: isize) -> Option<Rect> {
    use x11rb::protocol::shape::{ConnectionExt as _, SK};
    let x = x::get()?;
    let r = x.rect(id as Window)?;
    let parts = x.conn.shape_get_rectangles(id as Window, SK::INPUT).ok()?.reply().ok()?.rectangles;
    let mut it = parts.iter().map(|p| Rect::new(p.x as i32, p.y as i32, p.width as i32, p.height as i32));
    let Some(first) = it.next() else { return Some(x::from_x(Rect::new(r.x, r.y, 0, 0))) };
    let b = it.fold(first, |a, p| {
        let (x1, y1) = (a.x.min(p.x), a.y.min(p.y));
        Rect::new(x1, y1, (a.x + a.w).max(p.x + p.w) - x1, (a.y + a.h).max(p.y + p.h) - y1)
    });
    let b = b.intersect(&Rect::new(0, 0, r.w, r.h));
    Some(x::from_x(Rect::new(r.x + b.x, r.y + b.y, b.w, b.h)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(id: isize, title: &str, process: &str, pid: u32) -> WindowInfo {
        WindowInfo { hwnd: id, title: title.into(), process: process.into(), pid, rect: Rect::new(0, 0, 100 * id as i32, 100), ..Default::default() }
    }

    #[test]
    fn the_window_that_is_meant() {
        let v = vec![w(1, "Notes — Text Editor", "gnome-text-editor", 10), w(2, "Mozilla Firefox", "firefox", 11), w(3, "Text", "xterm", 12), w(4, "big", "firefox", 11)];
        assert_eq!(find_in(&v, "text").unwrap().hwnd, 3, "the exact title first");
        assert_eq!(find_in(&v, "notes").unwrap().hwnd, 1);
        assert_eq!(find_in(&v, "firefox.exe").unwrap().hwnd, 2, "a Windows habit does no harm");
        assert!(find_in(&v, " ").is_none() && find_in(&v, "gimp").is_none());
        let sel = |q: &str, pid, hwnd| select_in(v.clone(), &WinSel { query: q.into(), pid, hwnd }, || Some(w(9, "front", "x", 1))).map(|w| w.hwnd);
        assert_eq!((sel("text", 11, 3), sel("text", 11, 0), sel("", 0, 0)), (Some(3), Some(4), Some(9)));
    }
}
