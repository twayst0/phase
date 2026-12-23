//! The bar's window on macOS: the same functions as `win.rs`, on top of `phase_mac::shell`. A
//! window is named by the address of its NSWindow (`ns_window()`); everything here may be called
//! from any thread.
//!
//! Pixels are points × the main display's scale, on every display. So the shell has to lay the bar
//! out with [`scale_of`], not with the window's own scale factor: on a second display without Retina
//! the two differ.

use crate::shell_core::{Insets, Rect, RegionRect};
use phase_mac::px::Shape;
use phase_mac::shell;
use std::path::Path;

fn from(r: phase_types::Rect) -> Rect {
    Rect::new(r.x, r.y, r.w, r.h)
}

fn to(r: Rect) -> phase_types::Rect {
    phase_types::Rect::new(r.x, r.y, r.w, r.h)
}

/// Pixels per CSS pixel of the bar's page, wherever the bar is.
pub fn scale_of(_w: &tao::window::Window) -> f64 {
    shell::scale()
}

// ───────────── showing and hiding ─────────────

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
pub const WINDOW_HELP: &str = "macOS 14 ya da yenisi gerekir · macOS 14 or newer is required";

/// The address of its NSWindow.
pub fn handle_of(w: &tao::window::Window) -> isize {
    use tao::platform::macos::WindowExtMacOS;
    w.ns_window() as isize
}

/// `activate` = take the keyboard (the user asked for the bar); otherwise it only appears.
pub fn show_window(w: &tao::window::Window, activate: bool) {
    shell::show(handle_of(w), activate);
}

pub fn hide_window(w: &tao::window::Window) {
    shell::hide(handle_of(w));
}

pub fn is_wine() -> bool {
    false
}

pub fn is_visible(h: isize) -> bool {
    shell::is_visible(h)
}

/// Is this the window that has the keyboard?
pub fn is_foreground(h: isize) -> bool {
    shell::is_foreground(h)
}

/// The window's visible/clickable area = union of the page's rounded rects (window coordinates,
/// physical px). Outside of them clicks reach what is below. Empty list → no-op.
pub fn set_shape_region(h: isize, rects: &[RegionRect]) -> bool {
    shell::set_shapes(h, rects.iter().map(|r| Shape { rect: phase_types::Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top), r: r.ellipse / 2 }).collect())
}

// ───────────── window cosmetics ─────────────

/// Keep the window out of other programs' screenshots and calls. phase's own pictures leave the
/// whole app out in any case.
pub fn exclude_from_capture(h: isize) -> bool {
    shell::share(h, false)
}

/// Make the window visible to screenshots / screen sharing again.
pub fn include_in_capture(h: isize) -> bool {
    shell::share(h, true)
}

/// The page paints the whole look; the system adds neither shadow nor background.
pub fn style_window(h: isize) {
    shell::float(h);
}

/// A floating bar: above other windows and full-screen apps, on every space, not in Mission
/// Control or the window list of ⌘`.
pub fn make_floating_popup(h: isize) {
    shell::float(h);
}

// ───────────── geometry ─────────────

/// Work area (display minus menu bar and Dock) of the display the window is on.
pub fn work_area_for_window(h: isize) -> Option<Rect> {
    let r = shell::rect(h)?;
    let (cx, cy) = r.center();
    let all = shell::displays();
    all.iter().find(|(whole, _)| whole.contains(cx, cy)).or_else(|| all.first()).map(|(_, work)| from(*work))
}

pub fn primary_work_area() -> Option<Rect> {
    shell::displays().first().map(|(_, work)| from(*work))
}

/// Work areas of all displays, the main one first.
pub fn all_work_areas() -> Vec<Rect> {
    shell::displays().into_iter().map(|(_, work)| from(work)).collect()
}

/// A window without a frame: the page fills it to the edge.
pub fn window_insets(h: isize) -> Option<(Insets, Rect)> {
    Some((Insets { left: 0, top: 0, right: 0, bottom: 0 }, outer_rect(h)?))
}

pub fn outer_rect(h: isize) -> Option<Rect> {
    shell::rect(h).map(from)
}

pub fn outer_pos(h: isize) -> Option<(i32, i32)> {
    outer_rect(h).map(|r| (r.x, r.y))
}

/// Move without resizing, activating or reordering.
pub fn move_to(h: isize, p: (i32, i32)) -> bool {
    shell::move_to(h, p)
}

/// Move and resize in one step.
pub fn set_outer_rect(h: isize, r: Rect) -> bool {
    shell::set_rect(h, to(r))
}

pub fn cursor() -> Option<(i32, i32)> {
    Some(shell::cursor())
}

/// Is the (logical) left mouse button down right now?
pub fn left_button_down() -> bool {
    shell::left_button_down()
}

pub fn escape_down() -> bool {
    shell::escape_down()
}

/// Wait for the display's next refresh; never a busy loop.
pub fn next_frame() {
    shell::next_frame();
}

// ───────────── shell ─────────────

/// Open an http(s) URL in the default browser or a folder in the Finder.
pub fn shell_open(target: &str) -> bool {
    shell::open(target).map_err(|e| log::warn!("{e:#}")).is_ok()
}

pub fn shell_open_path(p: &Path) -> bool {
    shell_open(&p.to_string_lossy())
}

pub fn message_box(title: &str, text: &str) {
    shell::message_box(title, text);
}

/// The macOS version (15, 26 …).
pub fn os_build() -> u32 {
    shell::os_version()
}
