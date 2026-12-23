//! phase's own bar as an X11 window: where it is, what of it can be clicked, showing it without
//! taking the keyboard. All coordinates here are the X server's (all monitors together), and all
//! functions may be called from any thread.

use crate::x::{self, X};
use phase_types::Rect;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use x11rb::connection::Connection;
use x11rb::protocol::shape::{ConnectionExt as _, SK, SO};
use x11rb::protocol::xproto::{AtomEnum, ClipOrdering, ConfigureWindowAux, ConnectionExt as _, PropMode, Rectangle, Window};
use x11rb::wrapper::ConnectionExt as _;

/// May phase's own pictures show the bar? (`ui.hide_from_capture`)
static SHOWN_IN_PICTURES: AtomicBool = AtomicBool::new(false);

pub fn show_in_pictures(on: bool) {
    SHOWN_IN_PICTURES.store(on, Ordering::Relaxed);
}

pub(crate) fn shown_in_pictures() -> bool {
    SHOWN_IN_PICTURES.load(Ordering::Relaxed)
}

/// Rounded rectangles → rows of pixels: (left, top, right, bottom, corner radius), window coordinates.
pub fn rows(rects: &[(i32, i32, i32, i32, i32)]) -> Vec<(i32, i32, i32, i32)> {
    let mut out: Vec<(i32, i32, i32, i32)> = Vec::new();
    for &(l, t, r, b, radius) in rects {
        let rad = radius.clamp(0, ((r - l).min(b - t) / 2).max(0));
        let inset = |d: i32| {
            // how far the corner is cut away `d` rows from the edge
            if d >= rad {
                return 0;
            }
            let y = rad as f64 - d as f64 - 0.5;
            (rad as f64 - ((rad * rad) as f64 - y * y).max(0.0).sqrt()).round() as i32
        };
        for d in 0..rad {
            let i = inset(d);
            out.push((l + i, t + d, r - l - 2 * i, 1));
            out.push((l + i, b - 1 - d, r - l - 2 * i, 1));
        }
        if b - t > 2 * rad {
            out.push((l, t + rad, r - l, b - t - 2 * rad));
        }
    }
    out.retain(|r| r.2 > 0 && r.3 > 0);
    out
}

/// Only these parts can be clicked; everything else goes to the window below. Without a compositor
/// the rest is cut away altogether (it would be black).
pub fn set_shape(id: isize, rects: &[(i32, i32, i32, i32, i32)]) -> bool {
    let Some(x) = x::get() else { return false };
    let r: Vec<Rectangle> = rows(rects).into_iter().map(|(x, y, w, h)| Rectangle { x: x as i16, y: y as i16, width: w as u16, height: h as u16 }).collect();
    if r.is_empty() {
        return false;
    }
    let ok = x.conn.shape_rectangles(SO::SET, SK::INPUT, ClipOrdering::UNSORTED, id as Window, 0, 0, &r).is_ok();
    if !x.composited() && !x::wayland() {
        let _ = x.conn.shape_rectangles(SO::SET, SK::BOUNDING, ClipOrdering::UNSORTED, id as Window, 0, 0, &r);
    }
    ok && x.conn.flush().is_ok()
}

pub fn rect(id: isize) -> Option<Rect> {
    x::get()?.rect(id as Window)
}

pub fn move_to(id: isize, px: i32, py: i32) -> bool {
    configure(id, ConfigureWindowAux::new().x(px).y(py))
}

pub fn set_rect(id: isize, r: Rect) -> bool {
    configure(id, ConfigureWindowAux::new().x(r.x).y(r.y).width(r.w.max(1) as u32).height(r.h.max(1) as u32))
}

fn configure(id: isize, aux: ConfigureWindowAux) -> bool {
    x::get().is_some_and(|x| x.conn.configure_window(id as Window, &aux).is_ok() && x.conn.flush().is_ok())
}

pub fn is_front(id: isize) -> bool {
    x::get().is_some_and(|x| x.cards(x.root, x.atoms._NET_ACTIVE_WINDOW).first() == Some(&(id as u32)))
}

