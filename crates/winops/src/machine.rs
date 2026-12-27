//! The quarantine for things every user shares: a folder only administrators can
//! change, and fingerprints of its records in a key only they can write.

use std::path::Path;

use residue_core::channel::Channel;
use residue_quarantine::{OpError, Seal};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::Security::Authorization::*;
use windows::Win32::Security::*;
use windows::Win32::Storage::FileSystem::*;

use crate::{check, from_win, regops, wide, Handle};

/// Administrators and Windows change it, everyone can read it, nothing is
/// inherited from ProgramData (where any user may write).
const LOCKED: &str = "O:BAG:BAD:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)";

/// A security descriptor made from text.
pub(crate) struct Descriptor(PSECURITY_DESCRIPTOR);

impl Descriptor {
    pub fn parse(sddl: &str) -> Result<Self, OpError> {
        let w = wide(sddl);
        let mut sd = PSECURITY_DESCRIPTOR::default();
        // SAFETY: `w` is zero-terminated; Windows allocates the result.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(w.as_ptr()),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
        }
        .map_err(from_win)?;
        Ok(Descriptor(sd))
    }

    pub fn as_ptr(&self) -> PSECURITY_DESCRIPTOR {
        self.0
    }

    /// The owner it names, which points into this descriptor.
    fn owner(&self) -> Result<Option<PSID>, OpError> {
        let mut owner = PSID::default();
        let mut by_default = Default::default();
        // SAFETY: the descriptor is live, and so are the out pointers.
        unsafe { GetSecurityDescriptorOwner(self.0, &mut owner, &mut by_default) }
            .map_err(from_win)?;
        Ok((!owner.0.is_null()).then_some(owner))
    }

    /// Whether this program may set the owner that the descriptor names.
    pub fn may_set_owner(&self) -> bool {
        self.owner().is_ok_and(crate::account::may_give_to)
    }

    /// Whether it names Windows' own account (SYSTEM) as the owner.
    pub fn is_windows_own(&self) -> bool {
        self.is_owner(WinLocalSystemSid)
    }

    fn is_owner(&self, who: WELL_KNOWN_SID_TYPE) -> bool {
        // SAFETY: the owner points into this descriptor, which outlives the check.
        let same = |o: PSID| unsafe { IsWellKnownSid(o, who) }.as_bool();
        self.owner().is_ok_and(|o| o.is_some_and(same))
    }

    /// Whether this program could set that owner once it runs as administrator.
    pub fn an_admin_may_set_owner(&self) -> bool {
        self.may_set_owner() || self.is_owner(WinBuiltinAdministratorsSid)
    }
}

impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: allocated by Windows with LocalAlloc, freed once.
        unsafe { LocalFree(Some(HLOCAL(self.0 .0))) };
    }
}

/// A descriptor as text.
///
/// # Safety
/// `sd` must point to a valid security descriptor.
pub(crate) unsafe fn sddl_of(
    sd: PSECURITY_DESCRIPTOR,
    what: OBJECT_SECURITY_INFORMATION,
) -> Result<String, OpError> {
    let mut text = PWSTR::null();
    // SAFETY: the caller vouches for `sd`; Windows allocates the text, freed once.
    unsafe {
        ConvertSecurityDescriptorToStringSecurityDescriptorW(
            sd,
            SDDL_REVISION_1,
            what,
            &mut text,
            None,
        )
        .map_err(from_win)?;
        let s = String::from_utf16_lossy(text.as_wide());
        LocalFree(Some(HLOCAL(text.0.cast())));
        Ok(s)
    }
}

/// Owner, group and permissions of a file or folder.
pub fn path_sddl(path: &Path) -> Result<String, OpError> {
    let w = wide(path);
    let what = OWNER_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
    // SAFETY: strings and out pointers live through the calls; the descriptor is
    // freed once.
    unsafe {
        let h = Handle(
            CreateFileW(
                PCWSTR(w.as_ptr()),
                READ_CONTROL.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                None,
            )
            .map_err(from_win)?,
        );
        let mut sd = PSECURITY_DESCRIPTOR::default();
        check(GetSecurityInfo(
            h.0,
            SE_FILE_OBJECT,
            what,
            None,
            None,
            None,
            None,
            Some(&mut sd),
        ))?;
        sddl_of(Descriptor(sd).as_ptr(), what)
    }
}

