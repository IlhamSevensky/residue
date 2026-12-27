//! Who may listen to Windows' own reports about programs, files and settings.
//!
//! Windows keeps a list for each of the three. Usually only administrators and Windows
//! itself are on it. The service's account is added, and when the service goes, its line
//! goes too: nobody else's line is touched.

use residue_core::acl::allow_list;
use residue_core::channel::Channel;
use residue_core::{Hive, RegView};
use residue_quarantine::OpError;
use residue_winsys::trace::{own_session, PROVIDERS};
use windows::core::{GUID, PCWSTR};
use windows::Win32::Foundation::{LocalFree, HLOCAL, WIN32_ERROR};
use windows::Win32::Security::Authorization::ConvertStringSidToSidW;
use windows::Win32::Security::{DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID};
use windows::Win32::System::Diagnostics::Etw::*;

use crate::machine::sddl_of;
use crate::{check, from_win, regops, wide};

/// To listen to one of Windows' reports.
const LISTEN: u32 = 0x80;
/// For its own session: ask how it is, change it, start it, and read from it.
const OWN: u32 = 0x1 | 0x2 | 0x20 | 0x80 | 0x200 | 0x400;
const ALL: u32 = 0x12_0fff;

/// Lets the account listen to the three reports, and start the one session of its own.
pub fn allow(account: &str) -> Result<(), OpError> {
    finish()?;
    for p in PROVIDERS {
        let may = |(who, rights): &(String, u32)| who == account && rights & LISTEN != 0;
        // Windows adds a line each time it is asked to.
        if !list(p).is_some_and(|l| l.iter().any(may)) {
            change(p, account, LISTEN, false)?;
        }
    }
    let own = [("SY", ALL), ("BA", ALL), (account, OWN)];
    write_list(own_session(), &own.map(|(who, r)| (who.to_string(), r)))
}

/// Takes that back. Without `account` it is a service that isn't there any more.
pub fn forbid(account: Option<&str>) -> Result<(), OpError> {
    finish()?;
    if let Some(account) = account {
        for p in PROVIDERS {
            let Some(list) = list(p) else { continue };
            let rest: Vec<_> = list.iter().filter(|(w, _)| w != account).cloned().collect();
            if rest.len() < list.len() && !rest.is_empty() {
                // Windows can only empty a list and fill it again. What it has to be is
                // written down before, in case the power goes in between.
                remember(p, &rest)?;
                write_list(p, &rest)?;
                forget(p);
            }
        }
    }
    // SAFETY: a live number. It fails when there is no list, which is as good.
    let _ = unsafe { EventAccessRemove(&GUID::from_u128(own_session())) };
    Ok(())
}

/// The list as it stands. `None` when it says something that can't be written back.
fn list(what: u128) -> Option<Vec<(String, u32)>> {
    let mut buf = vec![0u64; 1024];
    let mut size = (buf.len() * 8) as u32;
    let sd = PSECURITY_DESCRIPTOR(buf.as_mut_ptr().cast());
    // SAFETY: an aligned buffer with its size, read only after success.
    unsafe {
        check(WIN32_ERROR(EventAccessQuery(
            &GUID::from_u128(what),
            Some(sd),
            &mut size,
        )))
        .ok()?;
        allow_list(&sddl_of(sd, DACL_SECURITY_INFORMATION).ok()?)
    }
}

fn write_list(what: u128, list: &[(String, u32)]) -> Result<(), OpError> {
    for (i, (who, rights)) in list.iter().enumerate() {
        change(what, who, *rights, i == 0)?;
    }
    Ok(())
}

/// Adds a line to a list, or puts it in place of the whole list.
fn change(what: u128, who: &str, rights: u32, alone: bool) -> Result<(), OpError> {
    let w = wide(who);
    let mut sid = PSID::default();
    let how = if alone {
        EventSecuritySetDACL
    } else {
        EventSecurityAddDACL
    };
    // SAFETY: a zero-terminated text; the SID is Windows' own copy and freed once.
    unsafe {
        ConvertStringSidToSidW(PCWSTR(w.as_ptr()), &mut sid).map_err(from_win)?;
        let e = EventAccessControl(&GUID::from_u128(what), how.0 as u32, sid, rights, 1);
        LocalFree(Some(HLOCAL(sid.0)));
        check(WIN32_ERROR(e))
    }
}

fn key() -> String {
    format!(r"SOFTWARE\{}\Lists", Channel::current().data_dir_name())
}

fn remember(what: u128, list: &[(String, u32)]) -> Result<(), OpError> {
    let text: String = list
        .iter()
        .map(|(who, rights)| format!("(A;;{rights:#x};;;{who})"))
        .collect();
    let key = key();
    regops::write_text(&key, &format!("{what:032x}"), &format!("D:{text}"))?;
    regops::flush(Hive::LocalMachine, RegView::Native64, &key)
}

fn forget(what: u128) {
    let (hive, view, key) = (Hive::LocalMachine, RegView::Native64, key());
    let name = format!("{what:032x}");
    if let Ok(v) = regops::read_value(hive, view, &key, &name) {
        let _ = regops::remove_value(hive, view, &key, &name, &v);
    }
}

/// Finishes what a power cut interrupted.
fn finish() -> Result<(), OpError> {
    for p in PROVIDERS {
        let Ok(text) = regops::read_text(&key(), &format!("{p:032x}")) else {
            continue;
        };
        if let Some(list) = allow_list(&text) {
            write_list(p, &list)?;
        }
        forget(p);
    }
    Ok(())
}