/// All monitors without their panels, the primary one first.
pub fn work_areas() -> Vec<Rect> {
    x::monitors().iter().map(|(m, _)| crate::windows::work_area_x(m.x + m.w / 2, m.y + m.h / 2)).collect()
}

/// The pointer, in the X server's coordinates.
pub fn cursor() -> Option<(i32, i32)> {
    let o = x::origin();
    x::get()?;
    let c = crate::input::cursor_pos();
    Some((c.0 + o.0, c.1 + o.1))
}

// ── the browser that listens ─────────────────────────────────────────────────────────────────

/// Windows of a process and of what it started.
fn of_process(x: &X, pid: u32) -> Vec<Window> {
    x.cards(x.root, x.atoms._NET_CLIENT_LIST)
        .into_iter()
        .filter(|w| {
            let p = x.cards(*w, x.atoms._NET_WM_PID).first().copied().unwrap_or(0);
            p != 0 && (p == pid || crate::misc::is_child_of(p, pid))
        })
        .collect()
}

/// phase's own browser window for speech stays open (a hidden or minimized page stops listening),
/// but nobody sees it: cut down to one pixel, without a place in the taskbar, and the window the
/// user was in gets the keyboard back.
pub fn hide_browser_windows(pid: u32, front_before: isize, wait: Duration) {
    let Some(x) = x::get() else { return };
    let t0 = std::time::Instant::now();
    let mut done: Vec<Window> = Vec::new();
    while t0.elapsed() < wait {
        for w in of_process(x, pid) {
            if done.contains(&w) {
                continue;
            }
            let dot = [Rectangle { x: 0, y: 0, width: 1, height: 1 }];
            let _ = x.conn.shape_rectangles(SO::SET, SK::BOUNDING, ClipOrdering::UNSORTED, w, 0, 0, &dot);
            let _ = x.conn.shape_rectangles(SO::SET, SK::INPUT, ClipOrdering::UNSORTED, w, 0, 0, &[]);
            let _ = x.conn.change_property32(PropMode::REPLACE, w, x.atoms._NET_WM_WINDOW_OPACITY, AtomEnum::CARDINAL, &[0]);
            // 1 = add; source 2
            let _ = x.tell_wm(w, x.atoms._NET_WM_STATE, [1, x.atoms._NET_WM_STATE_SKIP_TASKBAR, x.atoms._NET_WM_STATE_SKIP_PAGER, 2, 0]);
            let _ = x.tell_wm(w, x.atoms._NET_WM_STATE, [1, x.atoms._NET_WM_STATE_BELOW, 0, 2, 0]);
            crate::windows::excluded().lock().insert(w as isize);
            if x::wayland() {
                // (the page gives the window its name a moment after it is there)
                for _ in 0..20 {
                    let name = x.text(w, x.atoms._NET_WM_NAME);
                    if crate::wayland::is_helper(&name) {
                        crate::wayland::put_away(&name);
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
            done.push(w);
            log::info!("speech: browser window {w:#x} made invisible");
        }
        if front_before != 0 && !done.is_empty() && done.iter().any(|w| is_front(*w as isize)) {
            crate::windows::bring_to_front(front_before);
        }
        std::thread::sleep(Duration::from_millis(60));
    }
}

/// The X window in front right now, whoever it belongs to (0: none).
pub fn front() -> isize {
    x::get().and_then(|x| x.cards(x.root, x.atoms._NET_ACTIVE_WINDOW).first().copied()).unwrap_or(0) as isize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rounded_shape_in_rows() {
        let area = |v: &[(i32, i32, i32, i32)]| v.iter().map(|r| r.2 * r.3).sum::<i32>();
        assert_eq!(rows(&[(10, 20, 110, 60, 0)]), [(10, 20, 100, 40)]);
        // a circle of 40
        let c = rows(&[(0, 0, 40, 40, 20)]);
        assert!((area(&c) - 1257).abs() < 25, "{}", area(&c));
        assert!(c.iter().all(|r| r.0 >= 0 && r.0 + r.2 <= 40 && r.1 >= 0 && r.1 < 40));
        assert_eq!(c.iter().map(|r| r.3).sum::<i32>(), 40, "every row once");
        assert!(rows(&[(5, 5, 5, 9, 3)]).is_empty());
    }
}
