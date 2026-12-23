//! phase-draw — what every system shares: the agent cursor and its effects as pictures, how they move
//! ([`stage`]), running words, key names, and which of a window's elements are worth reporting.
//!
//! Nothing here knows an operating system. `phase-win`, `phase-linux` and `phase-mac` bring the
//! windows, the input and the screen.

pub mod geom;
pub mod keys;
pub mod lyric;
pub mod ocrband;
pub mod pointer;
pub mod render;
pub mod stage;
