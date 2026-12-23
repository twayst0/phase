//! phase's own window (the bar): everything its shell needs, from any thread. AppKit wants windows
//! touched on the main thread only; moves are handed over without waiting, and where the window is
//! is remembered here, so that a glide does not ask the main thread sixty times a second.
//!
//! A window is named by the address of its NSWindow.

use crate::px::{self, Shape};
use crate::sys;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSColor, NSStatusWindowLevel, NSWindow, NSWindowAnimationBehavior, NSWindowCollectionBehavior, NSWindowSharingType};
use objc2_core_foundation::{CFString, CFUserNotification, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGEventSource, CGEventSourceStateID, CGMouseButton};
use parking_lot::Mutex;
use phase_types::Rect;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

const WAIT: Duration = Duration::from_millis(600);

#[derive(Clone, Default)]
struct Own {
    rect: Rect,
    /// asked for, not yet done by the main thread
    want: Option<Rect>,
    /// the parts of it that are painted; empty = all of it
    shapes: Vec<Shape>,
    visible: bool,
    /// clicks fall through right now
    through: bool,
}

fn own() -> &'static Mutex<HashMap<isize, Own>> {
    static O: OnceLock<Mutex<HashMap<isize, Own>>> = OnceLock::new();
    O.get_or_init(Default::default)
}

/// Addresses are far above every window number.
pub fn is_own(h: isize) -> bool {
    h > u32::MAX as isize
}

/// The window an address stands for. It lives as long as the program does.
fn window(h: isize) -> Option<&'static NSWindow> {
    if is_own(h) {
        unsafe { (h as *const NSWindow).as_ref() }
    } else {
        None
    }
}

fn on<R: Send + 'static>(h: isize, f: impl FnOnce(&NSWindow, MainThreadMarker) -> R + Send + 'static) -> Option<R> {
    sys::on_main(WAIT, move |m| window(h).map(|w| f(w, m))).flatten()
}

fn soon(h: isize, f: impl FnOnce(&NSWindow, MainThreadMarker) + Send + 'static) {
    sys::main_soon(move |m| {
        if let Some(w) = window(h) {
            f(w, m);
        }
    });
}

fn to_px(f: CGRect) -> Rect {
    px::rect(f.origin.x, px::flip(f.origin.y, f.size.height, sys::main_bounds().size.height), f.size.width, f.size.height, sys::scale())
}

fn to_cocoa(r: Rect) -> CGRect {
    let s = sys::scale();
    let (w, h) = (px::pt(r.w, s), px::pt(r.h, s));
    CGRect::new(CGPoint::new(px::pt(r.x, s), px::flip(px::pt(r.y, s), h, sys::main_bounds().size.height)), CGSize::new(w, h))
}

/// Pixels per point of the whole desktop. The bar's page must be laid out with this scale and not
/// with that of the display it is on: a CSS pixel is a point everywhere.
pub fn scale() -> f64 {
    sys::scale()
}

// ───────────────────────────── where it is ─────────────────────────────

pub fn rect(h: isize) -> Option<Rect> {
    let main = MainThreadMarker::new().is_some();
    if let Some(o) = own().lock().get(&h) {
        // a move that is on its way counts as done
        if !main || o.want.is_some() {
            return Some(o.rect);
        }
    }
    let r = on(h, |w, _| to_px(w.frame()))?;
    own().lock().entry(h).or_default().rect = r;
    Some(r)
}

/// Only what is remembered: never waits, None for other programs' windows.
pub(crate) fn known_rect(h: isize) -> Option<Rect> {
    if !is_own(h) {
        return None;
    }
    let r = own().lock().get(&h).map(|o| o.rect);
    r.or_else(|| rect(h))
}

/// The box around what is painted of it.
pub fn visible_rect(h: isize) -> Option<Rect> {
    let r = known_rect(h)?;
    let shapes = own().lock().get(&h).map(|o| o.shapes.clone()).unwrap_or_default();
    Some(px::around(&shapes).map(|b| Rect::new(r.x + b.x, r.y + b.y, b.w, b.h)).unwrap_or(r))
}

/// Move without resizing, activating or reordering.
pub fn move_to(h: isize, p: (i32, i32)) -> bool {
    let Some(mut r) = known_rect(h) else { return false };
    (r.x, r.y) = p;
    set_rect(h, r)
}

