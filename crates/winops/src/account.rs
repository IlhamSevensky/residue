//! Whose account this program runs in, and Windows' own folders.

use residue_quarantine::OpError;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{GetLastError, LocalFree, ERROR_NOT_ALL_ASSIGNED, HLOCAL};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::*;
use windows::Win32::System::RemoteDesktop::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};

use residue_winsys::rights::{self, own_token, Before};

use crate::{from_win, Handle};

pub(crate) fn sid_of(process: windows::Win32::Foundation::HANDLE) -> Result<String, OpError> {
    // SAFETY: the size is asked for first; the SID points into the live buffer.
    unsafe {
        let mut token = Default::default();
        OpenProcessToken(process, TOKEN_QUERY, &mut token).map_err(from_win)?;
        let token = Handle(token);
        let mut need = 0u32;
        let _ = GetTokenInformation(token.0, TokenUser, None, 0, &mut need);
        let mut buf = vec![0u64; (need as usize).div_ceil(8).max(1)];
        GetTokenInformation(
            token.0,
            TokenUser,
            Some(buf.as_mut_ptr().cast()),
            need,
            &mut need,
        )
        .map_err(from_win)?;
        let user = &*buf.as_ptr().cast::<TOKEN_USER>();
        sid_text(user.User.Sid)
    }
}

/// An account's identifier as text.
///
/// # Safety
/// `sid` must point to a valid SID.
pub(crate) unsafe fn sid_text(sid: PSID) -> Result<String, OpError> {
    let mut text = PWSTR::null();
    // SAFETY: the caller vouches for `sid`; Windows allocates the text, freed once.
    unsafe {
        ConvertSidToStringSidW(sid, &mut text).map_err(from_win)?;
        let s = String::from_utf16_lossy(text.as_wide());
        LocalFree(Some(HLOCAL(text.0.cast())));
        Ok(s)
    }
}

/// The account this program runs in, as Windows' own identifier.
pub fn own_sid() -> Result<String, OpError> {
    // SAFETY: a pseudo handle that needs no closing.
    sid_of(unsafe { GetCurrentProcess() })
}

/// Calls `f` with the identifier of the account this program runs in.
/// Where Windows lists the folders of all accounts.
pub(crate) const PROFILES: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList";

/// The own folder of the account with this identifier.
pub fn profile_of(sid: &str) -> Result<String, OpError> {
    let dir = crate::regops::read_text(&format!(r"{PROFILES}\{sid}"), "ProfileImagePath")?;
    Ok(residue_core::paths::expand_env(&dir, &folder))
}

/// The own folders of all people that this PC knows.
pub(crate) fn homes_of_people() -> Vec<String> {
    let all = crate::regops::keys_in(PROFILES).unwrap_or_default();
    let people = all.iter().filter(|s| residue_core::trace::is_person(s));
    homes_from(people.filter_map(|s| profile_of(s).ok()))
}

/// The people's homes, kept as boundaries. A home is deliberately NOT filtered by
/// `is_judgeable`: it marks a folder that belongs to someone else, which must hold even when
/// the home is not a path Residue would ever remove (a profile moved onto a share, or one with
/// an odd name). Dropping such a home would leave that person's files looking like the current
/// user's, so a record or recording could offer them to the wrong account.
fn homes_from(homes: impl IntoIterator<Item = String>) -> Vec<String> {
    homes.into_iter().collect()
}

/// Whether this runs as Windows itself, which has no usual rights to go back to.
pub fn is_windows_itself() -> bool {
    own_sid().is_ok_and(|s| s == "S-1-5-18")
}

