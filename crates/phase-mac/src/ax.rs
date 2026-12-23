//! The Accessibility API in Rust's terms: attributes that may be missing, elements that may hang.

use objc2_application_services::{AXError, AXIsProcessTrustedWithOptions, AXUIElement, AXValue, AXValueType};
use objc2_core_foundation::{CFArray, CFBoolean, CFDictionary, CFNumber, CFRange, CFRetained, CFString, CFType, CGPoint, CGRect, CGSize};
use std::ffi::c_void;
use std::ptr::NonNull;

pub type El = CFRetained<AXUIElement>;

/// How long another program may take to answer one question.
const ANSWER_S: f32 = 1.0;

/// May phase use the Accessibility API and send input? `ask`: let macOS show its dialog.
pub fn trusted(ask: bool) -> bool {
    let key = CFString::from_static_str("AXTrustedCheckOptionPrompt");
    let opts = CFDictionary::from_slices(&[&*key], &[CFBoolean::new(ask)]);
    unsafe { AXIsProcessTrustedWithOptions(Some(opts.as_opaque())) }
}

pub fn system() -> El {
    let s = unsafe { AXUIElement::new_system_wide() };
    // on the system-wide element this is the limit for every element of this process
    unsafe { s.set_messaging_timeout(ANSWER_S) };
    s
}

pub fn app(pid: i32) -> El {
    unsafe { AXUIElement::new_application(pid) }
}

pub fn value(el: &AXUIElement, name: &str) -> Option<CFRetained<CFType>> {
    let mut v: *const CFType = std::ptr::null();
    let e = unsafe { el.copy_attribute_value(&CFString::from_str(name), NonNull::from(&mut v)) };
    let p = NonNull::new(v as *mut CFType)?;
    let v = unsafe { CFRetained::from_raw(p) };
    (e == AXError::Success).then_some(v)
}

/// For the probe: what comes back, or which error.
pub fn answer(el: &AXUIElement, name: &str) -> String {
    let mut v: *const CFType = std::ptr::null();
    let e = unsafe { el.copy_attribute_value(&CFString::from_str(name), NonNull::from(&mut v)) };
    let v = NonNull::new(v as *mut CFType).map(|p| unsafe { CFRetained::from_raw(p) });
    match v {
        Some(v) if e == AXError::Success => as_text(&v).unwrap_or_else(|| match as_elements(&v).len() {
            0 if v.downcast_ref::<CFArray>().is_some() => "an empty list".into(),
            0 => "something".into(),
            n => format!("{n} elements"),
        }),
        _ => format!("error {}", e.0),
    }
}

pub fn text(el: &AXUIElement, name: &str) -> Option<String> {
    as_text(&*value(el, name)?)
}

pub fn flag(el: &AXUIElement, name: &str) -> Option<bool> {
    value(el, name)?.downcast_ref::<CFBoolean>().map(|b| b.as_bool())
}

pub fn number(el: &AXUIElement, name: &str) -> Option<i64> {
    value(el, name)?.downcast_ref::<CFNumber>().and_then(|n| n.as_i64())
}

pub fn element(el: &AXUIElement, name: &str) -> Option<El> {
    value(el, name)?.downcast::<AXUIElement>().ok()
}

pub fn elements(el: &AXUIElement, name: &str) -> Vec<El> {
    value(el, name).map(|v| as_elements(&v)).unwrap_or_default()
}

pub fn as_elements(v: &CFType) -> Vec<El> {
    let Some(a) = v.downcast_ref::<CFArray>() else { return Vec::new() };
    // what the Accessibility API returns holds objects
    let a: &CFArray<CFType> = unsafe { a.cast_unchecked() };
    a.iter().filter_map(|x| x.downcast::<AXUIElement>().ok()).collect()
}

/// Strings as they are, numbers and switches as text; anything else is no text.
pub fn as_text(v: &CFType) -> Option<String> {
    if let Some(s) = v.downcast_ref::<CFString>() {
        return Some(s.to_string());
    }
    v.downcast_ref::<CFNumber>().and_then(|n| n.as_f64()).map(|f| if f.fract() == 0.0 { format!("{f:.0}") } else { format!("{f:.2}") })
}

