//! Whose account this program runs in, and Windows' own folders.

use residue_quarantine::OpError;
use windows::core::{GUID, PWSTR};
use windows::Win32::Foundation::{
    GetLastError, LocalFree, ERROR_NOT_ALL_ASSIGNED, ERROR_NO_TOKEN, HLOCAL,
};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::SystemServices::SE_GROUP_INTEGRITY;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};

use crate::{code, from_win, Handle};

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

/// Whose rights this thread has. It has them again when this is dropped.
struct Before(Option<Handle>);

impl Before {
    /// `None` when Windows doesn't say, so that nothing is changed that can't go back.
    fn now() -> Option<Self> {
        let mut token = Default::default();
        // SAFETY: a live out pointer; the handle closes itself.
        match unsafe { OpenThreadToken(GetCurrentThread(), TOKEN_IMPERSONATE, true, &mut token) } {
            Ok(()) => Some(Before(Some(Handle(token)))),
            Err(e) if code(&e) == ERROR_NO_TOKEN.0 => Some(Before(None)),
            Err(_) => None,
        }
    }
}

impl Drop for Before {
    fn drop(&mut self) {
        // SAFETY: a live token, or none for the program's own.
        unsafe { SetThreadToken(None, self.0.as_ref().map(|t| t.0)) }
            .expect("the thread gets its own rights back");
    }
}