pub(crate) fn with_own_sid<T>(f: impl FnOnce(PSID) -> T) -> Result<T, OpError> {
    let token = own_token(TOKEN_QUERY).map_err(from_win)?;
    let mut need = 0u32;
    // SAFETY: the size is asked for first; the SID points into the live buffer.
    unsafe {
        let _ = GetTokenInformation(*token, TokenUser, None, 0, &mut need);
        let mut buf = vec![0u64; (need as usize).div_ceil(8).max(1)];
        let at = Some(buf.as_mut_ptr().cast());
        GetTokenInformation(*token, TokenUser, at, need, &mut need).map_err(from_win)?;
        Ok(f((*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid))
    }
}

/// Whether Windows lets this program make someone the owner of something: its own
/// account, or a group it may hand things to, which is what administrators have.
/// `owner` is `None` for a descriptor that names no owner.
pub(crate) fn may_give_to(owner: Option<PSID>) -> bool {
    const SE_GROUP_OWNER: u32 = 8;
    let Some(owner) = owner else { return true };
    // SAFETY: `owner` is live; the sizes are asked for first, and the SIDs point
    // into buffers that outlive their use.
    unsafe {
        let mut token = Default::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let token = Handle(token);
        let read = |what: TOKEN_INFORMATION_CLASS| -> Option<Vec<u64>> {
            let mut need = 0u32;
            let _ = GetTokenInformation(token.0, what, None, 0, &mut need);
            let mut buf = vec![0u64; (need as usize).div_ceil(8).max(1)];
            GetTokenInformation(
                token.0,
                what,
                Some(buf.as_mut_ptr().cast()),
                need,
                &mut need,
            )
            .ok()?;
            Some(buf)
        };
        let me = read(TokenUser).is_some_and(|b| {
            let user = &*b.as_ptr().cast::<TOKEN_USER>();
            EqualSid(user.User.Sid, owner).is_ok()
        });
        me || read(TokenGroups).is_some_and(|b| {
            let g = b.as_ptr().cast::<TOKEN_GROUPS>();
            let count = (*g).GroupCount as usize;
            let first = std::ptr::addr_of!((*g).Groups).cast::<SID_AND_ATTRIBUTES>();
            std::slice::from_raw_parts(first, count)
                .iter()
                .any(|x| x.Attributes & SE_GROUP_OWNER != 0 && EqualSid(x.Sid, owner).is_ok())
        })
    }
}

/// Runs `f` while this thread, and only it, may give things back to any owner: a
/// right administrators have, but that is off until it is asked for. `None`, without
/// running `f`, when this program doesn't have it.
pub(crate) fn with_restore_right<T>(f: impl FnOnce() -> T) -> Option<T> {
    let before = Before::now()?;
    // It would be a copy of the program's rights, and this thread has less on purpose.
    if before.is_borrowed() {
        return None;
    }
    // SAFETY: the token is this thread's own copy; every pointer is to a live local.
    unsafe {
        ImpersonateSelf(SecurityImpersonation).ok()?;
        let mut token = Default::default();
        let rights = TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY;
        OpenThreadToken(GetCurrentThread(), rights, true, &mut token).ok()?;
        let token = Handle(token);
        let mut on = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            ..Default::default()
        };
        on.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
        LookupPrivilegeValueW(None, SE_RESTORE_NAME, &mut on.Privileges[0].Luid).ok()?;
        AdjustTokenPrivileges(token.0, false, Some(&on), 0, None, None).ok()?;
        // It also says yes when the account doesn't have the right.
        if GetLastError() == ERROR_NOT_ALL_ASSIGNED {
            return None;
        }
        Some(f())
    }
}

/// [`residue_winsys::rights::with_usual_rights`], for a step that can fail.
pub fn with_usual_rights<T>(f: impl FnOnce() -> Result<T, OpError>) -> Result<T, OpError> {
    rights::with_usual_rights(f).map_err(from_win)?
}

/// Whether Windows splits this account in two and this program is the half with an
/// administrator's rights.
pub(crate) fn is_split() -> Result<bool, OpError> {
    rights::is_split().map_err(from_win)
}

/// Whether an administrator's program can go back to fewer rights: Windows itself can't, nor can
/// an account whose programs all have the same.
pub fn has_usual_rights() -> bool {
    !is_windows_itself() && is_split().unwrap_or(false)
}

/// Whether someone else than this program's account is signed in where it runs, or Windows
/// doesn't say. Asked where no desktop shows it: the person can end that.
pub(crate) fn is_someone_elses_session() -> bool {
    let ask = |what: WTS_INFO_CLASS| -> Option<String> {
        let (mut text, mut size) = (PWSTR::null(), 0u32);
        // SAFETY: live out pointers; Windows allocates the text, which ends with a zero and is
        // freed once.
        unsafe {
            let own = Some(WTS_CURRENT_SERVER_HANDLE);
            WTSQuerySessionInformationW(own, WTS_CURRENT_SESSION, what, &mut text, &mut size)
                .ok()?;
            let said = String::from_utf16_lossy(text.as_wide());
            WTSFreeMemory(text.0.cast());
            Some(said)
        }
    };
    let (Some(name), Some(place)) = (ask(WTSUserName), ask(WTSDomainName)) else {
        return true;
    };
    // Nobody is signed in where services run.
    if name.is_empty() {
        return false;
    }
    let whole = crate::wide(format!(r"{place}\{name}"));
    let mut sid = [0u64; 16];
    let mut domain = [0u16; 512];
    let (mut size, mut length) = (size_of_val(&sid) as u32, domain.len() as u32);
    let mut kind = SID_NAME_USE::default();
    // SAFETY: a zero-terminated name and live buffers with their sizes.
    let theirs = unsafe {
        let at = PSID(sid.as_mut_ptr().cast());
        LookupAccountNameW(
            PCWSTR::null(),
            PCWSTR(whole.as_ptr()),
            Some(at),
            &mut size,
            Some(PWSTR(domain.as_mut_ptr())),
            &mut length,
            &mut kind,
        )
        .ok()
        .and_then(|()| sid_text(at).ok())
    };
    theirs.is_none() || theirs != own_sid().ok()
}

