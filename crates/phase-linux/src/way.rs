//! How phase sees and acts in a Wayland session: over Wayland itself where the compositor offers
//! that to programs (Sway, Hyprland, labwc, river …), else over the desktop's portal (GNOME, KDE).

use anyhow::Result;
use phase_types::Frame;
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Op {
    /// Pixels of the picture.
    Motion(f64, f64),
    /// evdev button, down?
    Button(i32, bool),
    /// Notches: right, down.
    Wheel(i32, i32),
    /// Keysym, down?
    Key(u32, bool),
}

pub trait Seat: Send + Sync {
    fn kind(&self) -> &'static str;
    /// The newest picture of the screen.
    fn frame(&self) -> Result<Frame>;
    fn size(&self) -> Option<(u32, u32)>;
    /// Do these, each followed by a pause (ms), and wait until they are done.
    fn send(&self, ops: Vec<(Op, u64)>) -> Result<()>;
    /// Where phase last put the pointer (nobody tells where the user's is).
    fn at(&self) -> (i32, i32);
    /// What stands in the way, if something does.
    fn problem(&self) -> Option<String>;
}

pub fn seat() -> &'static dyn Seat {
    static S: OnceLock<Box<dyn Seat>> = OnceLock::new();
    S.get_or_init(|| match crate::wlr::Wlr::connect() {
        Ok(w) => {
            log::info!("wayland: the compositor lets phase look and act directly");
            Box::new(w)
        }
        Err(e) => {
            log::info!("wayland: through the desktop's portal ({e:#})");
            Box::new(crate::portal::Portal::start())
        }
    })
    .as_ref()
}

/// Where the last motion among these ends.
pub fn end_of(ops: &[(Op, u64)]) -> Option<(i32, i32)> {
    ops.iter().rev().find_map(|(o, _)| match o {
        Op::Motion(x, y) => Some((x.round() as i32, y.round() as i32)),
        _ => None,
    })
}
