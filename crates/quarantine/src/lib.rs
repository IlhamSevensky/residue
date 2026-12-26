//! Quarantine: where removed leftovers wait until they are restored or deleted
//! permanently.
//!
//! This crate decides *what happens in which order* and writes the records. It
//! never touches the machine itself: everything that does goes through the
//! [`Ops`] trait, which `residue-winops` implements for Windows and the tests
//! implement with a fake machine.
//!
//! The one rule everything here serves: **the undo record is on disk before the
//! item is touched.** An item goes `Pending` -> `Moving` (record written) ->
//! `Moved`. After a crash, `Moving` is the only state that needs a look at the
//! machine to know what happened.
#![forbid(unsafe_code)]

mod allow;
mod manifest;
mod ops;
mod recheck;
mod regfile;
mod store;

pub use allow::*;
pub use manifest::*;
pub use ops::*;
pub use recheck::*;
pub use regfile::reg_file;
pub use store::*;
