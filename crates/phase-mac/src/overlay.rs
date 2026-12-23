//! The stage's surfaces on macOS: one borderless, click-through window over every display (macOS
//! shows a window on one display only), above everything and on every space, with one Core
//! Animation layer per surface; a surface moves to the window of the display it is on. Layers may be changed
//! from any thread: the stage's own does it, all changes of a frame in one transaction. What is
//! drawn on them: [`phase_draw::stage`].

use crate::sys::{self, Carry};
use objc2::rc::{autoreleasepool, Retained};
use objc2::MainThreadMarker;
use objc2::MainThreadOnly;
use objc2_app_kit::{NSBackingStoreType, NSColor, NSScreenSaverWindowLevel, NSWindow, NSWindowAnimationBehavior, NSWindowCollectionBehavior, NSWindowSharingType, NSWindowStyleMask};
use objc2_core_foundation::{CFAttributedString, CFBoolean, CFDictionary, CFString, CFType, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGBitmapContextCreate, CGColorSpace, CGContext, CGImageAlphaInfo};
use objc2_core_text::{kCTFontAttributeName, kCTForegroundColorFromContextAttributeName, CTFont, CTFontUIFontType, CTLine};
use objc2_quartz_core::{kCAGravityTopLeft, CALayer, CATransaction};
use phase_draw::lyric::TextMask;
use phase_draw::stage::{Desk, Stage, Surface};
use phase_types::Rect;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Start the agent cursor. The window itself appears as soon as a main loop runs; until then (or
/// without one) everything is drawn on layers nobody sees.
pub fn start() -> anyhow::Result<Arc<Stage>> {
    let (tx, rx) = channel::<()>();
    let tx = parking_lot::Mutex::new(tx);
    let ring = Box::new(move || {
        let _ = tx.lock().send(());
    });
    Stage::start(move || Ok(Box::new(MacDesk::new(rx)) as Box<dyn Desk>), ring)
}

/// A display's place as AppKit counts it: y upwards from the bottom of the main one.
fn cocoa(b: CGRect) -> CGRect {
    CGRect::new(CGPoint::new(b.origin.x, crate::px::flip(b.origin.y, b.size.height, sys::main_bounds().size.height)), b.size)
}

/// The window over one display, once it is there. Main thread only.
fn open(root: Retained<CALayer>, b: CGRect, m: MainThreadMarker) -> Retained<NSWindow> {
    let frame = cocoa(b);
    let w = unsafe { NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(m), frame, NSWindowStyleMask::Borderless, NSBackingStoreType::Buffered, false) };
    unsafe { w.setReleasedWhenClosed(false) };
    w.setOpaque(false);
    w.setBackgroundColor(Some(&NSColor::clearColor()));
    w.setHasShadow(false);
    w.setIgnoresMouseEvents(true);
    w.setLevel(NSScreenSaverWindowLevel);
    w.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces | NSWindowCollectionBehavior::Stationary | NSWindowCollectionBehavior::FullScreenAuxiliary | NSWindowCollectionBehavior::IgnoresCycle,
    );
    w.setAnimationBehavior(NSWindowAnimationBehavior::None);
    w.setHidesOnDeactivate(false);
    w.setCanHide(false);
    w.setSharingType(if sys::qa_mode() { NSWindowSharingType::ReadOnly } else { NSWindowSharingType::None });
    if let Some(v) = w.contentView() {
        v.setWantsLayer(true);
        if let Some(l) = v.layer() {
            l.addSublayer(&root);
        }
    }
    w.orderFrontRegardless();
    crate::capture::window_opened();
    w
}

// ───────────────────────────── one transaction per frame ─────────────────────────────

/// Everything that changes until the stage rests or waits for the next frame appears at once.
#[derive(Default)]
struct Batch(Cell<bool>);

