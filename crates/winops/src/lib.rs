//! The only crate that changes the machine.
//!
//! Everything goes through the documented owner of a thing: the file system by an
//! opened handle, the service control manager for services, Task Scheduler for
//! tasks. Nothing here decides *whether* to remove something; `residue-quarantine`
//! asks its allow-list and the caller's recheck first. An app's own uninstaller is
//! started here too (`launch`); what that changes is its own doing.
#![cfg(windows)]

pub mod account;
pub mod asking;
mod environment;
pub mod fsops;
pub mod inuse;
pub mod launch;
pub mod life;
pub mod machine;
pub mod net;
pub mod own;
pub mod pipe;
pub mod recorder;
pub mod regops;
pub mod rights;
pub mod setup;
mod starts;
pub mod svcops;
pub mod taskops;

use std::path::Path;

use residue_core::Target;
use residue_quarantine::{Home, OpError, Ops, Saved, Starts};
use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_DISK_FULL, ERROR_DISK_QUOTA_EXCEEDED,
    ERROR_FILE_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_HANDLE_DISK_FULL, ERROR_KEY_DELETED,
    ERROR_LOCK_VIOLATION, ERROR_PATH_NOT_FOUND, ERROR_SHARING_VIOLATION, WIN32_ERROR,
};

/// Why Residue would refuse to move this item every time, for a reason that lies in
/// the item itself and not in the moment. `None` too when Windows doesn't say.
pub fn never_moves(target: &Target) -> Option<String> {
    match target {
        Target::Task { path } => taskops::never_moves(path).ok()?,
        Target::Service { name } => svcops::never_moves(name).ok()?,
        _ => None,
    }
}

/// Windows, for the quarantine store.
#[derive(Debug, Default, Clone, Copy)]
pub struct WindowsOps;

impl Ops for WindowsOps {
    fn capture(&self, target: &Target) -> Result<Saved, OpError> {
        match target {
            Target::File { path } | Target::Folder { path } | Target::Shortcut { path } => {
                fsops::capture(Path::new(path), matches!(target, Target::Folder { .. }))
            }
            Target::RegKey { hive, view, key } => Ok(Saved::RegKey {
                key: regops::snapshot(*hive, *view, key)?,
            }),
            Target::RegValue {
                hive,
                view,
                key,
                name,
            } => Ok(Saved::RegValue {
                value: regops::read_value(*hive, *view, key, name)?,
            }),
            Target::Service { name } => svcops::capture(name),
            Target::Task { path } => taskops::capture(path),
        }
    }

    fn names(&self, saved: &Saved, file: Option<&Path>, folder: &str) -> Result<bool, OpError> {
        starts::names(saved, file, folder)
    }

    fn open_chosen(&self, folder: &Path) -> Result<std::fs::File, OpError> {
        fsops::open_chosen(folder)
    }

    fn new_in(
        &self,
        folder: &std::fs::File,
        path: &Path,
        is_file: bool,
    ) -> Result<std::fs::File, OpError> {
        fsops::new_in(folder, path.file_name().ok_or(OpError::Missing)?, is_file)
    }

    fn drop_new(&self, file: std::fs::File, _path: &Path) {
        let _ = fsops::delete(&file);
    }

    fn take(&self, target: &Target, saved: &Saved, slot: &Path) -> Result<(), OpError> {
        if !matches!(target, Target::Folder { .. }) {
            starts::read_again();
        }
        match (target, saved) {
            (
                Target::File { path } | Target::Folder { path } | Target::Shortcut { path },
                Saved::Path { name },
            ) => fsops::take(
                Path::new(path),
                &slot.join(name),
                matches!(target, Target::Folder { .. }),
            ),
            (Target::RegKey { hive, view, key }, Saved::RegKey { key: k }) => {
                regops::remove_key(*hive, *view, key, k)
            }
            (
                Target::RegValue {
                    hive,
                    view,
                    key,
                    name,
                },
                Saved::RegValue { value },
            ) => regops::remove_value(*hive, *view, key, name, value),
            (Target::Service { name }, Saved::Service { service }) => svcops::remove(name, service),
            (Target::Task { path }, Saved::Task { xml, .. }) => taskops::remove(path, xml),
            _ => Err(mismatch()),
        }
    }

    fn put_back(
        &self,
        target: &Target,
        saved: &Saved,
        slot: &Path,
        fill: bool,
    ) -> Result<Vec<String>, OpError> {
        let done = match (target, saved) {
            (
                Target::File { path } | Target::Folder { path } | Target::Shortcut { path },
                Saved::Path { name },
            ) => {
                return fsops::put_back(
                    &slot.join(name),
                    Path::new(path),
                    matches!(target, Target::Folder { .. }),
                )
            }
            (Target::RegKey { hive, view, key }, Saved::RegKey { key: k }) => {
                regops::restore_key(*hive, *view, key, k, fill)
            }
            (
                Target::RegValue {
                    hive, view, key, ..
                },
                Saved::RegValue { value },
            ) => regops::restore_value(*hive, *view, key, value),
            (Target::Service { .. }, Saved::Service { service }) => svcops::restore(service, fill),
            (Target::Task { path }, Saved::Task { xml, sddl }) => {
                if fill && taskops::exists(path)? {
                    // It is there, but without its permissions. Only when it is the
                    // same task otherwise.
                    taskops::remove(path, xml)?;
                }
                taskops::restore(path, xml, sddl.as_deref())
            }
            _ => Err(mismatch()),
        };
        done.map(|()| Vec::new())
    }

