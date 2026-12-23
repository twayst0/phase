//! Pictures of one display through ScreenCaptureKit, without phase's own windows.
//!
//! What may be in a picture is described by a filter: this display, minus this app. Making one
//! takes a list of everything on the screen (~30 ms), so it is kept. It names the app, not its
//! windows: windows phase opens later are left out as well. Only as long as phase had no window at
//! all the list does not know the app; then it is made anew now and then.

use crate::sys::{self, Carry};
use anyhow::{anyhow, bail, Result};
use block2::RcBlock;
use objc2::rc::{autoreleasepool, Retained};
use objc2::AnyThread;
use objc2_core_foundation::{CFData, CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    kCGColorSpaceSRGB, CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGDataProvider, CGBitmapContextCreate, CGContext, CGImage, CGImageAlphaInfo, CGImageByteOrderInfo, CGDisplayBounds, CGMainDisplayID, CGPreflightScreenCaptureAccess, CGRequestScreenCaptureAccess,
};
use objc2_foundation::{NSArray, NSError};
use objc2_screen_capture_kit::{SCContentFilter, SCScreenshotManager, SCShareableContent, SCStreamConfiguration};
use parking_lot::Mutex;
use phase_types::{Frame, Rect};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::sync::Arc;
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(4);
/// The first one of a process starts the system's capture service, which takes its time on a busy Mac.
const FIRST: Duration = Duration::from_secs(12);
static BEFORE: AtomicBool = AtomicBool::new(false);

fn patience() -> Duration {
    if BEFORE.load(Ordering::Relaxed) {
        WAIT
    } else {
        FIRST
    }
}
/// 'BGRA'
const BGRA: u32 = 0x4247_5241;

struct Ready {
    filter: Carry<Retained<SCContentFilter>>,
    display: u32,
    /// the main display, or the one with this rectangle
    of: Option<Rect>,
    /// phase itself was in the list, so its windows are left out
    own: bool,
    at: Instant,
}

#[derive(Default)]
pub struct Capturer {
    ready: Mutex<Vec<Ready>>,
}

/// A window of phase's has come up: the filter may not know the app yet.
static NEW_WINDOW: AtomicBool = AtomicBool::new(false);

pub fn window_opened() {
    NEW_WINDOW.store(true, Ordering::Relaxed);
}

pub fn permitted() -> bool {
    CGPreflightScreenCaptureAccess()
}

pub fn ask() {
    CGRequestScreenCaptureAccess();
}

fn why(e: *mut NSError) -> String {
    unsafe { e.as_ref() }.map(|e| e.localizedDescription().to_string()).unwrap_or_else(|| "no reason given".into())
}

fn content() -> Result<Retained<SCShareableContent>> {
    let (tx, rx) = channel::<Result<Carry<Retained<SCShareableContent>>, String>>();
    let done = RcBlock::new(move |c: *mut SCShareableContent, e: *mut NSError| {
        let _ = tx.send(unsafe { Retained::retain(c) }.map(Carry::new).ok_or_else(|| why(e)));
    });
    unsafe { SCShareableContent::getShareableContentExcludingDesktopWindows_onScreenWindowsOnly_completionHandler(false, false, &done) };
    let wait = patience();
    match rx.recv_timeout(wait) {
        Ok(Ok(c)) => Ok(c.take()),
        Ok(Err(e)) => bail!("macOS does not show what is on the screen: {e}"),
        Err(_) => bail!("ScreenCaptureKit did not answer in {wait:?}"),
    }
}

fn prepare(of: Option<Rect>) -> Result<Ready> {
    let c = content()?;
    let id = display_of(of)?;
    let displays = unsafe { c.displays() };
    let display = displays.iter().find(|d| unsafe { d.displayID() } == id).or_else(|| displays.iter().next().filter(|_| of.is_none())).ok_or_else(|| anyhow!("no display to take a picture of"))?;
    let me = std::process::id() as i32;
    let apps: Vec<_> = if sys::qa_mode() { Vec::new() } else { unsafe { c.applications() }.iter().filter(|a| unsafe { a.processID() } == me).collect() };
    let own = sys::qa_mode() || !apps.is_empty();
    let filter = unsafe { SCContentFilter::initWithDisplay_excludingApplications_exceptingWindows(SCContentFilter::alloc(), &display, &NSArray::from_retained_slice(&apps), &NSArray::new()) };
    Ok(Ready { filter: Carry::new(filter), display: id, of, own, at: Instant::now() })
}

/// The display with this rectangle, as [`crate::windows::displays`] names it.
fn display_of(of: Option<Rect>) -> Result<u32> {
    let Some(r) = of else { return Ok(CGMainDisplayID()) };
    let near = |a: i32, b: i32| (a - b).abs() <= 2;
    sys::display_ids().into_iter().find(|d| {
        let b = sys::to_rect(CGDisplayBounds(*d));
        near(b.x, r.x) && near(b.y, r.y)
    }).ok_or_else(|| anyhow!("that display is not there any more"))
}