pub fn set_rect(h: isize, r: Rect) -> bool {
    if !is_own(h) {
        return false;
    }
    {
        let mut g = own().lock();
        let o = g.entry(h).or_default();
        (o.rect, o.want) = (r, Some(r));
    }
    soon(h, move |w, _| {
        // of several moves that waited only the last one counts; it has been made already then
        let Some(r) = own().lock().get_mut(&h).and_then(|o| o.want.take()) else { return };
        let f = to_cocoa(r);
        let now = w.frame();
        if (now.size.width - f.size.width).abs() < 0.01 && (now.size.height - f.size.height).abs() < 0.01 {
            w.setFrameOrigin(f.origin);
        } else {
            w.setFrame_display(f, true);
        }
    });
    true
}

// ───────────────────────────── how it behaves ─────────────────────────────

/// A floating bar: above the windows and the Dock, on every space and beside full-screen apps, not
/// part of ⌘` or Mission Control, no shadow of the system's (the page paints its own).
pub fn float(h: isize) {
    soon(h, |w, _| {
        w.setLevel(NSStatusWindowLevel);
        w.setCollectionBehavior(NSWindowCollectionBehavior::CanJoinAllSpaces | NSWindowCollectionBehavior::Stationary | NSWindowCollectionBehavior::FullScreenAuxiliary | NSWindowCollectionBehavior::IgnoresCycle);
        w.setHasShadow(false);
        w.setOpaque(false);
        w.setBackgroundColor(Some(&NSColor::clearColor()));
        w.setHidesOnDeactivate(false);
        w.setCanHide(false);
        w.setAnimationBehavior(NSWindowAnimationBehavior::None);
    });
}

/// `activate` = take the keyboard (the user asked for the bar); otherwise it only appears.
pub fn show(h: isize, activate: bool) {
    own().lock().entry(h).or_default().visible = true;
    crate::capture::window_opened();
    soon(h, move |w, m| {
        if activate {
            #[allow(deprecated)] // the new way only works when the app in front agrees
            NSApplication::sharedApplication(m).activateIgnoringOtherApps(true);
            w.makeKeyAndOrderFront(None);
        } else {
            w.orderFrontRegardless();
        }
    });
}

pub fn hide(h: isize) {
    own().lock().entry(h).or_default().visible = false;
    soon(h, |w, _| w.orderOut(None));
}

pub fn is_visible(h: isize) -> bool {
    on(h, |w, _| w.isVisible()).unwrap_or(false)
}

/// Does it have the keyboard?
pub fn is_foreground(h: isize) -> bool {
    on(h, |w, m| w.isKeyWindow() && NSApplication::sharedApplication(m).isActive()).unwrap_or(false)
}

/// Other programs' screenshots and calls: with or without the bar. (phase's own pictures never
/// show it.)
pub fn share(h: isize, visible: bool) -> bool {
    if !is_own(h) {
        return false;
    }
    let t = if visible || sys::qa_mode() { NSWindowSharingType::ReadOnly } else { NSWindowSharingType::None };
    soon(h, move |w, _| w.setSharingType(t));
    true
}

// ───────────────────────────── clicks beside the bar ─────────────────────────────

/// The window is larger than what the page paints. macOS has no window regions: whether a click
/// falls through is a property of the whole window, so it is switched while the pointer moves.
pub fn set_shapes(h: isize, shapes: Vec<Shape>) -> bool {
    if !is_own(h) || shapes.is_empty() {
        return false;
    }
    own().lock().entry(h).or_default().shapes = shapes;
    static ON: AtomicBool = AtomicBool::new(false);
    if !ON.swap(true, Ordering::SeqCst) {
        let _ = std::thread::Builder::new().name("phase-hit".into()).spawn(|| loop {
            let near = follow_pointer();
            std::thread::sleep(Duration::from_millis(if near { 12 } else { 45 }));
        });
    }
    true
}

/// Returns whether the pointer is at (or close to) one of the windows.
fn follow_pointer() -> bool {
    // a press that began on the bar stays with it (the page is being dragged)
    if left_button_down() {
        return true;
    }
    let (x, y) = crate::input::cursor_pos();
    let mut near = false;
    let mut turn = Vec::new();
    for (h, o) in own().lock().iter_mut().filter(|(_, o)| o.visible && !o.shapes.is_empty()) {
        let pad = 60;
        let r = o.rect;
        near |= Rect::new(r.x - pad, r.y - pad, r.w + 2 * pad, r.h + 2 * pad).contains(x, y);
        let through = !o.shapes.iter().any(|s| s.holds(x - r.x, y - r.y));
        if through != o.through {
            o.through = through;
            turn.push((*h, through));
        }
    }
    for (h, through) in turn {
        soon(h, move |w, _| w.setIgnoresMouseEvents(through));
    }
    near
}

