//! Removing, restoring and deleting, for the app and the command line.
//!
//! What the user owns is handled right here. Everything else goes to a helper: a
//! second copy of the same program that Windows starts as administrator after
//! asking the user. It does one job, scans for itself, and ends.
#![forbid(unsafe_code)]

mod ignore;
mod message;
mod uninstall;
mod view;

pub use ignore::*;
pub use message::*;
pub use uninstall::*;
pub use view::*;

#[cfg(windows)]
mod engine;
#[cfg(windows)]
mod helper;
#[cfg(windows)]
pub mod own;
#[cfg(windows)]
pub mod session;
#[cfg(windows)]
mod uninstaller;
#[cfg(windows)]
pub use engine::{
    clear_owner_history, data_dir, documents, fresh_scan, full_scan, owner_history, recordings,
    Engine, NoScan, Problem,
};
#[cfg(windows)]
pub use helper::{run_if_helper, HELPER_ARG};
#[cfg(windows)]
pub use uninstaller::Uninstaller;

pub use residue_quarantine::{Ended, Item, Manifest, OpError, Picked, Scope, State};