impl Batch {
    fn begin(&self) {
        if !self.0.replace(true) {
            CATransaction::begin();
            CATransaction::setDisableActions(true);
        }
    }
    fn end(&self) {
        if self.0.replace(false) {
            autoreleasepool(|_| {
                CATransaction::commit();
                // this thread has no run loop that would do it
                CATransaction::flush();
            });
        }
    }
}

/// One display: its place in points (y down) and the layer everything on it hangs from.
struct Pane {
    b: CGRect,
    root: Retained<CALayer>,
    window: Shared,
}

type Panes = Rc<RefCell<Vec<Pane>>>;

/// The display a point is on, else the nearest one's number.
fn pane_at(all: &[CGRect], x: f64, y: f64) -> usize {
    let out = |v: f64, a: f64, len: f64| (a - v).max(v - (a + len)).max(0.0);
    let far = |b: &CGRect| {
        let (dx, dy) = (out(x, b.origin.x, b.size.width), out(y, b.origin.y, b.size.height));
        dx * dx + dy * dy
    };
    (0..all.len()).min_by(|a, b| far(&all[*a]).total_cmp(&far(&all[*b]))).unwrap_or(0)
}

struct Layer {
    l: Retained<CALayer>,
    panes: Panes,
    /// the display it is on, and its size in points
    on: Cell<usize>,
    size: Cell<(f64, f64)>,
    /// raising = the highest number so far
    top: Rc<Cell<f64>>,
    batch: Rc<Batch>,
}

impl Layer {
    fn at(&self, x: i32, y: i32) {
        let s = sys::scale();
        let (x, y) = (x as f64 / s, y as f64 / s);
        let panes = self.panes.borrow();
        let (w, h) = self.size.get();
        // by its middle: the pointer's picture is larger than the pointer
        let i = if panes.len() < 2 { 0 } else { pane_at(&panes.iter().map(|p| p.b).collect::<Vec<_>>(), x + w / 2.0, y + h / 2.0) };
        let Some(p) = panes.get(i) else { return };
        if self.on.replace(i) != i {
            self.l.removeFromSuperlayer();
            p.root.addSublayer(&self.l);
        }
        self.l.setPosition(CGPoint::new(x - p.b.origin.x, y - p.b.origin.y));
    }
}

impl Drop for Layer {
    fn drop(&mut self) {
        self.batch.begin();
        self.l.removeFromSuperlayer();
        self.batch.end();
    }
}

impl Surface for Layer {
    /// No window of its own.
    fn id(&self) -> isize {
        0
    }

    fn put(&mut self, data: &[u8], w: u32, h: u32, x: i32, y: i32, alpha: u8) -> bool {
        autoreleasepool(|_| {
            let Some(img) = crate::capture::image(data, w, h, true) else { return false };
            let s = sys::scale();
            self.batch.begin();
            self.l.setContentsScale(s);
            self.size.set((w as f64 / s, h as f64 / s));
            self.l.setBounds(CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(w as f64 / s, h as f64 / s)));
            let any: &objc2::runtime::AnyObject = (*img).as_ref();
            unsafe { self.l.setContents(Some(any)) };
            self.l.setOpacity(alpha as f32 / 255.0);
            self.at(x, y);
            true
        })
    }

    fn place(&mut self, x: i32, y: i32) {
        self.batch.begin();
        self.at(x, y);
    }

    fn fade(&mut self, alpha: u8) {
        self.batch.begin();
        self.l.setOpacity(alpha as f32 / 255.0);
    }

    fn show(&mut self) {
        self.batch.begin();
        self.l.setHidden(false);
    }

    fn raise(&mut self) {
        self.batch.begin();
        self.top.set(self.top.get() + 1.0);
        self.l.setZPosition(self.top.get());
    }

    fn hide(&mut self) {
        self.batch.begin();
        self.l.setHidden(true);
        // a hidden picture of the whole edge is memory for nothing
        unsafe { self.l.setContents(None) };
    }
}

// ───────────────────────────── the desk ─────────────────────────────

type Shared = Arc<parking_lot::Mutex<Option<Carry<Retained<NSWindow>>>>>;

