//! Backend / overlay / input-watch selection.

use anyhow::Result;
use phase_types::{Backend, InputWatch, NullOverlay, NullWatch, Overlay};
use std::sync::Arc;

#[cfg(all(target_os = "linux", feature = "real"))]
use phase_linux as desktop;
#[cfg(all(target_os = "macos", feature = "real"))]
use phase_mac as desktop;
#[cfg(all(windows, feature = "real"))]
use phase_win as desktop;

pub struct Platform {
    pub backend: Arc<dyn Backend>,
    pub overlay: Arc<dyn Overlay>,
    pub watch: Arc<dyn InputWatch>,
}

/// Process-wide setup that must happen before any window exists (Windows: per-monitor-v2 DPI
/// awareness; Linux: which display server to talk to; macOS: an app without a Dock icon).
pub fn init_process() {
    #[cfg(feature = "real")]
    desktop::init_process();
}

/// `fake` → simulated desktop, no cursor, no hooks. Otherwise this system's implementation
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

#[cfg(feature = "real")]
fn real(with_overlay: bool, with_hooks: bool) -> Result<Platform> {
    let backend: Arc<dyn Backend> = desktop::backend()?;
    let overlay: Arc<dyn Overlay> = if with_overlay {
        match desktop::start_overlay() {
            Ok(o) => o,
            Err(e) => {
                log::warn!("agent cursor unavailable: {e:#}");
                Arc::new(NullOverlay)
            }
        }
    } else {
        Arc::new(NullOverlay)
    };
    let watch: Arc<dyn InputWatch> = if with_hooks { desktop::watch() } else { Arc::new(NullWatch) };
    for m in backend.missing() {
        log::warn!("{m}");
    }
    Ok(Platform { backend, overlay, watch })
}

#[cfg(not(feature = "real"))]
fn real(_with_overlay: bool, _with_hooks: bool) -> Result<Platform> {
    anyhow::bail!("real desktop control needs the full build; use --fake")
}