/// A program that runs now.
pub struct Running {
    pub pid: u32,
    pub session: u32,
    /// Its account's identifier.
    pub account: String,
}

/// The programs of all sessions whose account Windows says: all of them to an administrator.
pub fn programs() -> Result<Vec<Running>, OpError> {
    let (mut all, mut count) = (std::ptr::null_mut(), 0u32);
    // SAFETY: Windows allocates the list, which is read up to its length and freed once.
    // The accounts in it live as long.
    unsafe {
        WTSEnumerateProcessesW(None, 0, 1, &mut all, &mut count).map_err(from_win)?;
        let list = std::slice::from_raw_parts(all, count as usize);
        let known = list.iter().filter(|p| !p.pUserSid.is_invalid());
        let known = known.filter_map(|p| {
            Some(Running {
                pid: p.ProcessId,
                session: p.SessionId,
                account: sid_text(p.pUserSid).ok()?,
            })
        });
        let found = known.collect();
        WTSFreeMemory(all.cast());
        Ok(found)
    }
}

/// The account of a program that runs now.
pub fn of_program(pid: u32) -> Result<String, OpError> {
    let found = programs()?.into_iter().find(|p| p.pid == pid);
    found.map(|p| p.account).ok_or(OpError::Missing)
}

/// Whether this program runs in the account of the person at the desktop. With
/// "Run as administrator" and another account's password it does not, and then
/// `HKCU` and AppData are not theirs. Without a desktop it is who is signed in there.
pub fn is_desktop_user() -> bool {
    // SAFETY: plain queries with live out pointers.
    let desktop = unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(GetShellWindow(), Some(&mut pid));
        if pid == 0 {
            return !is_someone_elses_session();
        }
        match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(h) => sid_of(Handle(h).0),
            // Another account's process can't always be opened.
            Err(_) => return false,
        }
    };
    // SAFETY: gives a constant for this process, which needs no closing.
    let own = sid_of(unsafe { GetCurrentProcess() });
    match (own, desktop) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// Folders asked from Windows itself. Environment variables can be changed by
/// the user's own programs, so the administrator step never goes by them.
pub use residue_winsys::places::folder;

#[cfg(test)]
mod tests {
    #[test]
    fn the_session_is_this_accounts_or_nobodys() {
        assert!(!is_someone_elses_session());
    }

    #[test]
    fn a_home_we_would_never_touch_is_still_a_boundary() {
        // A profile on a share or one with an odd name is not a path Residue would remove, but
        // it still marks someone else's folder. Keeping it stops their files looking like ours.
        let share = r"\\server\profiles\ann".to_string();
        let odd = r"C:\Users\Bob ".to_string();
        let plain = r"D:\People\Eve".to_string();
        let kept = homes_from([share.clone(), odd.clone(), plain.clone()]);
        assert_eq!(kept, vec![share, odd, plain]);
    }

    #[test]
    fn programs_have_their_accounts() {
        let me = of_program(std::process::id());
        assert_eq!(me, Ok(own_sid().unwrap()));
        assert!(of_program(1).is_err());
        let up = residue_core::system::SystemView::is_elevated(&residue_winsys::WindowsView::new());
        let all = programs().unwrap();
        // Windows' own.
        assert!(
            !up || all
                .iter()
                .any(|p| p.session == 0 && p.account == "S-1-5-18")
        );
    }

    use super::*;
    use std::fs;

    #[test]
    fn usual_rights_reach_only_the_persons_own_things() {
        if !rights::is_elevated().unwrap() {
            return;
        }
        let name = format!("ResidueTest-rights-{}", std::process::id());
        let shared = std::path::Path::new(&folder("ProgramFiles").unwrap()).join(&name);
        let own = std::path::Path::new(&folder("LOCALAPPDATA").unwrap()).join(&name);
        // Windows keeps the rights for the thread; `Result` is only what `f` says.
        with_usual_rights(|| {
            let e = fs::create_dir(&shared).unwrap_err();
            assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied);
            fs::create_dir(&own).unwrap();
            fs::write(own.join("a.txt"), b"alpha").unwrap();
            // Looking at something in between, and back again.
            residue_winsys::own_rights(|| {
                fs::create_dir(&shared).unwrap();
                fs::remove_dir(&shared).unwrap();
            });
            assert!(fs::create_dir(&shared).is_err());
            // Not another way to the rights that this thread gave up.
            assert!(with_restore_right(|| ()).is_none());
            Ok(())
        })
        .unwrap();
        fs::create_dir(&shared).unwrap();
        // Something that broke doesn't leave the thread with other rights.
        let broke = std::panic::catch_unwind(|| with_usual_rights::<()>(|| panic!("a test")));
        assert!(broke.is_err());
        fs::remove_dir(&shared).unwrap();
        fs::remove_dir_all(&own).unwrap();
    }
}