struct MacDesk {
    rx: Receiver<()>,
    panes: Panes,
    top: Rc<Cell<f64>>,
    batch: Rc<Batch>,
    /// when the windows were last compared with the displays
    fitted: Cell<Instant>,
}

/// The displays in points, the main one first.
fn displays() -> Vec<CGRect> {
    let main = sys::main_bounds();
    let mut v = vec![main];
    v.extend(sys::display_ids().into_iter().map(|d| objc2_core_graphics::CGDisplayBounds(d)).filter(|b| !same(b, &main)));
    v
}

fn same(a: &CGRect, b: &CGRect) -> bool {
    a.origin.x == b.origin.x && a.origin.y == b.origin.y && a.size.width == b.size.width && a.size.height == b.size.height
}

fn pane(b: CGRect) -> Pane {
    let root = CALayer::new();
    root.setAnchorPoint(CGPoint::new(0.0, 0.0));
    root.setBounds(CGRect::new(CGPoint::new(0.0, 0.0), b.size));
    // y counts from the top, as everywhere in phase
    root.setGeometryFlipped(true);
    let window: Shared = Default::default();
    let (slot, carry) = (window.clone(), Carry::new(root.clone()));
    // not at once, even on the main thread: the event loop has to make the application first
    sys::main_async(move |m| {
        *slot.lock() = Some(Carry::new(open(carry.take(), b, m)));
    });
    Pane { b, root, window }
}

fn close(window: &Shared) {
    let w = window.clone();
    sys::main_async(move |_| {
        if let Some(w) = w.lock().take() {
            w.get().orderOut(None);
        }
    });
}

impl MacDesk {
    fn new(rx: Receiver<()>) -> MacDesk {
        unsafe { libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE, 0) };
        let panes = displays().into_iter().map(pane).collect();
        MacDesk { rx, panes: Rc::new(RefCell::new(panes)), top: Rc::new(Cell::new(0.0)), batch: Rc::new(Batch::default()), fitted: Cell::new(Instant::now()) }
    }

    /// A display has another size or place now, one was connected or pulled.
    fn fit(&self) {
        if self.fitted.get().elapsed() < Duration::from_secs(1) {
            return;
        }
        self.fitted.set(Instant::now());
        let now = displays();
        let mut panes = self.panes.borrow_mut();
        for (i, b) in now.iter().enumerate() {
            match panes.get_mut(i) {
                None => panes.push(pane(*b)),
                Some(p) if !same(&p.b, b) => {
                    p.b = *b;
                    self.batch.begin();
                    p.root.setBounds(CGRect::new(CGPoint::new(0.0, 0.0), b.size));
                    let (w, frame) = (p.window.clone(), cocoa(*b));
                    sys::main_async(move |_| {
                        if let Some(w) = w.lock().as_ref() {
                            w.get().setFrame_display(frame, true);
                        }
                    });
                }
                _ => {}
            }
        }
        // (a surface that hung there finds its way back with its next move)
        let left = now.len().min(panes.len());
        for p in panes.drain(left..) {
            close(&p.window);
        }
    }
}

impl Drop for MacDesk {
    fn drop(&mut self) {
        self.batch.end();
        self.panes.borrow().iter().for_each(|p| close(&p.window));
    }
}

impl Desk for MacDesk {
    fn surface(&mut self) -> Option<Box<dyn Surface>> {
        self.batch.begin();
        let l = CALayer::new();
        l.setAnchorPoint(CGPoint::new(0.0, 0.0));
        l.setHidden(true);
        l.setContentsGravity(unsafe { kCAGravityTopLeft });
        self.top.set(self.top.get() + 1.0);
        l.setZPosition(self.top.get());
        if let Some(p) = self.panes.borrow().first() {
            p.root.addSublayer(&l);
        }
        Some(Box::new(Layer { l, panes: self.panes.clone(), on: Cell::new(0), size: Cell::new((0.0, 0.0)), top: self.top.clone(), batch: self.batch.clone() }))
    }