/// Runs `f` while this thread, and only it, may give things back to any owner: a
/// right administrators have, but that is off until it is asked for. `None`, without
/// running `f`, when this program doesn't have it.
pub(crate) fn with_restore_right<T>(f: impl FnOnce() -> T) -> Option<T> {
    let _before = Before::now()?;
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

/// Runs `f` with the rights that this account's programs have without a question.
///
/// Everything in the person's own folders can be changed by any program they run, also
/// while Residue works there: a folder can turn into a link to Windows' own folder
/// between two steps. With these rights Residue can't do anything there that such a
/// program couldn't do itself.
pub fn with_usual_rights<T>(f: impl FnOnce() -> Result<T, OpError>) -> Result<T, OpError> {
    if !has_more_than_usual()? {
        return f();
    }
    let no = || OpError::Io("Windows did not say which rights Residue has.".into());
    let _before = Before::now().ok_or_else(no)?;
    let token = usual_token().map_err(from_win)?;
    // SAFETY: a live token that Windows keeps for the thread.
    unsafe { SetThreadToken(None, Some(token.0)) }.map_err(from_win)?;
    f()
}

/// Runs `f` with this program's own rights, inside [`with_usual_rights`]: only to look at
/// things that those rights don't show.
pub fn with_own_rights<T>(f: impl FnOnce() -> T) -> T {
    let before = Before::now();
    if before.as_ref().is_some_and(|b| b.0.is_some()) {
        // SAFETY: ends what `with_usual_rights` began on this thread.
        let _ = unsafe { RevertToSelf() };
    }
    f()
}

fn own_token(rights: TOKEN_ACCESS_MASK) -> windows::core::Result<Handle> {
    let mut token = Default::default();
    // SAFETY: a live out pointer; the handle closes itself.
    unsafe { OpenProcessToken(GetCurrentProcess(), rights, &mut token) }?;
    Ok(Handle(token))
}

/// Whether this program is one half of an account that Windows splits in two, the half
/// with an administrator's rights. Where Windows doesn't split it, every program of the
/// account has them. Debug builds take the usual rights there as well, for the tests.
fn has_more_than_usual() -> Result<bool, OpError> {
    let (mut kind, mut up) = (TOKEN_ELEVATION_TYPE::default(), TOKEN_ELEVATION::default());
    let mut len = 0u32;
    // SAFETY: live out pointers of the sizes that are passed.
    unsafe {
        let token = own_token(TOKEN_QUERY).map_err(from_win)?;
        GetTokenInformation(
            token.0,
            TokenElevationType,
            Some((&raw mut kind).cast()),
            size_of::<TOKEN_ELEVATION_TYPE>() as u32,
            &mut len,
        )
        .map_err(from_win)?;
        GetTokenInformation(
            token.0,
            TokenElevation,
            Some((&raw mut up).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        )
        .map_err(from_win)?;
    }
    let for_test = cfg!(debug_assertions) && up.TokenIsElevated != 0;
    Ok(kind == TokenElevationTypeFull || for_test)
}

/// This program's token without what makes it an administrator's.
fn usual_token() -> windows::core::Result<Handle> {
    let own = own_token(TOKEN_QUERY | TOKEN_DUPLICATE)?;
    // SAFETY: live out pointers and sizes; every SID outlives the call it is used in.
    unsafe {
        let mut less = Default::default();
        CreateRestrictedToken(own.0, LUA_TOKEN, None, None, None, &mut less)?;
        let less = Handle(less);
        let mut out = Default::default();
        DuplicateTokenEx(
            less.0,
            TOKEN_QUERY | TOKEN_IMPERSONATE | TOKEN_ADJUST_DEFAULT,
            None,
            SecurityImpersonation,
            TokenImpersonation,
            &mut out,
        )?;
        let out = Handle(out);
        let mut size = SECURITY_MAX_SID_SIZE;
        let mut medium = [0u64; (SECURITY_MAX_SID_SIZE as usize).div_ceil(8)];
        let sid = PSID(medium.as_mut_ptr().cast());
        CreateWellKnownSid(WinMediumLabelSid, None, Some(sid), &mut size)?;
        let mut label = TOKEN_MANDATORY_LABEL::default();
        label.Label.Sid = sid;
        label.Label.Attributes = SE_GROUP_INTEGRITY as u32;
        SetTokenInformation(
            out.0,
            TokenIntegrityLevel,
            (&raw const label).cast(),
            size_of::<TOKEN_MANDATORY_LABEL>() as u32,
        )?;
        // What is made with it belongs to the person, not to the administrators.
        let mut need = 0u32;
        let _ = GetTokenInformation(out.0, TokenUser, None, 0, &mut need);
        let mut user = vec![0u64; (need as usize).div_ceil(8).max(1)];
        GetTokenInformation(
            out.0,
            TokenUser,
            Some(user.as_mut_ptr().cast()),
            need,
            &mut need,
        )?;
        let owner = TOKEN_OWNER {
            Owner: (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid,
        };
        SetTokenInformation(
            out.0,
            TokenOwner,
            (&raw const owner).cast(),
            size_of::<TOKEN_OWNER>() as u32,
        )?;
        Ok(out)
    }
}

/// Whether this program runs in the account of the person at the desktop. With
/// "Run as administrator" and another account's password it does not, and then
/// `HKCU` and AppData are not theirs. True when there is no desktop to compare to.
pub fn is_desktop_user() -> bool {
    // SAFETY: plain queries with live out pointers.
    let desktop = unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(GetShellWindow(), Some(&mut pid));
        if pid == 0 {
            return true;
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
pub fn folder(name: &str) -> Option<String> {
    let id: &GUID = match name.to_ascii_uppercase().as_str() {
        "SYSTEMROOT" | "WINDIR" => &FOLDERID_Windows,
        "PROGRAMFILES" | "PROGRAMW6432" => &FOLDERID_ProgramFiles,
        "PROGRAMFILES(X86)" => &FOLDERID_ProgramFilesX86,
        "COMMONPROGRAMFILES" | "COMMONPROGRAMW6432" => &FOLDERID_ProgramFilesCommon,
        "COMMONPROGRAMFILES(X86)" => &FOLDERID_ProgramFilesCommonX86,
        "PROGRAMDATA" | "ALLUSERSPROFILE" => &FOLDERID_ProgramData,
        "PUBLIC" => &FOLDERID_Public,
        "USERPROFILE" => &FOLDERID_Profile,
        "APPDATA" => &FOLDERID_RoamingAppData,
        "LOCALAPPDATA" => &FOLDERID_LocalAppData,
        "LOCALLOW" => &FOLDERID_LocalAppDataLow,
        "PROGRAMS" => &FOLDERID_Programs,
        "COMMONPROGRAMS" => &FOLDERID_CommonPrograms,
        "STARTUP" => &FOLDERID_Startup,
        "COMMONSTARTUP" => &FOLDERID_CommonStartup,
        "DESKTOP" => &FOLDERID_Desktop,
        "PUBLICDESKTOP" => &FOLDERID_PublicDesktop,
        "DOCUMENTS" => &FOLDERID_Documents,
        "SAVEDGAMES" => &FOLDERID_SavedGames,
        _ => return None,
    };
    // SAFETY: Windows allocates the text; it is freed once.
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None).ok()?;
        let s = String::from_utf16_lossy(p.as_wide());
        CoTaskMemFree(Some(p.0.cast()));
        (!s.is_empty()).then_some(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn usual_rights_reach_only_the_persons_own_things() {
        if !has_more_than_usual().unwrap() {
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
            with_own_rights(|| {
                fs::create_dir(&shared).unwrap();
                fs::remove_dir(&shared).unwrap();
            });
            assert!(fs::create_dir(&shared).is_err());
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
