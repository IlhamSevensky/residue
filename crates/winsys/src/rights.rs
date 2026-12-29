//! With which rights a thread works. An administrator's Residue can do and see more than the
//! programs of the person, and most of what it looks at can be changed by those.

use std::sync::OnceLock;

use windows::core::{Owned, Result, PWSTR};
use windows::Win32::Foundation::{LocalFree, ERROR_NO_TOKEN, HANDLE, HLOCAL};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::*;
use windows::Win32::System::SystemServices::SE_GROUP_INTEGRITY;
use windows::Win32::System::Threading::*;

/// Whose rights this thread has. It has them again when this is dropped.
pub struct Before(Option<Owned<HANDLE>>);

impl Before {
    /// `None` when Windows doesn't say, so that nothing is changed that can't go back.
    pub fn now() -> Option<Self> {
        let mut token = HANDLE::default();
        // SAFETY: a live out pointer.
        match unsafe { OpenThreadToken(GetCurrentThread(), TOKEN_IMPERSONATE, true, &mut token) } {
            // SAFETY: a live handle of this program, which closes itself from now on.
            Ok(()) => Some(Before(Some(unsafe { Owned::new(token) }))),
            Err(e) if e.code() == ERROR_NO_TOKEN.to_hresult() => Some(Before(None)),
            Err(_) => None,
        }
    }

    /// Whether the thread had other rights than the program.
    pub fn is_borrowed(&self) -> bool {
        self.0.is_some()
    }
}

impl Drop for Before {
    fn drop(&mut self) {
        // SAFETY: a live token, or none for the program's own.
        unsafe { SetThreadToken(None, self.0.as_ref().map(|t| **t)) }
            .expect("the thread gets its rights back");
    }
}

/// Runs `f` with the rights that this account's programs have without a question. An error
/// says that `f` didn't run.
///
/// Everything in the person's own folders can be changed by any program they run, also
/// while Residue works there: a folder can turn into a link to Windows' own folder, or to
/// another person's, between two steps. With these rights Residue can't do or tell anything
/// that such a program couldn't itself.
pub fn with_usual_rights<T>(f: impl FnOnce() -> T) -> Result<T> {
    if !has_more_than_usual()? {
        return Ok(f());
    }
    let unknown = || windows::core::Error::from(windows::Win32::Foundation::E_ACCESSDENIED);
    let _before = Before::now().ok_or_else(unknown)?;
    // SAFETY: a live token that Windows keeps for the thread.
    unsafe { SetThreadToken(None, Some(usual_token()?)) }?;
    Ok(f())
}

/// Runs `f` with this program's own rights where the thread works with fewer: to look at
/// things that those rights don't show, and for a part of Windows (COM) that is loaded into
/// this program. With the rights of the person's programs, Windows would take one that any of
/// them has registered.
pub fn own_rights<T>(f: impl FnOnce() -> T) -> T {
    let before = Before::now();
    if before.as_ref().is_some_and(Before::is_borrowed) {
        // SAFETY: ends what was begun on this thread, until `before` goes.
        let _ = unsafe { RevertToSelf() };
    }
    f()
}

/// This program's own token.
pub fn own_token(rights: TOKEN_ACCESS_MASK) -> Result<Owned<HANDLE>> {
    let mut token = HANDLE::default();
    // SAFETY: a live out pointer; the handle closes itself.
    unsafe {
        OpenProcessToken(GetCurrentProcess(), rights, &mut token)?;
        Ok(Owned::new(token))
    }
}

/// Whether this program is one half of an account that Windows splits in two, the half
/// with an administrator's rights. Where Windows doesn't split it, every program of the
/// account has them. Debug builds take the usual rights there as well, for the tests.
fn has_more_than_usual() -> Result<bool> {
    // It stays the same for as long as a program runs.
    static KNOWN: OnceLock<bool> = OnceLock::new();
    if let Some(more) = KNOWN.get() {
        return Ok(*more);
    }
    let more = is_split()? || (cfg!(debug_assertions) && is_elevated()?);
    Ok(*KNOWN.get_or_init(|| more))
}

/// Whether this program has an administrator's rights, and Windows gives fewer to the programs
/// that this account starts at its desktop. Mostly it splits the account in two at the sign-in.
/// A sign-in over the network or by a service gets all rights without a second half, though the
/// same account's desktop has only the usual ones.
pub fn is_split() -> Result<bool> {
    let mut kind = TOKEN_ELEVATION_TYPE::default();
    ask(TokenElevationType, &mut kind)?;
    if kind == TokenElevationTypeFull {
        return Ok(true);
    }
    Ok(is_elevated()? && has_fewer_at_desktop(&own_sid()?, &|name| policy(name)))
}

/// `sid` is an administrator's, or that of Windows itself.
fn has_fewer_at_desktop(sid: &str, policy: &dyn Fn(&str) -> Option<u32>) -> bool {
    let is_person = sid.starts_with("S-1-5-21-") || sid.starts_with("S-1-12-1-");
    // The account called Administrator, whatever its name is now.
    let is_built_in = sid.starts_with("S-1-5-21-") && sid.ends_with("-500");
    let is_on = |name: &str, usual: u32| policy(name).unwrap_or(usual) != 0;
    is_person && is_on("EnableLUA", 1) && (!is_built_in || is_on("FilterAdministratorToken", 0))
}

/// One of Windows' settings for its question for an administrator.
fn policy(name: &str) -> Option<u32> {
    const POLICY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System";
    let all = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE).open_subkey(POLICY);
    all.ok()?.get_value(name).ok()
}

