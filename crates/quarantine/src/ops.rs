//! What the store needs from the machine.

use crate::manifest::Home;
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

/// Whether someone who isn't an administrator decides what an item starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Starts {
    /// Nothing, or programs that only administrators can change.
    Safely,
    /// A program that isn't there, and that anyone could put there.
    NothingYet,
    /// A program that is there and that others can change.
    SomethingOpen,
    /// Windows didn't say, for example because a program keeps a folder closed.
    Unknown,
}

/// Changes to the machine, one item at a time. `slot` is the item's own folder in
/// quarantine; it exists before any of these is called.
pub trait Ops {
    /// Reads everything needed to put the item back. Changes nothing.
    fn capture(&self, target: &Target) -> Result<Saved, OpError>;
    /// Moves the item into `slot`, or removes it when `saved` holds all of it.
    /// On an error the item must be untouched.
    fn take(&self, target: &Target, saved: &Saved, slot: &Path) -> Result<(), OpError>;
    /// Puts the item back. Must never overwrite: something at the original place
    /// is [`OpError::Exists`]. With `fill`, what is half there is completed. The answer is what
    /// tells the folders that this call itself moved or made from all others, see [`Home::id`].
    fn put_back(
        &self,
        target: &Target,
        saved: &Saved,
        slot: &Path,
        fill: bool,
    ) -> Result<Vec<String>, OpError>;
    /// Makes Windows write a restored item to disk now, so that a power cut can't take
    /// it back once its copy is gone.
    fn flush(&self, target: &Target) -> Result<(), OpError>;
    /// Whether the item is at its original place.
    fn present(&self, target: &Target) -> Result<bool, OpError>;
    /// The programs that an item starts and that others could replace, or of which Windows
    /// doesn't say it, as the machine is now. `file` is where a file or folder lies: in its
    /// place, or in quarantine. One without a name stands for all of them.
    /// With `own` the item is the person's alone, and what they can change is no matter.
    fn starts(&self, _saved: &Saved, _file: Option<&Path>, _own: bool) -> Vec<(String, Starts)> {
        Vec::new()
    }
    /// Whether an item can start something in this folder, in any way that a text can name it.
    fn names(&self, _saved: &Saved, _file: Option<&Path>, _folder: &str) -> Result<bool, OpError> {
        Ok(false)
    }
    /// Where the links in a kept folder lead to, when it is back at its `original` place.
    fn links_in(&self, _kept: &Path, _original: &str) -> Result<Vec<String>, OpError> {
        Ok(Vec::new())
    }
    /// Why a folder for everyone has to stay: something that stays starts a program in it,
    /// and anyone could make a folder with its name.
    fn still_needed(&self, _folder: &str) -> Result<(), OpError> {
        Ok(())
    }
    /// A removal is over, and with it what was only remembered for its other items.
    fn done(&self) {}
    /// Whether others could make a folder with this name, change the one that is there, or
    /// put their own in its place.
    fn others_decide(&self, _folder: &str) -> Starts {
        Starts::Safely
    }
    /// Whether others could take the name of a folder that is away, whatever has it now.
    fn others_take(&self, folder: &str) -> Starts {
        self.others_decide(folder)
    }
    /// The programs that an item starts safely now, though others could have taken a name on the
    /// way to them, each with what has that name.
    fn homes(
        &self,
        _saved: &Saved,
        _file: Option<&Path>,
        _own: bool,
    ) -> Result<Vec<(String, Home)>, OpError> {
        Ok(Vec::new())
    }
    /// The same for a folder itself. `None` when nothing has the name.
    fn home_of(&self, _folder: &str) -> Result<Option<Home>, OpError> {
        Ok(None)
    }
    /// Opens a kept file or folder to copy what is in it. Never a link, nor what is behind
    /// one. A folder stays where it is as long as it is open.
    fn open_kept(&self, path: &Path, _folder: bool) -> Result<std::fs::File, OpError> {
        std::fs::File::open(path).map_err(crate::store::io_err)
    }
    /// Opens the folder that the person chose for a copy.
    fn open_chosen(&self, folder: &Path) -> Result<std::fs::File, OpError> {
        std::fs::File::open(folder).map_err(crate::store::io_err)
    }
    /// Makes a new folder or file at `path`, in the folder that is open. Whoever may change that
    /// one can't lead it elsewhere, nor what is made in it for as long as it is open.
    fn new_in(
        &self,
        _folder: &std::fs::File,
        path: &Path,
        is_file: bool,
    ) -> Result<std::fs::File, OpError> {
        let made = match is_file {
            true => std::fs::File::create_new(path),
            false => std::fs::create_dir(path).and_then(|()| std::fs::File::open(path)),
        };
        made.map_err(crate::store::io_err)
    }
    /// Deletes a new file again.
    fn drop_new(&self, file: std::fs::File, path: &Path) {
        drop(file);
        let _ = std::fs::remove_file(path);
    }
    /// Makes the folder for what is kept of a removal's items. In the administrators'
    /// quarantine only they can look into it.
    fn make_private(&self, path: &Path) -> std::io::Result<()> {
        std::fs::create_dir(path)
    }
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
    /// An error means that Windows doesn't say now.
    fn accepts(&self, batch: &str, digest: &str) -> Result<bool, OpError>;
    fn forget(&self, batch: &str);
    /// Remembers that a folder with a free name was deleted for good, and when, as
    /// [`residue_core::time::file_stamp`] writes it.
    fn lose(&self, _folder: &str, _when: &str) -> Result<(), OpError> {
        Ok(())
    }
    /// The folders that were deleted for good, each with when.
    fn lost(&self) -> Result<Vec<(String, String)>, OpError> {
        Ok(Vec::new())
    }
    /// Forgets it again: it wasn't deleted after all.
    fn find(&self, _folder: &str) {}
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
    fn accepts(&self, _: &str, _: &str) -> Result<bool, OpError> {
        Ok(true)
    }
    fn forget(&self, _: &str) {}
}
