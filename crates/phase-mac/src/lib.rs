//! phase-mac — the macOS platform layer of phase (macOS 14 and later).
//!
//! * [`backend`]: ScreenCaptureKit for the picture, the Accessibility API for what is in it and for
//!   the windows, CGEvent for mouse and keyboard, Vision for text nobody else can read.
//! * [`start_overlay`]: the agent cursor and its effects on Core Animation layers in one
//!   click-through window above everything, left out of phase's own pictures.
//! * [`watch`]: an event tap for Esc and the user's hand on the mouse.
//! * [`shell`]: what the bar's own window needs, callable from any thread.
//!
//! Coordinates everywhere are pixels of the main display (points × its backing scale) from its top
//! left corner, also on other displays: one scale for the whole desktop.
//!
//! What is plain logic (key codes, roles, coordinates) builds and is tested on every system.

pub mod keymap;
pub mod px;
pub mod roles;

#[cfg(target_os = "macos")]
mod apps;
#[cfg(target_os = "macos")]
mod ax;
#[cfg(target_os = "macos")]
mod backend;
#[cfg(target_os = "macos")]
mod capture;
#[cfg(target_os = "macos")]
mod clipboard;
#[cfg(target_os = "macos")]
mod input;
#[cfg(target_os = "macos")]
mod ocr;
#[cfg(target_os = "macos")]
mod overlay;
#[cfg(target_os = "macos")]
pub mod shell;
#[cfg(target_os = "macos")]
mod sys;
#[cfg(target_os = "macos")]
mod system;
#[cfg(target_os = "macos")]
mod tap;
#[cfg(target_os = "macos")]
mod tree;
#[cfg(target_os = "macos")]
mod windows;

#[cfg(target_os = "macos")]
pub use api::*;

#[cfg(target_os = "macos")]
mod api {
    use std::sync::Arc;

    pub use crate::backend::MacBackend;
    pub use crate::overlay::start as start_overlay;
    pub use crate::sys::{on_main, qa_mode, run_main_loop};
    pub use crate::tap::TapWatch;
    pub use crate::windows::{answers, explain};

    /// Nothing may touch NSApplication here: the window's event loop brings its own subclass and has
    /// to be the first to ask for it.
    pub fn init_process() {
        crate::input::learn_layout();
    }

    pub fn backend() -> anyhow::Result<Arc<dyn phase_types::Backend>> {
        Ok(MacBackend::new()?)
    }

    pub fn watch() -> Arc<dyn phase_types::InputWatch> {
        TapWatch::new()
    }
}