impl Capturer {
    fn shot(&self, of: Option<Rect>, w: u32, h: u32) -> Result<CFRetained<CGImage>> {
        let mut g = self.ready.lock();
        let old = match g.iter().find(|r| r.of == of) {
            None => true,
            Some(r) => {
                display_of(of).ok() != Some(r.display) || r.at.elapsed() > Duration::from_secs(300) || (!r.own && r.at.elapsed() > Duration::from_millis(700) && NEW_WINDOW.load(Ordering::Relaxed))
            }
        };
        if old {
            let r = prepare(of)?;
            if r.own {
                NEW_WINDOW.store(false, Ordering::Relaxed);
            }
            g.retain(|x| x.of != of && x.at.elapsed() < Duration::from_secs(300));
            g.push(r);
        }
        let filter = g.iter().find(|r| r.of == of).map(|r| r.filter.get().clone()).ok_or_else(|| anyhow!("no filter"))?;
        drop(g);
        let conf = unsafe { SCStreamConfiguration::new() };
        unsafe {
            conf.setWidth(w as usize);
            conf.setHeight(h as usize);
            conf.setPixelFormat(BGRA);
            conf.setShowsCursor(false);
            conf.setColorSpaceName(kCGColorSpaceSRGB);
        }
        let (tx, rx) = channel::<Result<Carry<CFRetained<CGImage>>, String>>();
        let done = RcBlock::new(move |i: *mut CGImage, e: *mut NSError| {
            let img = std::ptr::NonNull::new(i).map(|p| unsafe { CFRetained::retain(p) });
            let _ = tx.send(img.map(Carry::new).ok_or_else(|| why(e)));
        });
        unsafe { SCScreenshotManager::captureImageWithFilter_configuration_completionHandler(&filter, &conf, Some(&done)) };
        let wait = patience();
        match rx.recv_timeout(wait) {
            Ok(Ok(i)) => {
                BEFORE.store(true, Ordering::Relaxed);
                Ok(i.take())
            }
            Ok(Err(e)) => bail!("the screen could not be captured: {e}"),
            Err(_) => bail!("the screen could not be captured in {wait:?}"),
        }
    }

    /// Of the main display, or of the one with this rectangle.
    pub fn capture(&self, of: Option<Rect>) -> Result<Frame> {
        // without the permission every call would bring the system's dialog up again
        if !permitted() {
            bail!("phase may not see the screen yet: {}", crate::backend::ALLOW_SCREEN);
        }
        let t0 = Instant::now();
        let r = of.unwrap_or_else(sys::screen);
        let (w, h) = (r.w.max(1) as u32, r.h.max(1) as u32);
        autoreleasepool(|_| {
            let img = self.shot(of, w, h).or_else(|e| {
                // the filter's display may be gone (a cable was pulled)
                log::debug!("capture: {e:#}; once more");
                self.ready.lock().clear();
                self.shot(of, w, h)
            })?;
            let (bgra, w, h) = pixels(&img)?;
            Ok(Frame { at: (r.x, r.y), width: w, height: h, bgra: Arc::new(bgra), capture_ms: t0.elapsed().as_millis() as u32 })
        })
    }
}

/// The rows of a BGRA picture without the padding behind them.
fn pixels(img: &CGImage) -> Result<(Vec<u8>, u32, u32)> {
    let i = Some(img);
    let (w, h, stride) = (CGImage::width(i), CGImage::height(i), CGImage::bytes_per_row(i));
    let little = CGImage::byte_order_info(i) == CGImageByteOrderInfo::Order32Little;
    if CGImage::bits_per_pixel(i) != 32 || !little {
        return redraw(img, w, h);
    }
    let data = CGDataProvider::data(CGImage::data_provider(i).as_deref()).ok_or_else(|| anyhow!("the picture is empty"))?;
    let d = unsafe { data.as_bytes_unchecked() };
    if w == 0 || h == 0 || stride < w * 4 || d.len() < stride * (h - 1) + w * 4 {
        bail!("the picture is incomplete ({w}×{h}, {} bytes)", d.len());
    }
    let mut out = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        out.extend_from_slice(&d[y * stride..y * stride + w * 4]);
    }
    Ok((out, w as u32, h as u32))
}

/// A picture in another format (HDR, or whatever a coming macOS prefers), drawn as BGRA.
fn redraw(img: &CGImage, w: usize, h: usize) -> Result<(Vec<u8>, u32, u32)> {
    let mut out = vec![0u8; w * h * 4];
    let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }));
    let info = CGImageAlphaInfo::PremultipliedFirst.0 | CGImageByteOrderInfo::Order32Little.0;
    let cx = unsafe { CGBitmapContextCreate(out.as_mut_ptr().cast(), w, h, 8, w * 4, space.as_deref(), info) }.ok_or_else(|| anyhow!("the picture has a format phase cannot read"))?;
    CGContext::draw_image(Some(&cx), CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(w as f64, h as f64)), Some(img));
    drop(cx);
    Ok((out, w as u32, h as u32))
}

/// Top-down BGRA → a picture. `premultiplied`: its alpha counts (else it is opaque).
pub fn image(bgra: &[u8], w: u32, h: u32, premultiplied: bool) -> Option<CFRetained<CGImage>> {
    let n = (w * h * 4) as usize;
    if n == 0 || bgra.len() < n {
        return None;
    }
    let data = CFData::from_bytes(&bgra[..n]);
    let provider = CGDataProvider::with_cf_data(Some(&data));
    let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }));
    let alpha = if premultiplied { CGImageAlphaInfo::PremultipliedFirst } else { CGImageAlphaInfo::NoneSkipFirst };
    let info = CGBitmapInfo(alpha.0 | CGImageByteOrderInfo::Order32Little.0);
    unsafe { CGImage::new(w as usize, h as usize, 8, 32, w as usize * 4, space.as_deref(), info, provider.as_deref(), std::ptr::null(), true, CGColorRenderingIntent::RenderingIntentDefault) }
}
