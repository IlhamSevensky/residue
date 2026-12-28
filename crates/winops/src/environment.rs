//! The variables that this program and what it starts have.
//!
//! Windows gives every program the variables of the person, also one that starts as
//! administrator, and any program of the person can change those. Some of them say which
//! DLL to load or where Windows is. So an administrator's Residue starts over with the
//! ones that only administrators can change.

use std::collections::BTreeMap;
use std::ffi::{c_void, OsString};
use std::os::windows::ffi::OsStringExt;

use windows::core::PWSTR;
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, HANDLE};
use windows::Win32::Security::{LookupAccountSidW, PSID, SID_NAME_USE};
use windows::Win32::System::Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock};

use crate::account::{folder, with_own_sid};
use crate::code;

type Variables = BTreeMap<OsString, OsString>;

/// The variables that Windows has for an account, or for everyone.
fn from_windows(whose: Option<HANDLE>) -> windows::core::Result<Variables> {
    let mut block: *mut c_void = std::ptr::null_mut();
    let mut all = Variables::new();
    // SAFETY: Windows allocates the block: texts that each end with a zero, and an empty
    // one at the end. It is freed once, after the last read.
    unsafe {
        CreateEnvironmentBlock(&mut block, whose, false)?;
        let mut at = block.cast::<u16>().cast_const();
        loop {
            let len = (0..).take_while(|i| *at.add(*i) != 0).count();
            if len == 0 {
                break;
            }
            let line = std::slice::from_raw_parts(at, len);
            // Windows' own `=C:` ones begin with the sign.
            if let Some(i) = line.iter().skip(1).position(|c| *c == u16::from(b'=')) {
                all.insert(
                    OsString::from_wide(&line[..=i]),
                    OsString::from_wide(&line[i + 2..]),
                );
            }
            at = at.add(len + 1);
        }
        let _ = DestroyEnvironmentBlock(block);
    }
    Ok(all)
}

/// With this variable any program of the person could say that Windows has to start the next
/// one as an administrator.
const AS_WHAT: &str = "__COMPAT_LAYER";

/// This program's own variables, with `more`.
pub(crate) fn own_with(more: &[(&str, &str)]) -> Vec<u16> {
    let own = std::env::vars_os().filter(|(name, _)| {
        let same = |m: &&(&str, &str)| name.eq_ignore_ascii_case(m.0);
        !more.iter().any(|m| same(&m))
    });
    as_block(own.collect(), more)
}

/// The variables that a program with this token has, with `more`, as Windows takes them.
pub(crate) fn block_for(token: HANDLE, more: &[(&str, &str)]) -> windows::core::Result<Vec<u16>> {
    Ok(as_block(from_windows(Some(token))?, more))
}

fn as_block(mut all: Variables, more: &[(&str, &str)]) -> Vec<u16> {
    all.retain(|name, _| !name.eq_ignore_ascii_case(AS_WHAT));
    for (name, value) in more {
        all.insert(name.into(), value.into());
    }
    let mut block: Vec<u16> = all
        .iter()
        .flat_map(|(k, v)| {
            let mut line = k.clone();
            line.push("=");
            line.push(v);
            crate::wide(line)
        })
        .collect();
    block.push(0);
    block
}

/// The account's name and where it belongs.
fn own_name() -> Option<(OsString, OsString)> {
    with_own_sid(|sid: PSID| {
        let (mut name, mut place) = ([0u16; 512], [0u16; 512]);
        let (mut n, mut p) = (name.len() as u32, place.len() as u32);
        let mut kind = SID_NAME_USE::default();
        // SAFETY: a live SID, and buffers with their sizes.
        let read = unsafe {
            LookupAccountSidW(
                None,
                sid,
                Some(PWSTR(name.as_mut_ptr())),
                &mut n,
                Some(PWSTR(place.as_mut_ptr())),
                &mut p,
                &mut kind,
            )
        };
        if let Err(e) = &read {
            debug_assert_ne!(code(e), ERROR_INSUFFICIENT_BUFFER.0);
        }
        read.ok()?;
        let text = |b: &[u16], n: u32| OsString::from_wide(&b[..n as usize]);
        Some((text(&name, n), text(&place, p)))
    })
    .ok()
    .flatten()
}

/// Gives an administrator's Residue the variables that only administrators can change.
/// Right at the start of `main`: nothing has read one yet, and no other thread is there.
pub fn start_over() {
    if !residue_core::system::SystemView::is_elevated(&residue_winsys::WindowsView::new()) {
        return;
    }
    let Ok(mut all) = from_windows(None) else {
        // Without Windows' answer nothing is better than what anyone can have put there.
        clear(|_| false);
        return;
    };
    let mut set = |name: &str, value: Option<OsString>| {
        all.retain(|k, _| !k.eq_ignore_ascii_case(name));
        if let Some(v) = value {
            all.insert(name.into(), v);
        }
    };
    for name in ["USERPROFILE", "APPDATA", "LOCALAPPDATA"] {
        set(name, folder(name).map(OsString::from));
    }
    let temp = folder("LOCALAPPDATA").map(|l| OsString::from(format!(r"{l}\Temp")));
    set("TEMP", temp.clone());
    set("TMP", temp);
    let home = folder("USERPROFILE").filter(|h| h.as_bytes().get(1) == Some(&b':'));
    set("HOMEDRIVE", home.as_deref().map(|h| h[..2].into()));
    set("HOMEPATH", home.as_deref().map(|h| h[2..].into()));
    let (name, place) = own_name().unzip();
    set("USERNAME", name);
    set("USERDOMAIN", place);
    clear(|name| for_tests(&name.to_string_lossy()));
    for (name, value) in all {
        std::env::set_var(name, value);
    }
}

fn clear(keep: impl Fn(&std::ffi::OsStr) -> bool) {
    for (name, _) in std::env::vars_os() {
        // Windows' own `=C:` ones can't be taken out, and nothing reads them.
        if !keep(&name) && !name.to_string_lossy().starts_with('=') && !name.is_empty() {
            std::env::remove_var(name);
        }
    }
}

/// Tests give a debug build its orders this way.
fn for_tests(name: &str) -> bool {
    cfg!(debug_assertions) && name.to_ascii_uppercase().starts_with("RESIDUE_")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Any program of the person can set it, and an uninstaller would get more rights.
    #[test]
    fn nobody_says_with_a_variable_that_a_program_needs_an_administrator() {
        let mut all = Variables::new();
        all.insert("ORBIT".into(), "1".into());
        all.insert("__Compat_Layer".into(), "RunAsAdmin".into());
        let block = String::from_utf16(&as_block(all, &[("MORE", "2")])).unwrap();
        let mut lines: Vec<&str> = block.split('\0').filter(|l| !l.is_empty()).collect();
        lines.sort();
        assert_eq!(lines, ["MORE=2", "ORBIT=1"]);
    }
}
