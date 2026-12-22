//! phase-win — the Windows platform layer of phase.
//!
//! * [`WinBackend`] implements [`phase_types::Backend`]: DXGI Desktop Duplication capture (GDI
//!   fallback), UI Automation snapshots on a COM MTA worker, SendInput, window management.
//! * [`LayeredOverlay`] implements [`phase_types::Overlay`]: the warm agent cursor and its
//!   action feedback (target lock, click pulses, caret glow, scroll chevrons, drag path), highlight boxes and the working edge glow — per-pixel-alpha layered windows,
//!   click-through and excluded from screen capture.
//! * [`HookWatch`] implements [`phase_types::InputWatch`]: low-level hooks for Esc and human
//!   takeover.
//!
//! The rendering ([`render`]), key parsing ([`keys`]) and geometry ([`geom`]) modules are
//! platform independent and unit-tested on any host; the Windows modules only build on Windows.

pub mod geom;
pub mod keys;
pub mod lyric;
pub mod ocrband;
pub mod pointer;
pub mod render;

#[cfg(windows)]
mod win;

#[cfg(windows)]
pub use win::{
    backend::WinBackend, dpi::init_process, dpi::scale_factor, hooks::HookWatch, overlay::LayeredOverlay,
    windows::exclude_from_capture, windows::foreground as foreground_window, windows::qa_mode, windows::system_caret,
};
