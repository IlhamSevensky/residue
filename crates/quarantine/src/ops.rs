//! What the store needs from the machine.

use std::fmt;
use std::io::Write;
use std::path::Path;

use residue_core::Target;
use serde::{Deserialize, Serialize};

use crate::manifest::Saved;

/// Why something could not be done. The item then stays exactly where it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum OpError {
    /// A program has it open; names of the programs, when Windows can tell.
    InUse(Vec<String>),
    /// Something is already at the place an item should go back to.
    Exists,
    /// It is not there any more.
    Missing,
    /// This process may not change it.
    AccessDenied,
    /// No space left on the drive.
    Full,
    /// A safety rule says no; the reason in plain words.
    Refused(String),
    Io(String),
}

impl fmt::Display for OpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OpError::InUse(names) if names.is_empty() => {
                write!(f, "In use by another app. Close the app and try again.")
            }
            OpError::InUse(names) => write!(
                f,
                "In use by {}. Close the app and try again.",
                names.join(", ")
            ),
            OpError::Exists => write!(
                f,
                "An item with the same name already exists in the original location."
            ),
            OpError::Missing => write!(f, "The item no longer exists."),
            OpError::AccessDenied => write!(f, "Windows denied access."),
            OpError::Full => write!(f, "The drive is full."),
            OpError::Refused(why) | OpError::Io(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for OpError {}

/// Changes to the machine, one item at a time. `slot` is the item's own folder in
/// quarantine; it exists before any of these is called.
pub trait Ops {
    /// Reads everything needed to put the item back. Changes nothing.
    fn capture(&self, target: &Target) -> Result<Saved, OpError>;
    /// Moves the item into `slot`, or removes it when `saved` holds all of it.
    /// On an error the item must be untouched.
    fn take(&self, target: &Target, saved: &Saved, slot: &Path) -> Result<(), OpError>;
    /// Puts the item back. Must never overwrite: something at the original place
    /// is [`OpError::Exists`]. With `fill`, what is half there is completed.
    fn put_back(
        &self,
        target: &Target,
        saved: &Saved,
        slot: &Path,
        fill: bool,
    ) -> Result<(), OpError>;
    /// Makes Windows write a restored item to disk now, so that a power cut can't take
    /// it back once its copy is gone.
    fn flush(&self, target: &Target) -> Result<(), OpError>;
    /// Whether the item is at its original place.
    fn present(&self, target: &Target) -> Result<bool, OpError>;
    /// Deletes a folder inside quarantine, without following links.
    fn delete_tree(&self, path: &Path) -> Result<(), OpError>;
    /// Writes a file of the record, all the way to the disk.
    fn write(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        let mut f = std::fs::File::create(path)?;
        f.write_all(bytes)?;
        f.sync_all()
    }
    /// Puts a new record in place of the old one.
    fn replace(&self, new: &Path, old: &Path) -> std::io::Result<()> {
        std::fs::rename(new, old)
    }
}

/// Keeps a fingerprint of each record where only administrators can write, so an
/// elevated restore can tell a real record from a planted one.
pub trait Seal {
    /// Accepts `new` as well as `now`, the fingerprint of the record that is really on
    /// disk, until [`Seal::settle`]. Older ones are forgotten.
    fn prepare(&self, batch: &str, now: Option<&str>, new: &str) -> Result<(), OpError>;
    /// From now on only `new` is accepted.
    fn settle(&self, batch: &str, new: &str) -> Result<(), OpError>;
    fn accepts(&self, batch: &str, digest: &str) -> bool;
    fn forget(&self, batch: &str);
}

/// For the user's own store, which holds nothing the user could not change anyway.
pub struct NoSeal;

impl Seal for NoSeal {
    fn prepare(&self, _: &str, _: Option<&str>, _: &str) -> Result<(), OpError> {
        Ok(())
    }
    fn settle(&self, _: &str, _: &str) -> Result<(), OpError> {
        Ok(())
    }
    fn accepts(&self, _: &str, _: &str) -> bool {
        true
    }
    fn forget(&self, _: &str) {}
}