fn own_sid() -> Result<String> {
    let token = own_token(TOKEN_QUERY)?;
    let mut need = 0u32;
    // SAFETY: the size is asked for first; the identifier points into the live buffer, and the
    // text is copied before Windows gets it back.
    unsafe {
        let _ = GetTokenInformation(*token, TokenUser, None, 0, &mut need);
        let mut user = vec![0u64; (need as usize).div_ceil(8).max(1)];
        let at = Some(user.as_mut_ptr().cast());
        GetTokenInformation(*token, TokenUser, at, need, &mut need)?;
        let mut text = PWSTR::null();
        ConvertSidToStringSidW((*user.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut text)?;
        let out = String::from_utf16_lossy(text.as_wide());
        LocalFree(Some(HLOCAL(text.0.cast())));
        Ok(out)
    }
}

/// Whether this program has an administrator's rights, in whatever way.
pub fn is_elevated() -> Result<bool> {
    let mut elevation = TOKEN_ELEVATION::default();
    ask(TokenElevation, &mut elevation)?;
    Ok(elevation.TokenIsElevated != 0)
}

/// The same, where Windows asks before a program gets them. Without that question every
/// program of an administrator has them.
pub fn was_asked_for() -> bool {
    // The second is how Windows asks an administrator: 0 means not at all.
    let is_on = |name: &str| policy(name).is_none_or(|v| v != 0);
    is_elevated().unwrap_or(true) && is_on("EnableLUA") && is_on("ConsentPromptBehaviorAdmin")
}

/// `T` has to be the structure of `what`.
fn ask<T>(what: TOKEN_INFORMATION_CLASS, out: &mut T) -> Result<()> {
    let token = own_token(TOKEN_QUERY)?;
    let mut len = 0u32;
    let size = size_of::<T>() as u32;
    // SAFETY: a live out pointer of the size that is passed.
    unsafe { GetTokenInformation(*token, what, Some((&raw mut *out).cast()), size, &mut len) }
}

/// This program's token without what makes it an administrator's. It is made once: a scan
/// needs it for every file.
fn usual_token() -> Result<HANDLE> {
    static MADE: OnceLock<usize> = OnceLock::new();
    if let Some(made) = MADE.get() {
        return Ok(HANDLE(*made as *mut _));
    }
    let new = make_usual_token()?;
    let kept = *MADE.get_or_init(|| new.0 as usize);
    if kept == new.0 as usize {
        // It is there for as long as the program.
        std::mem::forget(new);
    }
    Ok(HANDLE(kept as *mut _))
}

fn make_usual_token() -> Result<Owned<HANDLE>> {
    let own = own_token(TOKEN_QUERY | TOKEN_DUPLICATE)?;
    // SAFETY: live out pointers and sizes; every SID outlives the call it is used in.
    unsafe {
        let mut less = HANDLE::default();
        CreateRestrictedToken(*own, LUA_TOKEN, None, None, None, &mut less)?;
        let less = Owned::new(less);
        let mut out = HANDLE::default();
        DuplicateTokenEx(
            *less,
            TOKEN_QUERY | TOKEN_IMPERSONATE | TOKEN_ADJUST_DEFAULT,
            None,
            SecurityImpersonation,
            TokenImpersonation,
            &mut out,
        )?;
        let out = Owned::new(out);
        let mut size = SECURITY_MAX_SID_SIZE;
        let mut medium = [0u64; (SECURITY_MAX_SID_SIZE as usize).div_ceil(8)];
        let sid = PSID(medium.as_mut_ptr().cast());
        CreateWellKnownSid(WinMediumLabelSid, None, Some(sid), &mut size)?;
        let mut label = TOKEN_MANDATORY_LABEL::default();
        label.Label.Sid = sid;
        label.Label.Attributes = SE_GROUP_INTEGRITY as u32;
        SetTokenInformation(
            *out,
            TokenIntegrityLevel,
            (&raw const label).cast(),
            size_of::<TOKEN_MANDATORY_LABEL>() as u32,
        )?;
        // What is made with it belongs to the person, not to the administrators.
        let mut need = 0u32;
        let _ = GetTokenInformation(*out, TokenUser, None, 0, &mut need);
        let mut user = vec![0u64; (need as usize).div_ceil(8).max(1)];
        let at = Some(user.as_mut_ptr().cast());
        GetTokenInformation(*out, TokenUser, at, need, &mut need)?;
        let owner = TOKEN_OWNER {
            Owner: (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid,
        };
        SetTokenInformation(
            *out,
            TokenOwner,
            (&raw const owner).cast(),
            size_of::<TOKEN_OWNER>() as u32,
        )?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_has_fewer_rights_at_the_desktop() {
        let less = |sid: &str, set: &[(&str, u32)]| {
            let policy = |name: &str| set.iter().find(|(n, _)| *n == name).map(|(_, v)| *v);
            has_fewer_at_desktop(sid, &policy)
        };
        let (ann, first) = ("S-1-5-21-1-2-3-1001", "S-1-5-21-1-2-3-500");
        assert!(less(ann, &[]) && less(ann, &[("EnableLUA", 1)]));
        assert!(less("S-1-12-1-1-2-3-4", &[]));
        assert!(!less(ann, &[("EnableLUA", 0)]));
        assert!(!less(first, &[]) && less(first, &[("FilterAdministratorToken", 1)]));
        for service in ["S-1-5-18", "S-1-5-20", "S-1-5-80-1-2-3-4-5"] {
            assert!(!less(service, &[]), "{service}");
        }
        assert!(own_sid().unwrap().starts_with("S-1-5-"));
    }
}