pub fn as_point(v: &CFType) -> Option<CGPoint> {
    let mut p = CGPoint::new(0.0, 0.0);
    let ok = unsafe { v.downcast_ref::<AXValue>()?.value(AXValueType::CGPoint, NonNull::from(&mut p).cast::<c_void>()) };
    ok.then_some(p)
}

pub fn as_size(v: &CFType) -> Option<CGSize> {
    let mut s = CGSize::new(0.0, 0.0);
    let ok = unsafe { v.downcast_ref::<AXValue>()?.value(AXValueType::CGSize, NonNull::from(&mut s).cast::<c_void>()) };
    ok.then_some(s)
}

/// Position and size on the screen, in points from the top left.
pub fn frame(el: &AXUIElement) -> Option<CGRect> {
    Some(CGRect::new(as_point(&*value(el, "AXPosition")?)?, as_size(&*value(el, "AXSize")?)?))
}

pub fn set(el: &AXUIElement, name: &str, v: &CFType) -> bool {
    unsafe { el.set_attribute_value(&CFString::from_str(name), v) == AXError::Success }
}

pub fn set_flag(el: &AXUIElement, name: &str, on: bool) -> bool {
    set(el, name, CFBoolean::new(on))
}

pub fn set_position(el: &AXUIElement, x: f64, y: f64) -> bool {
    let mut p = CGPoint::new(x, y);
    let v = unsafe { AXValue::new(AXValueType::CGPoint, NonNull::from(&mut p).cast::<c_void>()) };
    v.is_some_and(|v| set(el, "AXPosition", &v))
}

pub fn set_size(el: &AXUIElement, w: f64, h: f64) -> bool {
    let mut s = CGSize::new(w, h);
    let v = unsafe { AXValue::new(AXValueType::CGSize, NonNull::from(&mut s).cast::<c_void>()) };
    v.is_some_and(|v| set(el, "AXSize", &v))
}

pub fn act(el: &AXUIElement, action: &str) -> bool {
    unsafe { el.perform_action(&CFString::from_str(action)) == AXError::Success }
}

/// Where the text cursor of an element is (points), when it says so.
pub fn caret(el: &AXUIElement) -> Option<CGRect> {
    let sel = value(el, "AXSelectedTextRange")?;
    let mut r = CFRange { location: 0, length: 0 };
    let ok = unsafe { sel.downcast_ref::<AXValue>()?.value(AXValueType::CFRange, NonNull::from(&mut r).cast::<c_void>()) };
    if !ok {
        return None;
    }
    // an empty range has no box in some apps: then the letter before the cursor, its right edge
    for (at, len, right) in [(r.location, 0, false), (r.location - 1, 1, true)] {
        if at < 0 {
            continue;
        }
        let mut q = CFRange { location: at, length: len };
        let Some(q) = (unsafe { AXValue::new(AXValueType::CFRange, NonNull::from(&mut q).cast::<c_void>()) }) else { continue };
        let mut v: *const CFType = std::ptr::null();
        let e = unsafe { el.copy_parameterized_attribute_value(&CFString::from_static_str("AXBoundsForRange"), &q, NonNull::from(&mut v)) };
        let Some(p) = NonNull::new(v as *mut CFType) else { continue };
        let v = unsafe { CFRetained::from_raw(p) };
        let mut b = CGRect::ZERO;
        let ok = e == AXError::Success && v.downcast_ref::<AXValue>().is_some_and(|a| unsafe { a.value(AXValueType::CGRect, NonNull::from(&mut b).cast::<c_void>()) });
        if ok && b.size.height > 2.0 {
            if right {
                b.origin.x += b.size.width;
            }
            b.size.width = 1.0;
            return Some(b);
        }
    }
    None
}

/// The window's number for the window server (0 = unknown). There is no public way from one to the
/// other; every window manager uses this function, and without it title and place have to do.
pub fn window_number(el: &AXUIElement) -> u32 {
    type F = unsafe extern "C" fn(*const AXUIElement, *mut u32) -> i32;
    static AT: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let at = *AT.get_or_init(|| unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"_AXUIElementGetWindow".as_ptr()) as usize });
    if at == 0 {
        return 0;
    }
    let f: F = unsafe { std::mem::transmute::<usize, F>(at) };
    let mut n = 0u32;
    if unsafe { f(el, &mut n) } == 0 {
        n
    } else {
        0
    }
}
