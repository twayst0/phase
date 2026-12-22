//! Backend / overlay / input-watch selection.

use anyhow::Result;
use phase_types::{Backend, InputWatch, NullOverlay, NullWatch, Overlay};
use std::sync::Arc;

pub struct Platform {
    pub backend: Arc<dyn Backend>,
    pub overlay: Arc<dyn Overlay>,
    pub watch: Arc<dyn InputWatch>,
}

/// Process-wide setup that must happen before any window exists (per-monitor-v2 DPI awareness).
pub fn init_process() {
    #[cfg(all(windows, feature = "real"))]
    phase_win::init_process();
}

/// `fake` → simulated desktop, no cursor, no hooks. Otherwise the Windows implementation
/// (`with_overlay` = draw the agent cursor; `with_hooks` = Esc / takeover detection).
pub fn make(fake: bool, with_overlay: bool, with_hooks: bool) -> Result<Platform> {
    if fake {
        return Ok(Platform {
            backend: crate::eng::fake::backend(),
            overlay: Arc::new(NullOverlay),
            watch: Arc::new(NullWatch),
        });
    }
    real(with_overlay, with_hooks)
}

#[cfg(all(windows, feature = "real"))]
fn real(with_overlay: bool, with_hooks: bool) -> Result<Platform> {
    let backend: Arc<dyn Backend> = phase_win::WinBackend::new()?;
    let overlay: Arc<dyn Overlay> = if with_overlay {
        match phase_win::LayeredOverlay::start() {
            Ok(o) => o,
            Err(e) => {
                log::warn!("agent cursor unavailable: {e:#}");
                Arc::new(NullOverlay)
            }
        }
    } else {
        Arc::new(NullOverlay)
    };
    let watch: Arc<dyn InputWatch> = if with_hooks { phase_win::HookWatch::new() } else { Arc::new(NullWatch) };
    Ok(Platform { backend, overlay, watch })
}

#[cfg(not(all(windows, feature = "real")))]
fn real(_with_overlay: bool, _with_hooks: bool) -> Result<Platform> {
    anyhow::bail!("real desktop control needs Windows (and the full build); use --fake")
}