    fn flush(&self, target: &Target) -> Result<(), OpError> {
        use residue_core::{Hive, RegView};
        match target {
            // A rename is on disk with the record that is written after it, and a copy
            // was flushed when it was made.
            Target::File { .. } | Target::Folder { .. } | Target::Shortcut { .. } => Ok(()),
            Target::RegKey { hive, view, key }
            | Target::RegValue {
                hive, view, key, ..
            } => regops::flush(*hive, *view, key),
            Target::Service { name } => regops::flush(
                Hive::LocalMachine,
                RegView::Native64,
                &format!(r"SYSTEM\CurrentControlSet\Services\{name}"),
            ),
            Target::Task { path } => {
                regops::flush(Hive::LocalMachine, RegView::Native64, "SOFTWARE")?;
                taskops::flush(path);
                Ok(())
            }
        }
    }

    fn present(&self, target: &Target) -> Result<bool, OpError> {
        match target {
            Target::File { path } | Target::Folder { path } | Target::Shortcut { path } => {
                fsops::present(Path::new(path))
            }
            Target::RegKey { hive, view, key } => regops::key_exists(*hive, *view, key),
            Target::RegValue {
                hive,
                view,
                key,
                name,
            } => match regops::read_value(*hive, *view, key, name) {
                Ok(_) => Ok(true),
                Err(OpError::Missing) => Ok(false),
                Err(e) => Err(e),
            },
            Target::Service { name } => svcops::exists(name),
            Target::Task { path } => taskops::exists(path),
        }
    }

    fn starts(&self, saved: &Saved, file: Option<&Path>, own: bool) -> Vec<(String, Starts)> {
        // When Windows doesn't say who it is, the person counts as one of the others.
        let person = own.then(account::own_sid).and_then(Result::ok);
        starts::who_decides(saved, file, person.as_deref())
    }

    fn links_in(&self, kept: &Path, original: &str) -> Result<Vec<String>, OpError> {
        fsops::links_in(kept, Path::new(original))
    }

    fn still_needed(&self, folder: &str) -> Result<(), OpError> {
        starts::still_needed(folder)
    }

    fn done(&self) {
        starts::read_again();
        // Otherwise what starts at sign-in could be back after a power cut, and its folder not.
        let _ = regops::flush(
            residue_core::Hive::CurrentUser,
            residue_core::RegView::Native64,
            "Software",
        );
        // This one is a file of its own.
        let _ = regops::flush(
            residue_core::Hive::CurrentUser,
            residue_core::RegView::Native64,
            r"Software\Classes",
        );
    }

    fn others_decide(&self, folder: &str) -> Starts {
        starts::at(folder, None)
    }

    fn others_take(&self, folder: &str) -> Starts {
        match own::free_name_on(Path::new(folder), None) {
            Ok(None) => Starts::Safely,
            Ok(Some(_)) => Starts::NothingYet,
            Err(_) => Starts::Unknown,
        }
    }

    fn homes(
        &self,
        saved: &Saved,
        file: Option<&Path>,
        own: bool,
    ) -> Result<Vec<(String, Home)>, OpError> {
        let person = match own {
            true => Some(account::own_sid()?),
            false => None,
        };
        starts::homes(saved, file, person.as_deref())
    }

    fn home_of(&self, folder: &str) -> Result<Option<Home>, OpError> {
        starts::home_of(folder, None)
    }

    fn open_kept(&self, path: &Path, folder: bool) -> Result<std::fs::File, OpError> {
        fsops::open_kept(path, folder)
    }

    fn make_private(&self, path: &Path) -> std::io::Result<()> {
        let shared = account::folder("ProgramData").map(|p| Path::new(&p).to_path_buf());
        if !shared.is_some_and(|p| path.starts_with(p)) {
            return std::fs::create_dir(path);
        }
        machine::make_private(path, machine::ADMINS)
            .map_err(|e| std::io::Error::other(e.to_string()))
    }

    fn delete_tree(&self, path: &Path) -> Result<(), OpError> {
        fsops::delete_tree(path)
    }
}

fn mismatch() -> OpError {
    OpError::Refused("The saved copy does not match the item.".into())
}

pub(crate) fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    s.as_ref().encode_wide().chain([0]).collect()
}

pub(crate) fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// The Win32 error inside a `windows` error, or 0.
pub(crate) fn code(e: &windows::core::Error) -> u32 {
    let hr = e.code().0 as u32;
    if hr >> 16 == 0x8007 {
        hr & 0xFFFF
    } else {
        0
    }
}

pub(crate) fn from_code(code: u32) -> OpError {
    match WIN32_ERROR(code) {
        ERROR_ACCESS_DENIED => OpError::AccessDenied,
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND | ERROR_KEY_DELETED => OpError::Missing,
        ERROR_ALREADY_EXISTS | ERROR_FILE_EXISTS => OpError::Exists,
        ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION => OpError::InUse(Vec::new()),
        ERROR_DISK_FULL | ERROR_HANDLE_DISK_FULL | ERROR_DISK_QUOTA_EXCEEDED => OpError::Full,
        _ => {
            let e = std::io::Error::from_raw_os_error(code as i32);
            OpError::Io(format!("Windows reported: {e}"))
        }
    }
}

pub(crate) fn from_win(e: windows::core::Error) -> OpError {
    match code(&e) {
        0 => OpError::Io(format!("Windows reported: {}", e.message())),
        c => from_code(c),
    }
}

pub(crate) fn check(e: WIN32_ERROR) -> Result<(), OpError> {
    if e.0 == 0 {
        Ok(())
    } else {
        Err(from_code(e.0))
    }
}

/// A file handle that closes itself.
pub(crate) struct Handle(pub windows::Win32::Foundation::HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle is ours and still open.
        let _ = unsafe { windows::Win32::Foundation::CloseHandle(self.0) };
    }
}
