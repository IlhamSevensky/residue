//! Whose account this program runs in, and Windows' own folders.

use residue_quarantine::OpError;
use windows::core::{GUID, PWSTR};
use windows::Win32::Foundation::{GetLastError, LocalFree, ERROR_NOT_ALL_ASSIGNED, HLOCAL};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::{
    AdjustTokenPrivileges, EqualSid, GetTokenInformation, ImpersonateSelf, LookupPrivilegeValueW,
    RevertToSelf, SecurityImpersonation, TokenGroups, TokenUser, PSID, SE_PRIVILEGE_ENABLED,
    SE_RESTORE_NAME, SID_AND_ATTRIBUTES, TOKEN_ADJUST_PRIVILEGES, TOKEN_GROUPS,
    TOKEN_INFORMATION_CLASS, TOKEN_PRIVILEGES, TOKEN_QUERY, TOKEN_USER,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};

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
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut text).map_err(from_win)?;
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

/// Runs `f` while this thread, and only it, may give things back to any owner: a
/// right administrators have, but that is off until it is asked for. `None`, without
/// running `f`, when this program doesn't have it.
pub(crate) fn with_restore_right<T>(f: impl FnOnce() -> T) -> Option<T> {
    struct Back;
    impl Drop for Back {
        fn drop(&mut self) {
            // SAFETY: ends what `ImpersonateSelf` began on this thread.
            unsafe { RevertToSelf() }.expect("the thread keeps its own rights");
        }
    }
    // SAFETY: the token is this thread's own copy; every pointer is to a live local.
    unsafe {
        ImpersonateSelf(SecurityImpersonation).ok()?;
        let _back = Back;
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
