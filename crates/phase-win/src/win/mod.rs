//! Windows implementation (only compiled on Windows).

pub mod a11y;
pub mod backend;
pub mod capture;
pub mod clipboard;
pub mod dpi;
pub mod hooks;
pub mod input;
pub mod process;
pub mod ocr;
pub mod overlay;
pub mod uia;
pub mod windows;

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;

/// NUL-terminated UTF-16.
pub(crate) fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

/// UTF-16 buffer (without the NUL) → String.
pub(crate) fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// Look up an export at runtime (for APIs missing on older Windows / Wine).
pub(crate) fn proc_address(dll: &str, name: &str) -> Option<unsafe extern "system" fn() -> isize> {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
    let w = wide(dll);
    let mut cname: Vec<u8> = name.as_bytes().to_vec();
    cname.push(0);
    unsafe {
        let mut h = GetModuleHandleW(w.as_ptr());
        if h.is_null() {
            h = LoadLibraryW(w.as_ptr());
        }
        if h.is_null() {
            return None;
        }
        GetProcAddress(h, cname.as_ptr())
    }
}
