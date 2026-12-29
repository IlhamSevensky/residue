//! The entry in Windows' list of services.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use residue_core::channel::Channel;
use residue_core::paths::{expand_env, normalize};
use residue_core::{Hive, RegView};
use residue_quarantine::{KeySnapshot, OpError};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_SERVICE_ALREADY_RUNNING, ERROR_SERVICE_NOT_ACTIVE, HANDLE};
use windows::Win32::Security::{LookupAccountNameW, PSID, SID_NAME_USE};
use windows::Win32::Storage::FileSystem::DELETE;
use windows::Win32::System::Services::*;
use windows::Win32::System::Threading::*;

use crate::account::{folder, sid_text, PROFILES};
use crate::svcops::{err, manager, open, Sc};
use crate::{code, from_wide, from_win, fsops, regops, wide, Handle};

/// How long it may take to write down what it has. After that it is ended.
const PATIENCE: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Off,
    On { runs: bool },
}

fn status(s: &Sc) -> Result<SERVICE_STATUS_PROCESS, OpError> {
    let mut status = SERVICE_STATUS_PROCESS::default();
    let mut need = 0;
    let size = size_of::<SERVICE_STATUS_PROCESS>();
    // SAFETY: the buffer is the structure that this level asks for.
    unsafe {
        let buf = std::slice::from_raw_parts_mut((&raw mut status).cast::<u8>(), size);
        QueryServiceStatusEx(s.0, SC_STATUS_PROCESS_INFO, Some(buf), &mut need).map_err(err)?;
    }
    Ok(status)
}

pub fn state(name: &str) -> State {
    let Ok(s) = open(name, SERVICE_QUERY_STATUS) else {
        return State::Off;
    };
    let runs = status(&s).is_ok_and(|s| s.dwCurrentState == SERVICE_RUNNING);
    State::On { runs }
}

/// Puts the service in the list, or renews its line there. It starts with Windows, as an
/// account that Windows makes for it, without any right that not everybody has.
pub fn set_up(name: &str, program: &Path) -> Result<(), OpError> {
    let app = Channel::current().app_name();
    let scm = manager(SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE)?;
    let [id, title, image, account] = [
        name.to_string(),
        format!("{app} recorder"),
        format!("\"{}\"", program.display()),
        format!(r"NT SERVICE\{name}"),
    ]
    .map(wide);
    // Windows wants the right to start it for settings that start it again.
    let rights = SERVICE_CHANGE_CONFIG | SERVICE_START;
    // SAFETY: every string is zero-terminated and outlives the call.
    let made = unsafe {
        CreateServiceW(
            scm.0,
            PCWSTR(id.as_ptr()),
            PCWSTR(title.as_ptr()),
            rights,
            SERVICE_WIN32_OWN_PROCESS,
            SERVICE_AUTO_START,
            SERVICE_ERROR_NORMAL,
            PCWSTR(image.as_ptr()),
            PCWSTR::null(),
            None,
            PCWSTR::null(),
            PCWSTR(account.as_ptr()),
            PCWSTR::null(),
        )
    }
    .map(Sc)
    .map_err(err);
    let s = match made {
        Err(OpError::Exists) => {
            let s = open(name, rights)?;
            // SAFETY: as above.
            unsafe {
                ChangeServiceConfigW(
                    s.0,
                    SERVICE_WIN32_OWN_PROCESS,
                    SERVICE_AUTO_START,
                    SERVICE_ERROR_NORMAL,
                    PCWSTR(image.as_ptr()),
                    PCWSTR::null(),
                    None,
                    PCWSTR::null(),
                    PCWSTR(account.as_ptr()),
                    PCWSTR::null(),
                    PCWSTR(title.as_ptr()),
                )
            }
            .map_err(err)?;
            s
        }
        other => other?,
    };
    let mut about = wide(
        "Writes down what setups add, so that Residue can remove apps completely later. It removes nothing and never uses the internet.",
    );
    let about = SERVICE_DESCRIPTIONW {
        lpDescription: PWSTR(about.as_mut_ptr()),
    };
    // It can write only where its own account is named, or where every program may.
    const SERVICE_SID_TYPE_RESTRICTED: u32 = 3;
    let own = SERVICE_SID_INFO {
        dwServiceSidType: SERVICE_SID_TYPE_RESTRICTED,
    };
    // The one that nobody can do without: to pass through folders.
    let mut rights: Vec<u16> = wide("SeChangeNotifyPrivilege");
    rights.push(0);
    let rights = SERVICE_REQUIRED_PRIVILEGES_INFOW {
        pmszRequiredPrivileges: PWSTR(rights.as_mut_ptr()),
    };
    let after = |kind, seconds: u32| SC_ACTION {
        Type: kind,
        Delay: seconds * 1000,
    };
    // Twice a day it may fail; then it stays off, and Residue says so.
    let mut then = [
        after(SC_ACTION_RESTART, 1),
        after(SC_ACTION_RESTART, 60),
        after(SC_ACTION_NONE, 0),
    ];
    let failing = SERVICE_FAILURE_ACTIONSW {
        dwResetPeriod: 24 * 3600,
        cActions: then.len() as u32,
        lpsaActions: then.as_mut_ptr(),
        ..Default::default()
    };
    let also_errors = SERVICE_FAILURE_ACTIONS_FLAG {
        fFailureActionsOnNonCrashFailures: true.into(),
    };
    let settings: [(SERVICE_CONFIG, *const core::ffi::c_void); 5] = [
        (SERVICE_CONFIG_DESCRIPTION, (&raw const about).cast()),
        (SERVICE_CONFIG_SERVICE_SID_INFO, (&raw const own).cast()),
        (
            SERVICE_CONFIG_REQUIRED_PRIVILEGES_INFO,
            (&raw const rights).cast(),
        ),
        (SERVICE_CONFIG_FAILURE_ACTIONS, (&raw const failing).cast()),
        (
            SERVICE_CONFIG_FAILURE_ACTIONS_FLAG,
            (&raw const also_errors).cast(),
        ),
    ];
    for (level, info) in settings {
        // SAFETY: each structure matches its level, and all of them live until here.
        unsafe { ChangeServiceConfig2W(s.0, level, Some(info)) }.map_err(err)?;
    }
    Ok(())
}