// ───────────────────────────── the user's hands ─────────────────────────────

pub fn cursor() -> (i32, i32) {
    crate::input::cursor_pos()
}

pub fn left_button_down() -> bool {
    CGEventSource::button_state(CGEventSourceStateID::CombinedSessionState, CGMouseButton::Left)
}

pub fn escape_down() -> bool {
    CGEventSource::key_state(CGEventSourceStateID::CombinedSessionState, crate::keymap::code::ESCAPE)
}

pub fn next_frame() {
    sys::next_frame();
}

/// (whole display, without menu bar and Dock), the main one first.
pub fn displays() -> Vec<(Rect, Rect)> {
    crate::windows::displays()
}

pub fn open(target: &str) -> anyhow::Result<()> {
    crate::apps::open(target)
}

/// 14, 15, 26 …
pub fn os_version() -> u32 {
    objc2_foundation::NSProcessInfo::processInfo().operatingSystemVersion().majorVersion.max(0) as u32
}

// ───────────────────────────── plain dialogs ─────────────────────────────

/// Does the user read Turkish?
fn turkish() -> bool {
    objc2_foundation::NSLocale::preferredLanguages().iter().next().is_some_and(|l| l.to_string().starts_with("tr"))
}

/// A dialog that another process shows: works without a window, a main loop or a permission.
/// Returns the number of the button (0 = the first one), None when nobody pressed any.
fn alert(level: usize, title: &str, text: &str, yes: &str, no: Option<&str>, timeout_s: f64) -> Option<usize> {
    let c = CFString::from_str;
    let (t, x, y, n) = (c(title), c(text), c(yes), no.map(c));
    let mut r: usize = 3;
    let e = unsafe { CFUserNotification::display_alert(timeout_s, level as _, None, None, None, Some(&t), Some(&x), Some(&y), n.as_deref(), None, &mut r as *mut usize as *mut _) };
    let b = r & 3;
    (e == 0 && b != 3).then_some(b)
}

pub fn message_box(title: &str, text: &str) {
    alert(0, title, text, if turkish() { "Tamam" } else { "OK" }, None, 0.0);
}

/// Yes / No; false on No or when nobody answers in time. The app that was in front gets the
/// keyboard back.
pub fn confirm_box(title: &str, text: &str, timeout_s: u32) -> bool {
    let before = crate::windows::foreground();
    let (yes, no) = if turkish() { ("Evet", "Hayır") } else { ("Yes", "No") };
    let r = alert(2, title, text, yes, Some(no), timeout_s as f64);
    if let Some(w) = before {
        crate::windows::bring_to_front(&w);
    }
    r == Some(0)
}

/// phase's own browser window for speech stays open (a hidden or minimized page stops listening),
/// but out of the way: as small as it gets, in the corner behind everything, and the app the user
/// was in keeps the keyboard.
pub fn hide_browser_windows(pid: u32, wait: Duration) {
    let before = crate::windows::foreground();
    let t0 = std::time::Instant::now();
    let app = crate::ax::app(pid as i32);
    let mut done = 0;
    let mut first: Option<std::time::Instant> = None;
    while first.map_or(t0.elapsed() < wait, |f| f.elapsed() < Duration::from_secs(7)) {
        let screen = sys::main_bounds().size;
        let all = crate::ax::elements(&app, "AXWindows");
        for w in &all {
            let there = crate::ax::frame(w).is_some_and(|f| f.origin.x > screen.width - 60.0 && f.origin.y > screen.height - 60.0);
            if !there {
                crate::ax::set_size(w, 1.0, 1.0);
                crate::ax::set_position(w, screen.width - 1.0, screen.height - 1.0);
            }
        }
        if all.len() > done {
            done = all.len();
            first.get_or_insert_with(std::time::Instant::now);
            log::info!("speech: browser window put out of the way");
        }
        if done > 0 && crate::ax::flag(&app, "AXFrontmost") == Some(true) {
            if let Some(b) = before.as_ref().filter(|b| b.pid != pid) {
                crate::windows::bring_to_front(b);
            }
        }
        std::thread::sleep(Duration::from_millis(80));
    }
}
