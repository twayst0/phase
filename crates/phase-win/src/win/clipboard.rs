//! CF_UNICODETEXT clipboard helpers (for paste-typing long text).

use std::time::Duration;
use windows_sys::Win32::Foundation::{GlobalFree, HANDLE};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::System::Ole::CF_UNICODETEXT;

const CF_DIB: u32 = 8;

/// Holds the clipboard open; closes on drop.
struct Open;

impl Open {
    fn new() -> Option<Open> {
        for _ in 0..20 {
            if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
                return Some(Open);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        None
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        unsafe { CloseClipboard() };
    }
}

pub fn get_text() -> Option<String> {
    let _g = Open::new()?;
    unsafe {
        if IsClipboardFormatAvailable(CF_UNICODETEXT as u32) == 0 {
            return None;
        }
        let h: HANDLE = GetClipboardData(CF_UNICODETEXT as u32);
        if h.is_null() {
            return None;
        }
        let p = GlobalLock(h) as *const u16;
        if p.is_null() {
            return None;
        }
        let mut n = 0usize;
        while *p.add(n) != 0 && n < 64 * 1024 * 1024 {
            n += 1;
        }
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
        GlobalUnlock(h);
        Some(s)
    }
}

pub fn set_text(text: &str) -> bool {
    let data: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = data.len() * 2;
    unsafe {
        let hmem = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if hmem.is_null() {
            return false;
        }
        let p = GlobalLock(hmem) as *mut u16;
        if p.is_null() {
            GlobalFree(hmem);
            return false;
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
        GlobalUnlock(hmem);
        let Some(_g) = Open::new() else {
            GlobalFree(hmem);
            return false;
        };
        EmptyClipboard();
        if SetClipboardData(CF_UNICODETEXT as u32, hmem).is_null() {
            GlobalFree(hmem);
            return false;
        }
        true // ownership moved to the system
    }
}

/// v1.5: a picture (top-down BGRA) as a bottom-up 24-bit DIB — the form that every program,
/// old ones included, pastes with the right colours.
pub fn dib24(w: u32, h: u32, bgra: &[u8]) -> Option<Vec<u8>> {
    let (wu, hu) = (w as usize, h as usize);
    if w == 0 || h == 0 || bgra.len() < wu * hu * 4 {
        return None;
    }
    let stride = (wu * 3).div_ceil(4) * 4;
    let size = stride * hu;
    let mut out = Vec::with_capacity(40 + size);
    out.extend_from_slice(&40u32.to_le_bytes()); // BITMAPINFOHEADER
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&(h as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    out.extend_from_slice(&(size as u32).to_le_bytes());
    out.extend_from_slice(&[0u8; 16]);
    for y in (0..hu).rev() {
        let row = &bgra[y * wu * 4..(y + 1) * wu * 4];
        for p in row.chunks_exact(4) {
            out.extend_from_slice(&p[..3]);
        }
        out.resize(out.len() + stride - wu * 3, 0);
    }
    Some(out)
}

pub fn set_image(w: u32, h: u32, bgra: &[u8]) -> bool {
    let Some(data) = dib24(w, h, bgra) else { return false };
    unsafe {
        let hmem = GlobalAlloc(GMEM_MOVEABLE, data.len());
        if hmem.is_null() {
            return false;
        }
        let p = GlobalLock(hmem) as *mut u8;
        if p.is_null() {
            GlobalFree(hmem);
            return false;
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
        GlobalUnlock(hmem);
        let Some(_g) = Open::new() else {
            GlobalFree(hmem);
            return false;
        };
        EmptyClipboard();
        if SetClipboardData(CF_DIB, hmem).is_null() {
            GlobalFree(hmem);
            return false;
        }
        true // ownership moved to the system
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_picture_as_a_dib() {
        // 2×2: red, green / blue, white
        let px = [0, 0, 255, 0, 0, 255, 0, 0, 255, 0, 0, 0, 255, 255, 255, 0];
        let d = super::dib24(2, 2, &px).unwrap();
        assert_eq!(d.len(), 40 + 2 * 8);
        assert_eq!(&d[4..12], &[2, 0, 0, 0, 2, 0, 0, 0]);
        assert_eq!(&d[40..46], &[255, 0, 0, 255, 255, 255], "bottom row first");
        assert_eq!(&d[48..54], &[0, 0, 255, 0, 255, 0]);
        assert!(super::dib24(3, 3, &px).is_none());
    }
}