/// The SID of the service's own account.
pub fn account_sid(name: &str) -> Result<String, OpError> {
    let account = wide(format!(r"NT SERVICE\{name}"));
    let (mut sid, mut domain) = ([0u64; 16], [0u16; 256]);
    let (mut size, mut length) = (size_of_val(&sid) as u32, domain.len() as u32);
    let mut kind = SID_NAME_USE::default();
    // SAFETY: a zero-terminated name, and live buffers with their sizes.
    unsafe {
        let sid = PSID(sid.as_mut_ptr().cast());
        LookupAccountNameW(
            PCWSTR::null(),
            PCWSTR(account.as_ptr()),
            Some(sid),
            &mut size,
            Some(PWSTR(domain.as_mut_ptr())),
            &mut length,
            &mut kind,
        )
        .map_err(from_win)?;
        sid_text(sid)
    }
}

pub fn start(name: &str) -> Result<(), OpError> {
    let s = open(name, SERVICE_START | SERVICE_QUERY_STATUS)?;
    // SAFETY: a live handle, and no arguments.
    match unsafe { StartServiceW(s.0, None) } {
        Err(e) if code(&e) != ERROR_SERVICE_ALREADY_RUNNING.0 => return Err(err(e)),
        _ => {}
    }
    let since = Instant::now();
    while status(&s)?.dwCurrentState == SERVICE_START_PENDING && since.elapsed() < PATIENCE {
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

/// Stops it and waits until its program has ended, so that the file is free.
pub fn stop(name: &str) -> Result<bool, OpError> {
    let (ran, by_force) = stop_once(name)?;
    if by_force {
        // Windows starts a service again that ended this way, a second later.
        std::thread::sleep(Duration::from_secs(2));
        stop_once(name)?;
    }
    Ok(ran)
}

/// Whether it ran, and whether its program had to be ended.
fn stop_once(name: &str) -> Result<(bool, bool), OpError> {
    let s = open(name, SERVICE_STOP | SERVICE_QUERY_STATUS)?;
    let now = status(&s)?;
    if now.dwCurrentState == SERVICE_STOPPED {
        return Ok((false, false));
    }
    // SAFETY: the number is of a running process; the handle closes itself.
    let program = unsafe {
        let access = PROCESS_SYNCHRONIZE | PROCESS_TERMINATE;
        OpenProcess(access, false, now.dwProcessId).map(Handle)
    };
    let mut said = SERVICE_STATUS::default();
    // SAFETY: a live handle and out pointer.
    match unsafe { ControlService(s.0, SERVICE_CONTROL_STOP, &mut said) } {
        Err(e) if code(&e) != ERROR_SERVICE_NOT_ACTIVE.0 => return Err(err(e)),
        _ => {}
    }
    let by_force = program.is_ok_and(|p| end(p.0));
    let since = Instant::now();
    while status(&s)?.dwCurrentState != SERVICE_STOPPED {
        if since.elapsed() > PATIENCE {
            return super::refuse("The recorder doesn't stop. Restart Windows, then try again.");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok((true, by_force))
}

/// Waits until it has ended. One that takes too long is ended, and that is the answer.
fn end(program: HANDLE) -> bool {
    // SAFETY: the handle has the rights to wait and to end it.
    unsafe {
        let too_long = WaitForSingleObject(program, PATIENCE.as_millis() as u32).0 != 0;
        if too_long {
            let _ = TerminateProcess(program, 1);
            let _ = WaitForSingleObject(program, 5000);
        }
        too_long
    }
}

/// The program that the service starts.
pub fn program(name: &str) -> Option<PathBuf> {
    let s = open(name, SERVICE_QUERY_CONFIG).ok()?;
    // Windows never needs more. The buffer is of words, as the structure wants it.
    let mut buf = vec![0u64; 1024];
    let mut need = 0;
    let config = buf.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>();
    // SAFETY: a live handle and a buffer with its size; the text in it ends with a zero.
    let image = unsafe {
        QueryServiceConfigW(s.0, Some(config), size_of_val(&buf[..]) as u32, &mut need).ok()?;
        (*config).lpBinaryPathName.to_string().ok()?
    };
    Some(PathBuf::from(image.trim_matches('"')))
}

/// The folder that Windows makes for the service's account, as for every account that a
/// program has run as.
fn profile(name: &str) -> Option<PathBuf> {
    let windows = folder("SYSTEMROOT")?;
    Some(Path::new(&windows).join("ServiceProfiles").join(name))
}

/// Whether that folder is still there.
pub fn has_profile(name: &str) -> bool {
    profile(name).is_some_and(|p| p.exists())
}

/// The lines about that folder in Windows' list, by their names there.
fn profile_lines(dir: &Path) -> Vec<String> {
    let mine = normalize(&dir.to_string_lossy());
    let list = regops::snapshot(Hive::LocalMachine, RegView::Native64, PROFILES);
    let is_mine = |k: &KeySnapshot| {
        // Only accounts of services begin like that.
        let path = k.values.iter().find(|v| v.name == "ProfileImagePath");
        let path = path.map(|v| expand_env(&from_wide(&words(&v.data)), &folder));
        k.name.starts_with("S-1-5-80-") && path.is_some_and(|p| normalize(&p) == mine)
    };
    let all = list.map(|l| l.keys).unwrap_or_default();
    all.into_iter().filter(is_mine).map(|k| k.name).collect()
}

/// Removes that folder and its line in Windows' list. The service has to be gone.
///
/// Windows has a call for this, but not for the accounts of services, and it keeps such an
/// account's settings open until it restarts. So the few files of those go with the next
/// start. When the service comes back before that, Windows makes the folder anew then.
pub fn delete_profile(name: &str, account: Option<&str>) -> Result<(), OpError> {
    let dir = profile(name).ok_or(OpError::Missing)?;
    let lines = profile_lines(&dir);
    // The lines are named after the account.
    let accounts = lines.iter().map(String::as_str).chain(account);
    for account in accounts {
        end_programs_of(account)?;
    }
    for line in lines {
        let (hive, view) = (Hive::LocalMachine, RegView::Native64);
        let path = format!(r"{PROFILES}\{line}");
        let now = regops::snapshot(hive, view, &path)?;
        regops::remove_key(hive, view, &path, &now)?;
    }
    fsops::clear_out(&dir)
        .iter()
        .for_each(|p| fsops::delete_at_restart(p));
    Ok(())
}

/// The same for what an older Residue left. Without a line, Windows has been told already.
pub fn sweep_profile(name: &str) {
    let Some(dir) = profile(name).filter(|d| d.exists()) else {
        return;
    };
    if profile_lines(&dir).is_empty() {
        fsops::clear_out(&dir);
    } else {
        let _ = delete_profile(name, None);
    }
}

/// Ends every program that runs as this account: the service is gone, so nothing of it has
/// a reason to run. An error means that some still do.
fn end_programs_of(account: &str) -> Result<(), OpError> {
    for _ in 0..20 {
        let all = programs_of(account)?;
        if all.is_empty() {
            return Ok(());
        }
        for pid in all {
            // SAFETY: the handle closes itself, and is only used to end the program.
            unsafe {
                if let Ok(p) = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, pid) {
                    let p = Handle(p);
                    let _ = TerminateProcess(p.0, 1);
                    let _ = WaitForSingleObject(p.0, 1000);
                }
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    super::refuse("A program of the recorder doesn't end. Restart Windows, then try again.")
}

/// The numbers of the programs that run as this account, of all sessions.
fn programs_of(account: &str) -> Result<Vec<u32>, OpError> {
    let all = crate::account::programs()?.into_iter();
    let theirs = all.filter(|p| p.account.eq_ignore_ascii_case(account));
    Ok(theirs.map(|p| p.pid).collect())
}

fn words(bytes: &[u8]) -> Vec<u16> {
    let (pairs, _) = bytes.as_chunks::<2>();
    pairs.iter().map(|b| u16::from_le_bytes(*b)).collect()
}

pub fn delete(name: &str) -> Result<(), OpError> {
    let s = open(name, DELETE.0)?;
    // SAFETY: the handle has the right to delete.
    unsafe { DeleteService(s.0) }.map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_of_an_account_are_found_and_ended() {
        let mine = crate::account::own_sid().unwrap();
        assert!(programs_of(&mine).unwrap().contains(&std::process::id()));
        let nobody = "S-1-5-80-1-2-3-4-5";
        assert!(programs_of(nobody).unwrap().is_empty());
        assert_eq!(end_programs_of(nobody), Ok(()));
    }
}
