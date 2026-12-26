//! Install recording: what an installation added to this PC, and who made it.
//!
//! See `docs/install-recording.md`.

pub mod baseline;
pub mod ledger;
pub mod recording;
pub mod store;

#[cfg(windows)]
mod engine;
#[cfg(windows)]
pub use engine::*;
