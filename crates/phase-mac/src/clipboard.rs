//! The general pasteboard: text and pictures.

use crate::sys;
use objc2::rc::autoreleasepool;
use objc2::AnyThread;
use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSPasteboard, NSPasteboardTypePNG, NSPasteboardTypeString, NSPasteboardTypeTIFF};
use objc2_foundation::{NSDictionary, NSString};

pub fn get_text() -> Option<String> {
    autoreleasepool(|_| NSPasteboard::generalPasteboard().stringForType(unsafe { NSPasteboardTypeString }).map(|s| s.to_string()))
}

pub fn set_text(text: &str) -> bool {
    autoreleasepool(|_| {
        let p = NSPasteboard::generalPasteboard();
        p.clearContents();
        p.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString })
    })
}

/// Top-down BGRA, as PNG and TIFF: every program takes one of them.
pub fn set_image(w: u32, h: u32, bgra: &[u8]) -> bool {
    autoreleasepool(|_| {
        let Some(img) = crate::capture::image(bgra, w, h, false) else { return false };
        let rep = NSBitmapImageRep::initWithCGImage(NSBitmapImageRep::alloc(), &img);
        // so that it pastes at the size it had on the screen
        let s = sys::scale();
        rep.setSize(objc2_foundation::NSSize::new(w as f64 / s, h as f64 / s));
        let png = unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) };
        let p = NSPasteboard::generalPasteboard();
        p.clearContents();
        let a = png.is_some_and(|d| p.setData_forType(Some(&d), unsafe { NSPasteboardTypePNG }));
        let b = rep.TIFFRepresentation().is_some_and(|d| p.setData_forType(Some(&d), unsafe { NSPasteboardTypeTIFF }));
        a || b
    })
}
