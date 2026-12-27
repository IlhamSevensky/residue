//! The entry in Windows' list of services.

use std::path::Path;
use std::time::{Duration, Instant};

use residue_core::channel::Channel;
use residue_quarantine::OpError;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_SERVICE_ALREADY_RUNNING, ERROR_SERVICE_NOT_ACTIVE, HANDLE,
};
use windows::Win32::Security::{LookupAccountNameW, PSID, SID_NAME_USE};
use windows::Win32::Storage::FileSystem::DELETE;
use windows::Win32::System::Services::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::DeleteProfileW;

use crate::account::sid_text;
use crate::svcops::{err, manager, open, Sc};
use crate::{code, from_win, wide, Handle};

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
    // It can write only where its own account is named, not where everyone may.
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
    let s = open(name, SERVICE_STOP | SERVICE_QUERY_STATUS)?;
    let now = status(&s)?;
    if now.dwCurrentState == SERVICE_STOPPED {
        return Ok(false);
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
    if let Ok(p) = &program {
        end(p.0);
    }
    let since = Instant::now();
    while status(&s)?.dwCurrentState != SERVICE_STOPPED {
        if since.elapsed() > PATIENCE {
            return super::refuse("The recorder doesn't stop. Restart Windows, then try again.");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(true)
}

fn end(program: HANDLE) {
    // SAFETY: the handle has the rights to wait and to end it.
    unsafe {
        if WaitForSingleObject(program, PATIENCE.as_millis() as u32).0 != 0 {
            let _ = TerminateProcess(program, 1);
            let _ = WaitForSingleObject(program, 5000);
        }
    }
}

/// Deletes the folder in `C:\Users` that Windows makes for every account that a program
/// has run as, and its line in the registry. Windows lets go of it a moment after the
/// program has ended.
pub fn delete_profile(sid: &str) -> Result<(), OpError> {
    let sid = wide(sid);
    let since = Instant::now();
    loop {
        // SAFETY: a zero-terminated text; the other two may be left out.
        let done = unsafe { DeleteProfileW(PCWSTR(sid.as_ptr()), PCWSTR::null(), PCWSTR::null()) };
        match done {
            Err(e) if code(&e) == ERROR_FILE_NOT_FOUND.0 => return Ok(()),
            Err(e) if since.elapsed() > PATIENCE / 2 => return Err(from_win(e)),
            Err(_) => std::thread::sleep(Duration::from_millis(200)),
            Ok(()) => return Ok(()),
        }
    }
}

pub fn delete(name: &str) -> Result<(), OpError> {
    let s = open(name, DELETE.0)?;
    // SAFETY: the handle has the right to delete.
    unsafe { DeleteService(s.0) }.map_err(err)
}
