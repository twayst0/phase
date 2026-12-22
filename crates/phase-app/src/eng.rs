//! The engine the app runs: the real `phase-engine`, or the in-crate stub when built with
//! `--no-default-features` (development only).

#[cfg(feature = "real")]
pub use phase_engine::{clients, fake, Engine, EngineOptions};

#[cfg(not(feature = "real"))]
pub use crate::stub::{clients, fake, Engine, EngineOptions};