/// Makes the locked folder `base` when it is missing. A folder that is already
/// there with other permissions was not made by Residue and is refused.
pub fn lock_down(base: &Path) -> Result<(), OpError> {
    make_folder(base, LOCKED)?;
    if is_locked_folder(base) {
        Ok(())
    } else {
        Err(OpError::Refused(
            "Residue's own folder was changed by something else.".into(),
        ))
    }
}

/// Makes a folder inside a locked one with these permissions, unless it is there. Only
/// administrators can have made one there.
pub(crate) fn make_private(folder: &Path, sddl: &str) -> Result<(), OpError> {
    make_folder(folder, sddl)?;
    if is_real_folder(folder) {
        Ok(())
    } else {
        Err(OpError::Refused(
            "Residue's own folder was changed by something else.".into(),
        ))
    }
}

fn make_folder(base: &Path, sddl: &str) -> Result<(), OpError> {
    let d = Descriptor::parse(sddl)?;
    let sa = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: d.as_ptr().0,
        bInheritHandle: false.into(),
    };
    let w = wide(base);
    // SAFETY: the descriptor and the path outlive the call.
    match unsafe { CreateDirectoryW(PCWSTR(w.as_ptr()), Some(&sa)) }.map_err(from_win) {
        Ok(()) | Err(OpError::Exists) => Ok(()),
        Err(e) => Err(e),
    }
}

fn is_real_folder(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    std::fs::symlink_metadata(path)
        .is_ok_and(|m| m.is_dir() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0)
}

/// Whether this is a real folder with the permissions that [`lock_down`] gives.
pub fn is_locked_folder(base: &Path) -> bool {
    is_real_folder(base) && path_sddl(base).is_ok_and(|s| is_locked(&s))
}

/// Owned by administrators or Windows, protected from ProgramData's permissions,
/// and with no entry beyond the three Residue sets.
fn is_locked(sddl: &str) -> bool {
    let Some((head, dacl)) = sddl.split_once("D:") else {
        return false;
    };
    let Some((flags, aces)) = dacl.split_once('(') else {
        return false;
    };
    let ours = ["A;OICI;FA;;;SY", "A;OICI;FA;;;BA", "A;OICI;0x1200a9;;;BU"];
    (head.starts_with("O:BA") || head.starts_with("O:SY"))
        && flags.contains('P')
        && aces
            .split(['(', ')'])
            .filter(|a| !a.is_empty())
            .all(|a| ours.contains(&a))
}

/// Fingerprints of the machine quarantine's records.
#[derive(Debug, Clone)]
pub struct RegistrySeal {
    pub key: String,
}

impl RegistrySeal {
    pub fn current() -> Self {
        RegistrySeal {
            key: format!(r"SOFTWARE\{}\Seals", Channel::current().data_dir_name()),
        }
    }

    fn read(&self, batch: &str) -> String {
        regops::read_text(&self.key, batch).unwrap_or_default()
    }
}

impl Seal for RegistrySeal {
    fn prepare(&self, batch: &str, now: Option<&str>, new: &str) -> Result<(), OpError> {
        let both = now.map_or(new.to_string(), |n| format!("{n};{new}"));
        regops::write_text(&self.key, batch, &both)?;
        // The record is flushed right after this. Without the same here, a power cut
        // could leave a record on disk that nothing knows. On a full drive the seal
        // still holds for as long as Windows runs, which is all that can be done.
        use residue_core::{Hive, RegView};
        let _ = regops::flush(Hive::LocalMachine, RegView::Native64, &self.key);
        Ok(())
    }

    fn settle(&self, batch: &str, new: &str) -> Result<(), OpError> {
        regops::write_text(&self.key, batch, new)
    }

    fn accepts(&self, batch: &str, digest: &str) -> bool {
        self.read(batch).split(';').any(|d| d == digest)
    }

    fn forget(&self, batch: &str) {
        use residue_core::{Hive, RegView};
        let (hive, view) = (Hive::LocalMachine, RegView::Native64);
        if let Ok(v) = regops::read_value(hive, view, &self.key, batch) {
            let _ = regops::remove_value(hive, view, &self.key, batch, &v);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_own_permissions_count_as_locked() {
        assert!(is_locked(LOCKED));
        assert!(is_locked(
            "O:SYG:SYD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)"
        ));
        for bad in [
            "O:BAG:BAD:AI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)",
            "O:BUG:BAD:PAI(A;OICI;FA;;;SY)",
            "O:BAG:BAD:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BU)",
            "O:BAG:BA",
        ] {
            assert!(!is_locked(bad), "{bad}");
        }
    }
}
