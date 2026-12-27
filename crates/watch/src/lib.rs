//! Recording apps without being asked. A small Windows service sees which programs
//! start, listens to everything only while something is being installed, and writes down
//! what came of it. Residue makes a recording out of that the next time it opens.
//!
//! This crate holds the rules: when to listen ([`sign`]), what to keep and when an
//! installation has ended ([`watcher`]), and the file it ends up in ([`note`], [`folder`]). It knows
//! nothing of Windows, so all of it runs in tests on any system. See
//! `docs/install-recording.md`.
#![forbid(unsafe_code)]

pub mod folder;
pub mod ledger;
pub mod note;
pub mod sign;
mod take;
pub mod watcher;
