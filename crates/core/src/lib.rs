//! Residue core: the finding model, evidence classes, scoring, name matching,
//! command-line parsing and protected rules.
//!
//! Nothing here calls Windows. Everything the scanner reads comes through the
//! [`system::SystemView`] trait, so the same logic runs against a real machine
//! or a recorded snapshot in tests.
#![forbid(unsafe_code)]

pub mod acl;
pub mod app;
pub mod caches;
pub mod channel;
pub mod cmdline;
pub mod history;
pub mod inside;
pub mod keep;
pub mod model;
pub mod names;
pub mod paths;
pub mod protect;
pub mod release;
pub mod run;
pub mod settings;
pub mod shown;
pub mod started;
pub mod system;
pub mod time;
pub mod trace;

pub use model::*;
