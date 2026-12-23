//! The bar's window on Linux: GTK makes it, X11 (or XWayland) places and shapes it. The same
//! functions as `win.rs`; coordinates are the X server's.

use crate::shell_core::{Insets, Rect, RegionRect};
use gtk::prelude::*;
use parking_lot::Mutex;
use phase_linux::{bar, x};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use tao::platform::unix::WindowExtUnix;
use tao::window::Window;

/// Who moved the bar, when it was not its shell.
#[allow(dead_code)]
pub enum Mover {
    /// slid aside for a click
    Engine,
    WindowManager,
    User,
}

/// A window manager places a window when it comes up, and some once more a little later.
const SETTLES: Duration = Duration::from_millis(1800);
static SHOWN: Mutex<Option<Instant>> = Mutex::new(None);

pub fn who_moved(h: isize, at: (i32, i32)) -> Mover {
    if phase_linux::windows::moved_to(h) == Some(at) {
        return Mover::Engine;
    }
    if SHOWN.lock().is_some_and(|t| t.elapsed() < SETTLES) {
        insist();
        return Mover::WindowManager;
    }
    Mover::User
}

/// What helps when the window does not open.
pub const WINDOW_HELP: &str = "GTK 3, WebKitGTK 4.1 ve X11 (ya da XWayland) gerekir · are required:\nlibgtk-3-0 libwebkit2gtk-4.1-0";

fn rect(r: phase_types::Rect) -> Rect {
    Rect::new(r.x, r.y, r.w, r.h)
}

/// The X11 window id (0: this is no X11 window).
pub fn handle_of(w: &Window) -> isize {
    use wry::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    w.gtk_window().realize();
    match w.window_handle().map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Xlib(h)) => h.window as isize,
        Ok(RawWindowHandle::Xcb(h)) => h.window.get() as isize,
        _ => 0,
    }
}

/// Where the bar belongs. A window manager has ideas of its own about a window that has just come
/// up; it is told again.
static PLACE: Mutex<Option<(isize, i32, i32)>> = Mutex::new(None);

fn insist() {
    let _ = std::thread::Builder::new().name("phase-place".into()).spawn(|| {
        for ms in [40, 80, 160, 320, 640] {
            std::thread::sleep(Duration::from_millis(ms));
            let Some((h, x, y)) = *PLACE.lock() else { return };
            if outer_pos(h).is_some_and(|p| p != (x, y)) {
                bar::move_to(h, x, y);
            }
        }
    });
}

pub fn show_window(w: &Window, activate: bool) {
    let g = w.gtk_window();
    if let Some((_, x, y)) = *PLACE.lock() {
        // a place the program asks for is respected by most
        let k = w.scale_factor().max(1.0);
        g.move_((x as f64 / k).round() as i32, (y as f64 / k).round() as i32);
    }
    if !g.is_visible() {
        *SHOWN.lock() = Some(Instant::now());
    }
    if w.is_minimized() {
        w.set_minimized(false);
    }
    // the agent works in another window: the bar must not take the keyboard from it
    g.set_focus_on_map(activate);
    g.set_type_hint(gtk::gdk::WindowTypeHint::Utility);
    g.set_skip_taskbar_hint(true);
    g.set_skip_pager_hint(true);
    g.show_all();
    g.set_keep_above(true);
    g.stick();
    if activate {
        g.present();
    }
    insist();
}

/// Pixels per CSS pixel of the bar's page.
pub fn scale_of(w: &Window) -> f64 {
    w.scale_factor()
}

pub fn hide_window(w: &Window) {
    w.gtk_window().hide();
}

pub fn is_visible(h: isize) -> bool {
    phase_linux::windows::is_viewable(h)
}

pub fn is_foreground(h: isize) -> bool {
    bar::is_front(h)
}

pub fn set_shape_region(h: isize, rects: &[RegionRect]) -> bool {
    // (right and bottom are one too far there: Windows' round regions want it so)
    let v: Vec<_> = rects.iter().map(|r| (r.left, r.top, r.right - 1, r.bottom - 1, r.ellipse / 2)).collect();
    bar::set_shape(h, &v)
}

/// phase leaves the bar out of its own pictures; other programs' pictures show it (X11 and Wayland
/// know no way to prevent that).
pub fn exclude_from_capture(_h: isize) -> bool {
    bar::show_in_pictures(false);
    true
}

pub fn include_in_capture(_h: isize) -> bool {
    bar::show_in_pictures(true);
    true
}

/// GTK draws all there is to see.
pub fn style_window(_h: isize) {}
pub fn make_floating_popup(_h: isize) {}
pub fn is_wine() -> bool {
    false
}

pub fn work_area_for_window(h: isize) -> Option<Rect> {
    let r = bar::rect(h)?;
    Some(rect(phase_linux::windows::work_area_x(r.x + r.w / 2, r.y + r.h / 2)))
}

pub fn primary_work_area() -> Option<Rect> {
    all_work_areas().into_iter().next()
}

pub fn all_work_areas() -> Vec<Rect> {
    bar::work_areas().into_iter().map(rect).collect()
}

/// No borders of its own: outside and inside are the same.
pub fn window_insets(h: isize) -> Option<(Insets, Rect)> {
    Some((Insets { left: 0, top: 0, right: 0, bottom: 0 }, outer_rect(h)?))
}

pub fn outer_rect(h: isize) -> Option<Rect> {
    bar::rect(h).map(rect)
}

pub fn outer_pos(h: isize) -> Option<(i32, i32)> {
    outer_rect(h).map(|r| (r.x, r.y))
}

pub fn move_to(h: isize, p: (i32, i32)) -> bool {
    *PLACE.lock() = Some((h, p.0, p.1));
    bar::move_to(h, p.0, p.1)
}

/// The place only: a window's size belongs to GTK, which would set its own again. `false` tells
/// the caller to ask GTK for it.
pub fn set_outer_rect(h: isize, r: Rect) -> bool {
    move_to(h, (r.x, r.y));
    // some window managers keep the middle or the bottom where it was when the size changes
    insist();
    false
}

pub fn cursor() -> Option<(i32, i32)> {
    bar::cursor()
}

pub fn left_button_down() -> bool {
    phase_linux::input::left_button_down()
}

pub fn escape_down() -> bool {
    phase_linux::input::escape_down()
}

pub fn next_frame() {
    std::thread::sleep(Duration::from_millis(8));
}

pub fn shell_open(target: &str) -> bool {
    phase_linux::apps::open(target).map_err(|e| log::warn!("{e:#}")).is_ok()
}

pub fn shell_open_path(p: &Path) -> bool {
    shell_open(&p.to_string_lossy())
}

pub fn message_box(title: &str, text: &str) {
    eprintln!("{title}: {text}");
    let tries: [(&str, &[&str]); 3] = [("zenity", &["--error", "--no-markup", "--title", title, "--text", text]), ("kdialog", &["--title", title, "--error", text]), ("notify-send", &[title, text])];
    for (program, args) in tries {
        if Command::new(program).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success()) {
            return;
        }
    }
}

/// Only Windows' number means something to the page.
pub fn os_build() -> u32 {
    0
}

/// Is this a Wayland session, where shortcuts belong to the desktop?
pub fn wayland() -> bool {
    x::wayland()
}
