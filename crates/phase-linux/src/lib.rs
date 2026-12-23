//! phase-linux — the Linux platform layer of phase. Empty on every other system.
#![cfg(target_os = "linux")]

use std::sync::Arc;

pub fn init_process() {}

pub fn backend() -> anyhow::Result<Arc<dyn phase_types::Backend>> {
    anyhow::bail!("not written yet")
}

pub fn start_overlay() -> anyhow::Result<Arc<phase_draw::stage::Stage>> {
    anyhow::bail!("not written yet")
}

pub fn watch() -> Arc<dyn phase_types::InputWatch> {
    Arc::new(phase_types::NullWatch)
}
