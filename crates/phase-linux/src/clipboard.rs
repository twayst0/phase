//! The clipboard, on X11 and Wayland. Whoever puts something on it has to stay to hand it out, so
//! one owner lives as long as phase does.

use anyhow::Result;
use arboard::{Clipboard, ImageData};
use parking_lot::Mutex;
use std::borrow::Cow;

fn with<T>(f: impl FnOnce(&mut Clipboard) -> std::result::Result<T, arboard::Error>) -> Result<T> {
    static C: Mutex<Option<Clipboard>> = Mutex::new(None);
    let mut g = C.lock();
    if g.is_none() {
        *g = Some(Clipboard::new().map_err(|e| anyhow::anyhow!("no clipboard: {e}"))?);
    }
    f(g.as_mut().expect("just made")).map_err(|e| anyhow::anyhow!("{e}"))
}

pub fn get_text() -> Result<String> {
    with(|c| c.get_text())
}

pub fn set_text(t: &str) -> Result<()> {
    with(|c| c.set_text(t.to_string()))
}

pub fn set_image(w: u32, h: u32, bgra: &[u8]) -> Result<()> {
    anyhow::ensure!(bgra.len() >= (w * h * 4) as usize, "a picture of the wrong size");
    let mut rgba = bgra[..(w * h * 4) as usize].to_vec();
    for p in rgba.chunks_exact_mut(4) {
        p.swap(0, 2);
        p[3] = 255;
    }
    with(|c| c.set_image(ImageData { width: w as usize, height: h as usize, bytes: Cow::Owned(rgba) }))
}
