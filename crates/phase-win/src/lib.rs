//! phase-win — the Windows platform layer of phase.
//!
//! * [`WinBackend`] implements [`phase_types::Backend`]: DXGI Desktop Duplication capture (GDI
//!   fallback), UI Automation snapshots on a COM MTA worker, SendInput, window management.
//! * [`start_overlay`] puts the warm agent cursor and its action feedback on per-pixel-alpha layered
//!   windows, click-through and excluded from screen capture. What is drawn: `phase-draw`.
//! * [`HookWatch`] implements [`phase_types::InputWatch`]: low-level hooks for Esc and human
//!   takeover.
//!
//! Drawing, key names and geometry are shared by all systems and live in `phase-draw`.

pub use phase_draw::{geom, keys, lyric, ocrband, pointer, render, stage};

#[cfg(windows)]
mod win;

#[cfg(windows)]
pub use win::{
    backend::WinBackend, dpi::init_process, dpi::scale_factor, hooks::HookWatch, overlay::start as start_overlay,
    windows::exclude_from_capture, windows::foreground as foreground_window, windows::qa_mode, windows::system_caret,
};