    fn scale_at(&self, _: i32, _: i32) -> f32 {
        sys::scale() as f32
    }

    fn cursor_pos(&self) -> (i32, i32) {
        crate::input::cursor_pos()
    }

    fn work_area(&self, x: i32, y: i32) -> Rect {
        crate::windows::work_area(x, y)
    }

    fn monitor_rect(&self, x: i32, y: i32) -> Rect {
        crate::windows::displays().into_iter().map(|d| d.0).find(|r| r.contains(x, y)).unwrap_or_else(sys::screen)
    }

    fn caret(&self) -> Option<Rect> {
        crate::tree::caret_now()
    }

    fn local_hm(&self) -> (u32, u32) {
        crate::system::local_time().map(|t| (t.3, t.4)).unwrap_or((0, 0))
    }

    fn text(&self, text: &str, px: f32) -> TextMask {
        autoreleasepool(|_| mask(text, px)).unwrap_or(TextMask { w: 1, h: 1, adv: px * 0.3, base: px * 0.8, a: vec![0] })
    }

    fn pump(&mut self) -> bool {
        self.fit();
        true
    }

    fn next_frame(&mut self) {
        self.batch.end();
        sys::next_frame();
    }

    fn wait(&mut self, d: Option<Duration>) {
        self.batch.end();
        match d {
            Some(d) => {
                let _ = self.rx.recv_timeout(d);
            }
            None => {
                let _ = self.rx.recv();
            }
        }
        while self.rx.try_recv().is_ok() {}
    }
}

/// A word drawn by CoreText with the system's font: it finds a font for every script and joins
/// letters that belong together.
fn mask(text: &str, px: f32) -> Option<TextMask> {
    let font = unsafe { CTFont::new_ui_font_for_language(CTFontUIFontType::EmphasizedSystem, px as f64, None) }?;
    let keys: [&CFString; 2] = unsafe { [kCTFontAttributeName, kCTForegroundColorFromContextAttributeName] };
    let values: [&CFType; 2] = [font.as_ref(), CFBoolean::new(true).as_ref()];
    let attrs = CFDictionary::<CFString, CFType>::from_slices(&keys, &values);
    let s = unsafe { CFAttributedString::new(None, Some(&CFString::from_str(text)), Some(attrs.as_opaque())) }?;
    let line = unsafe { CTLine::with_attributed_string(&s) };
    let (mut asc, mut desc, mut lead) = (0.0f64, 0.0f64, 0.0f64);
    let adv = unsafe { line.typographic_bounds(&mut asc, &mut desc, &mut lead) };
    // (slanted and joined letters reach a little over their width)
    let pad = (px as f64 * 0.15).ceil();
    let (w, h) = ((adv + 2.0 * pad).ceil().max(1.0) as usize, (asc + desc).ceil().max(1.0) as usize);
    let mut a = vec![0u8; w * h];
    let gray = CGColorSpace::new_device_gray();
    let cx = unsafe { CGBitmapContextCreate(a.as_mut_ptr().cast(), w, h, 8, w, gray.as_deref(), CGImageAlphaInfo::None.0) }?;
    CGContext::set_gray_fill_color(Some(&cx), 1.0, 1.0);
    // the context counts y from the bottom; its first row in memory is the top one
    CGContext::set_text_position(Some(&cx), 0.0, desc);
    unsafe { line.draw(&cx) };
    drop(cx);
    Some(TextMask { w, h, adv: adv as f32, base: (h as f64 - desc) as f32, a })
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_draws_every_script() {
        for t in ["phase", "Şarkı", "مرحبا", "你好"] {
            let m = mask(t, 30.0).expect(t);
            assert_eq!(m.a.len(), m.w * m.h);
            assert!(m.a.iter().any(|v| *v > 200), "{t}: something is to be seen");
            assert!(m.adv > 10.0 && m.base > 15.0 && m.base <= m.h as f32, "{t}: {} {} {}", m.adv, m.base, m.h);
        }
    }
}
