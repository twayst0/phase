//! phase-linux — the Linux platform layer of phase. Empty on every other system.
//!
//! * [`LinuxBackend`] implements [`phase_types::Backend`]. X11: the X server (picture, XTEST input,
//!   EWMH windows). Wayland: the compositor itself where it lets programs look and act, else the
//!   desktop's portal; and what Sway, Hyprland and KDE tell about windows. Both: AT-SPI for what is in a window, Tesseract for text
//!   nobody describes.
//! * [`start_overlay`] puts the agent cursor (`phase-draw`) on small transparent X11 windows.
//! * [`HookWatch`] implements [`phase_types::InputWatch`]: Esc and human takeover.
#![cfg(target_os = "linux")]

mod a11y;
pub mod apps;
mod backend;
pub mod bar;
mod capture;
mod clipboard;
pub mod input;
mod keysym;
mod misc;
mod ocr;
mod overlay;
pub mod portal;
mod watch;
mod way;
mod wayland;
pub mod windows;
mod wlr;
pub mod x;

pub use backend::LinuxBackend;
pub use misc::{idle_ms, local_time};
pub use watch::HookWatch;

use parking_lot::Mutex;
use phase_types::Overlay as _;
use std::sync::Arc;

static STAGE: Mutex<Vec<isize>> = Mutex::new(Vec::new());

/// The windows of the agent cursor.
pub(crate) fn overlay_ids() -> Vec<isize> {
    STAGE.lock().clone()
}

/// Before any window exists. The bar stands where the user puts it and stays on top: under Wayland
/// only X11 windows can do that, so GTK is told to use XWayland.
pub fn init_process() {
    if x::wayland() && std::env::var_os("DISPLAY").is_some() {
        std::env::set_var("GDK_BACKEND", "x11");
    }
}

pub fn backend() -> anyhow::Result<Arc<dyn phase_types::Backend>> {
    Ok(LinuxBackend::new()?)
}

pub fn start_overlay() -> anyhow::Result<Arc<phase_draw::stage::Stage>> {
    let s = overlay::start()?;
    *STAGE.lock() = s.hwnds();
    Ok(s)
}

pub fn watch() -> Arc<dyn phase_types::InputWatch> {
    HookWatch::new()
}
