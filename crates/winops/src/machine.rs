//! The quarantine for things every user shares: a folder only administrators can
//! change, and fingerprints of its records in a key only they can write.

use std::path::{Path, PathBuf};

use residue_core::channel::Channel;
use residue_core::paths::normalize;
use residue_quarantine::{OpError, Seal};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::Security::Authorization::*;
use windows::Win32::Security::*;
use windows::Win32::Storage::FileSystem::*;

use crate::{check, from_win, fsops, regops, wide, Handle};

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
    // SAFETY: the text is zero-terminated and lives through the call.
    let h = unsafe {
        CreateFileW(
            PCWSTR(w.as_ptr()),
            READ_CONTROL.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            None,
        )
    };
    handle_sddl(&Handle(h.map_err(from_win)?))
}

/// The same for an open file or folder.
pub(crate) fn handle_sddl(h: &Handle) -> Result<String, OpError> {
    let what = OWNER_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
    // SAFETY: a live handle and out pointer; the descriptor is freed once.
    unsafe {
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

/// Makes the locked folder `base` when it is missing. One that is already there and that
/// Residue didn't make is refused.
pub fn lock_down(base: &Path) -> Result<(), OpError> {
    let is_new = make_folder(base, LOCKED)?;
    if is_new || is_from_before(base) {
        let done = remember(base);
        if let (Err(e), true) = (&done, is_new) {
            let _ = std::fs::remove_dir(base);
            return Err(e.clone());
        }
    }
    if is_known(base) {
        Ok(())
    } else {
        Err(OpError::Refused(
            "Residue's own folder was changed by something else.".into(),
        ))
    }
}

/// Notes that this folder is Residue's own.
pub(crate) fn remember(base: &Path) -> Result<(), OpError> {
    let id = fsops::identity(base)?;
    regops::write_text(&folders(), &name_of(base), &id)
}

/// Forgets the folder again.
pub(crate) fn forget_folder(base: &Path) {
    take_out(&folders(), &name_of(base));
}

/// Makes the same folder without remembering it. Whether it was made.
pub(crate) fn make_locked(base: &Path) -> Result<bool, OpError> {
    make_folder(base, LOCKED)
}

/// Whether this is a folder that Residue made. Its permissions don't show that: any program can
/// move a folder of an administrator's out of the person's temporary files to a free name in
/// ProgramData, and close it then.
pub fn is_known(base: &Path) -> bool {
    let is = |key: &str, name: &str| {
        let id = fsops::identity(base);
        id.is_ok_and(|id| regops::read_text(key, name).is_ok_and(|kept| kept == id))
    };
    is_locked_folder(base)
        && (is(&folders(), &name_of(base))
            || is_where_installed(base) && is(&crate::own::entry_key(), FOLDER_ID)
            || is_from_before(base))
}

/// Where the entry in Installed apps has the same for the program's folder.
pub(crate) const FOLDER_ID: &str = "FolderId";

fn is_where_installed(base: &Path) -> bool {
    let there = crate::own::installed();
    there.is_some_and(|i| normalize(&i.dir) == name_of(base))
}

/// Which folders Residue made in ProgramData. Only administrators change this key.
fn folders() -> String {
    format!(r"SOFTWARE\{}\Folders", Channel::current().data_dir_name())
}

fn name_of(base: &Path) -> String {
    normalize(&base.to_string_lossy())
}

/// One that Residue made before it remembered them, which was before the first release. Other
/// things that only administrators can write say so.
fn is_from_before(base: &Path) -> bool {
    let has =
        |key: &str, name: &str| !matches!(regops::read_text(key, name), Err(OpError::Missing));
    let own = format!(r"SOFTWARE\{}", Channel::current().data_dir_name());
    // The names of lost folders can stay without the folder itself.
    let used = ["Seals", "Lists"].iter().any(|k| {
        let (hive, view) = (
            residue_core::Hive::LocalMachine,
            residue_core::RegView::Native64,
        );
        let key = regops::snapshot(hive, view, &format!(r"{own}\{k}"));
        key.is_ok_and(|k| !k.values.is_empty())
    });
    let shared = crate::account::folder("ProgramData");
    let shared = shared.map(|p| Path::new(&p).join(Channel::current().data_dir_name()));
    is_locked_folder(base)
        && !has(&folders(), &name_of(base))
        && (used && shared.is_some_and(|s| name_of(&s) == name_of(base))
            || is_where_installed(base) && !has(&crate::own::entry_key(), FOLDER_ID))
}

/// Where uninstallers with Residue's rights unpack themselves.
pub const UNINSTALLERS: &str = "uninstallers";

pub(crate) fn uninstallers() -> Result<PathBuf, OpError> {
    let base = crate::account::folder("ProgramData").ok_or(OpError::Missing)?;
    let base = Path::new(&base).join(Channel::current().data_dir_name());
    lock_down(&base)?;
    let dir = base.join(UNINSTALLERS);
    make_private(&dir, ADMINS)?;
    Ok(dir)
}

/// Only for administrators and Windows itself.
pub(crate) const ADMINS: &str = "O:BAG:BAD:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)";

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

/// Whether it was made, and wasn't there already.
fn make_folder(base: &Path, sddl: &str) -> Result<bool, OpError> {
    let d = Descriptor::parse(sddl)?;
    let sa = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: d.as_ptr().0,
        bInheritHandle: false.into(),
    };
    let w = wide(base);
    // SAFETY: the descriptor and the path outlive the call.
    match unsafe { CreateDirectoryW(PCWSTR(w.as_ptr()), Some(&sa)) }.map_err(from_win) {
        Ok(()) => Ok(true),
        Err(OpError::Exists) => Ok(false),
        Err(e) => Err(e),
    }
}

pub(crate) fn is_real_folder(path: &Path) -> bool {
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

    /// The key with the folders that were deleted for good.
    fn lost_folders(&self) -> String {
        format!(r"{}\Lost", self.key)
    }

    fn read(&self, batch: &str) -> Result<String, OpError> {
        match regops::read_text(&self.key, batch) {
            Err(OpError::Missing) => Ok(String::new()),
            r => r,
        }
    }
}

/// Whether someone still has things in a Quarantine of their own, which the names of folders that
/// were deleted for good are kept for. `with_own` counts this account's too.
pub(crate) fn others_have_things(with_own: bool) -> bool {
    let own = crate::account::folder("LOCALAPPDATA").map(|l| normalize(&l));
    crate::account::homes_of_people().iter().any(|home| {
        let local = format!(r"{home}\AppData\Local");
        let dir = Path::new(&local).join(Channel::current().data_dir_name());
        let is_own = own.as_ref() == Some(&normalize(&local));
        // One that can't be looked at may have some.
        let holds = match std::fs::read_dir(dir.join("quarantine")) {
            Ok(all) => all
                .flatten()
                .any(|e| e.file_type().is_ok_and(|t| t.is_dir())),
            Err(e) => ![
                std::io::ErrorKind::NotFound,
                std::io::ErrorKind::NotADirectory,
            ]
            .contains(&e.kind()),
        };
        holds && (with_own || !is_own)
    })
}

fn take_out(key: &str, name: &str) {
    use residue_core::{Hive, RegView};
    let (hive, view) = (Hive::LocalMachine, RegView::Native64);
    if let Ok(v) = regops::read_value(hive, view, key, name) {
        let _ = regops::remove_value(hive, view, key, name, &v);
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

    fn accepts(&self, batch: &str, digest: &str) -> Result<bool, OpError> {
        Ok(self.read(batch)?.split(';').any(|d| d == digest))
    }

    fn forget(&self, batch: &str) {
        take_out(&self.key, batch);
    }

    fn lose(&self, folder: &str, when: &str) -> Result<(), OpError> {
        regops::write_text(&self.lost_folders(), folder, when)
    }

    fn lost(&self) -> Result<Vec<(String, String)>, OpError> {
        use residue_core::{Hive, RegView};
        let key = self.lost_folders();
        let all = match regops::snapshot(Hive::LocalMachine, RegView::Native64, &key) {
            Err(OpError::Missing) => return Ok(Vec::new()),
            all => all?,
        };
        let one = |v: residue_quarantine::ValueSnapshot| {
            let when = crate::starts::text_of(v.vtype, &v.data)?;
            Some((v.name, when.trim_end_matches('\0').to_string()))
        };
        Ok(all.values.into_iter().filter_map(one).collect())
    }

    fn find(&self, folder: &str) {
        take_out(&self.lost_folders(), folder);
    }
}

/// Remembers which app records are Residue's own, in a key that only administrators can
/// change. Without their rights nothing is remembered, and a record is then doubted.
pub(crate) fn record_seals() -> residue_core::app::Seals {
    const HIVE: residue_core::Hive = residue_core::Hive::LocalMachine;
    const VIEW: residue_core::RegView = residue_core::RegView::Native64;
    /// Two people on one PC can have a record of the same app, and what one of them has is not
    /// the other's to know: the names of the records say it.
    fn key() -> Option<(String, String)> {
        let person = crate::account::own_sid().ok()?;
        let all = format!(r"SOFTWARE\{}\Records", Channel::current().data_dir_name());
        Some((format!(r"{all}\{person}"), person))
    }
    fn put(file: &str, digest: Option<&str>) {
        let Some((key, person)) = key() else { return };
        let file = file.to_lowercase();
        match digest {
            Some(d) => {
                let closed = format!("O:BAG:BAD:P(A;CI;KA;;;SY)(A;CI;KA;;;BA)(A;CI;KR;;;{person})");
                let made = regops::make_closed(&key, &closed);
                drop(made.and_then(|()| regops::write_text(&key, &file, d)));
            }
            None => {
                if let Ok(v) = regops::read_value(HIVE, VIEW, &key, &file) {
                    let _ = regops::remove_value(HIVE, VIEW, &key, &file, &v);
                }
            }
        }
    }
    residue_core::app::Seals {
        put,
        holds: |file, digest| {
            let kept = key().map(|(key, _)| regops::read_text(&key, &file.to_lowercase()));
            kept.is_some_and(|k| k.is_ok_and(|d| d == digest))
        },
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
