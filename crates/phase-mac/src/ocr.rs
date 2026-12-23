//! Words on the screen through Vision, for programs the Accessibility API sees nothing of.

use crate::px;
use anyhow::{anyhow, Result};
use objc2::rc::{autoreleasepool, Retained};
use objc2::{msg_send, AnyThread};
use objc2_foundation::{NSArray, NSDictionary, NSError, NSRange, NSString};
use objc2_vision::{VNImageRequestHandler, VNRecognizeTextRequest, VNRecognizedText, VNRectangleObservation, VNRequest, VNRequestTextRecognitionLevel};
use phase_draw::ocrband;
use phase_types::{Frame, OcrWord, Rect};
use std::sync::OnceLock;
use std::time::Instant;

/// Languages Vision can read on this version of macOS ("tr-TR" since macOS 15).
fn known() -> &'static [String] {
    static K: OnceLock<Vec<String>> = OnceLock::new();
    K.get_or_init(|| {
        let r = VNRecognizeTextRequest::new();
        r.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
        unsafe { r.supportedRecognitionLanguagesAndReturnError() }.map(|a| a.iter().map(|s| s.to_string()).collect()).unwrap_or_default()
    })
}

/// The words of a text with their place in it (UTF-16).
fn words(line: &str) -> Vec<(String, NSRange)> {
    let mut out: Vec<(String, NSRange)> = Vec::new();
    let (mut at, mut open) = (0, false);
    for c in line.chars() {
        let n = c.len_utf16();
        if c.is_whitespace() {
            open = false;
        } else if open {
            if let Some((w, r)) = out.last_mut() {
                w.push(c);
                r.length += n;
            }
        } else {
            out.push((c.to_string(), NSRange::new(at, n)));
            open = true;
        }
        at += n;
    }
    out
}

pub fn ocr(frame: Frame, region: Rect, lang: &str) -> Result<Vec<OcrWord>> {
    let t0 = Instant::now();
    let region = region.intersect(&Rect::new(0, 0, frame.width as i32, frame.height as i32));
    if region.w < 16 || region.h < 16 {
        return Ok(Vec::new());
    }
    // small letters of a display without Retina read better twice as large
    let s = if crate::sys::scale() < 1.5 && (region.w as i64 * region.h as i64) < 5_000_000 { 2.0 } else { 1.0 };
    let (pic, w, h) = ocrband::cut(&frame.bgra, frame.width as usize, frame.height as usize, region, 0, region.h, s);
    let img = crate::capture::image(&pic, w, h, false).ok_or_else(|| anyhow!("no picture to read"))?;
    let hint = lang.split('-').next().unwrap_or("").to_lowercase();
    let mine = known().iter().find(|k| !hint.is_empty() && k.to_lowercase().starts_with(&hint)).cloned();
    let out = autoreleasepool(|_| -> Result<Vec<OcrWord>> {
        let req = VNRecognizeTextRequest::new();
        req.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
        // names of buttons and files are no sentences: nothing is to be "corrected"
        req.setUsesLanguageCorrection(false);
        match &mine {
            Some(m) => {
                let mut l = vec![NSString::from_str(m)];
                if !m.starts_with("en") {
                    l.push(NSString::from_str("en-US"));
                }
                req.setRecognitionLanguages(&NSArray::from_retained_slice(&l));
            }
            None => req.setAutomaticallyDetectsLanguage(true),
        }
        let handler = unsafe { VNImageRequestHandler::initWithCGImage_options(VNImageRequestHandler::alloc(), &img, &NSDictionary::new()) };
        let one: Retained<VNRequest> = req.clone().into_super().into_super();
        handler.performRequests_error(&NSArray::from_retained_slice(&[one])).map_err(|e| anyhow!("Vision could not read the screen: {}", e.localizedDescription()))?;
        let mut out = Vec::new();
        for (n, line) in req.results().map(|r| r.to_vec()).unwrap_or_default().iter().enumerate() {
            let Some(best) = line.topCandidates(1).iter().next() else { continue };
            for (text, range) in words(&best.string().to_string()) {
                if let Some(r) = place(&best, range) {
                    out.push(OcrWord { text, rect: px::from_unit(r.0, r.1, r.2, r.3, region), line: n as u32 });
                }
            }
        }
        Ok(out)
    })?;
    log::debug!("ocr: {}x{} ×{s:.0} ({}), {} words, {} ms", region.w, region.h, mine.as_deref().unwrap_or("any language"), out.len(), t0.elapsed().as_millis());
    Ok(out)
}

/// The box of a part of a line: x, y, w, h from 0 to 1, y from the bottom.
fn place(t: &VNRecognizedText, range: NSRange) -> Option<(f64, f64, f64, f64)> {
    let o: Result<Retained<VNRectangleObservation>, Retained<NSError>> = unsafe { msg_send![t, boundingBoxForRange: range, error: _] };
    let b = unsafe { o.ok()?.boundingBox() };
    (b.size.width > 0.0).then_some((b.origin.x, b.origin.y, b.size.width, b.size.height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_know_their_place() {
        let w = words(" Kaydet  ve çık 😀 a");
        let got: Vec<(&str, usize, usize)> = w.iter().map(|(t, r)| (t.as_str(), r.location, r.length)).collect();
        assert_eq!(got, [("Kaydet", 1, 6), ("ve", 9, 2), ("çık", 12, 3), ("😀", 16, 2), ("a", 19, 1)]);
        assert!(words("  ").is_empty());
    }
}
