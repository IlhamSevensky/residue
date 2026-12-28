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
/// Writes a file where the person wants it, in one step. Any program can lead its name elsewhere,
/// so it is done with the rights that those have. An account can also be without such.
pub fn save(file: &std::path::Path, what: &[u8]) -> std::io::Result<()> {
    #[cfg(windows)]
    if residue_winsys::rights::is_elevated().unwrap_or(true)
        && !residue_winops::account::has_usual_rights()
    {
        return residue_winops::fsops::write_new(file, what);
    }
    residue_core::keep::replace(file, what)
}

#[cfg(windows)]
pub use helper::{run_if_helper, HELPER_ARG};
#[cfg(windows)]
pub use uninstaller::Uninstaller;

pub use residue_quarantine::{Ended, Fault, Item, Manifest, OpError, Picked, Scope, State};
