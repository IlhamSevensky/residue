//! With whose rights things are started. Residue usually runs as administrator, but
//! the programs, folders and web pages it opens for someone shouldn't: they get the
//! rights that a double-click on the desktop gives.

use std::os::windows::process::CommandExt;
use std::path::Path;

use residue_core::system::SystemView;
use residue_quarantine::OpError;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Security::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};

use crate::account::{folder, own_sid, sid_of};
use crate::{from_win, setup, wide, Handle};

/// Whether this program runs with a part of its account's rights and Windows can give
/// it all of them after a question: the account is itself an administrator. False in
/// an ordinary account, where Windows would ask for another account's password, and
/// when this program already runs as administrator.
pub fn can_ask() -> bool {
    let mut kind = TOKEN_ELEVATION_TYPE::default();
    let mut len = 0u32;
    // SAFETY: a query on our own process with a live out pointer of the right size.
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let token = Handle(token);
        GetTokenInformation(
            token.0,
            TokenElevationType,
            Some((&raw mut kind).cast()),
            size_of::<TOKEN_ELEVATION_TYPE>() as u32,
            &mut len,
        )
        .is_ok()
            && kind == TokenElevationTypeLimited
    }
}

/// The rights of the desktop, when they are less than ours and of the same account.
/// `None` when there is nothing to step down to: Residue has no more rights itself, or
/// User Account Control is off and the desktop is an administrator's too.
fn desktop_rights() -> Option<Handle> {
    if !residue_winsys::WindowsView::new().is_elevated() {
        return None;
    }
    // SAFETY: plain queries with live out pointers; every handle closes itself.
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(GetShellWindow(), Some(&mut pid));
        if pid == 0 {
            return None;
        }
        let shell = Handle(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?);
        if sid_of(shell.0).ok()? != own_sid().ok()? {
            return None;
        }
        let mut token = HANDLE::default();
        OpenProcessToken(shell.0, TOKEN_QUERY | TOKEN_DUPLICATE, &mut token).ok()?;
        let token = Handle(token);
        let mut elevation = TOKEN_ELEVATION::default();
        let mut len = 0u32;
        GetTokenInformation(
            token.0,
            TokenElevation,
            Some((&raw mut elevation).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        )
        .ok()?;
        if elevation.TokenIsElevated != 0 {
            return None;
        }
        let mut own = HANDLE::default();
        DuplicateTokenEx(
            token.0,
            TOKEN_QUERY
                | TOKEN_DUPLICATE
                | TOKEN_ASSIGN_PRIMARY
                | TOKEN_ADJUST_DEFAULT
                | TOKEN_ADJUST_SESSIONID,
            None,
            SecurityImpersonation,
            TokenPrimary,
            &mut own,
        )
        .ok()?;
        Some(Handle(own))
    }
}

/// Starts a program with the desktop's rights, not running yet. `None` when there are
/// none to step down to; then the caller starts it itself.
pub(crate) fn suspended(
    program: &str,
    line: &str,
) -> Option<windows::core::Result<PROCESS_INFORMATION>> {
    let token = desktop_rights()?;
    let (exe, mut line) = (wide(program), wide(line));
    let cwd = wide(folder("SystemRoot").unwrap_or_else(|| r"C:\".into()));
    let setup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    let mut info = PROCESS_INFORMATION::default();
    // SAFETY: every string is zero-terminated and outlives the call, and `line` is
    // writable.
    let made = unsafe {
        CreateProcessWithTokenW(
            token.0,
            LOGON_WITH_PROFILE,
            PCWSTR(exe.as_ptr()),
            Some(PWSTR(line.as_mut_ptr())),
            CREATE_SUSPENDED,
            None,
            PCWSTR(cwd.as_ptr()),
            &setup,
            &mut info,
        )
    };
    Some(made.map(|()| info))
}

/// Opens a folder, a web page or a launcher's address the way the desktop would.
pub fn open(what: &str) -> Result<(), OpError> {
    if what.contains('"') || what.chars().any(char::is_control) {
        return Err(OpError::Refused("Not something that can be opened.".into()));
    }
    let windows = folder("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let explorer = format!(r"{windows}\explorer.exe");
    match suspended(&explorer, &format!("\"{explorer}\" \"{what}\"")) {
        Some(made) => {
            let info = made.map_err(from_win)?;
            let (_process, thread) = (Handle(info.hProcess), Handle(info.hThread));
            // SAFETY: a live handle of a thread that waits.
            unsafe { ResumeThread(thread.0) };
            Ok(())
        }
        None => crate::launch::shell("open", what, "").map(|_| ()),
    }
}

/// Marks a Residue that only opens one file for the Residue that started it.
pub const OPEN_ARG: &str = "--open-with-normal-rights";

/// Opens a setup file as a double-click would, with Windows' own warnings and its
/// administrator question, whatever rights Residue has itself.
pub fn open_setup(file: &Path, args: Option<&str>) -> Result<setup::Program, OpError> {
    let me = std::env::current_exe().map_err(crate::fsops::io)?;
    let me = me.to_string_lossy();
    let quoted = |s: &str| !s.contains('"');
    let path = file.to_string_lossy();
    if !quoted(&path) {
        return Err(OpError::Refused("Not a normal path on a drive.".into()));
    }
    // What the person typed can hold anything, so it goes over as plain numbers.
    let args_hex = residue_core::release::hex(args.unwrap_or_default().as_bytes());
    let line = format!("\"{me}\" {OPEN_ARG} \"{path}\" x{args_hex}");
    let Some(made) = suspended(&me, &line) else {
        return setup::open(file, args);
    };
    let info = made.map_err(from_win)?;
    let (process, thread) = (Handle(info.hProcess), Handle(info.hThread));
    let mut exit = 0u32;
    // SAFETY: live handles and a live out pointer. It ends when the setup has started
    // or the person said no.
    unsafe {
        ResumeThread(thread.0);
        WaitForSingleObject(process.0, INFINITE);
        GetExitCodeProcess(process.0, &mut exit).map_err(from_win)?;
    }
    match exit {
        REFUSED => Err(OpError::Refused("The setup wasn't started.".into())),
        FAILED => Err(OpError::Io("Windows couldn't start this setup.".into())),
        pid => Ok(setup::Program::of(pid)),
    }
}

/// Process numbers are multiples of four, so these are none.
const REFUSED: u32 = 0xFFFF_FFF1;
const FAILED: u32 = 0xFFFF_FFF2;

/// Does what [`open_setup`] started this program for. Call it first in `main` and end
/// the program with the returned code.
pub fn run_if_opening() -> Option<i32> {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let [flag, file, args] = args.as_slice() else {
        return None;
    };
    if flag != OPEN_ARG {
        return None;
    }
    let args: Option<Vec<u8>> = args.to_str().and_then(|a| a.strip_prefix('x')).map(|a| {
        (0..a.len())
            .step_by(2)
            .filter_map(|i| u8::from_str_radix(a.get(i..i + 2)?, 16).ok())
            .collect()
    });
    let args = args.and_then(|a| String::from_utf8(a).ok());
    let code = match setup::open(Path::new(file), args.as_deref().filter(|a| !a.is_empty())) {
        Ok(p) => p.pid,
        Err(OpError::Refused(_)) => REFUSED,
        Err(_) => FAILED,
    };
    Some(code as i32)
}

/// Starts Residue again as administrator; Windows asks first. `Ok(false)` when the
/// person says no. `args` is the whole command line after the program.
pub fn restart_as_admin(args: &str) -> Result<bool, OpError> {
    let me = std::env::current_exe().map_err(crate::fsops::io)?;
    // Nobody can put another program in its place while Windows asks.
    let _held = crate::own::Held::open(&me)?;
    Ok(crate::launch::shell("runas", &me.to_string_lossy(), args)?.is_some())
}

/// Starts a program with the desktop's rights when this one has more.
pub fn open_program(exe: &Path) -> Result<(), OpError> {
    let path = exe.to_string_lossy();
    match suspended(&path, &format!("\"{path}\"")) {
        Some(made) => {
            let info = made.map_err(from_win)?;
            let (_process, thread) = (Handle(info.hProcess), Handle(info.hThread));
            // SAFETY: a live handle of a thread that waits.
            unsafe { ResumeThread(thread.0) };
            Ok(())
        }
        None => start_again(exe, ""),
    }
}

/// Starts a program with the same rights as this one.
pub fn start_again(exe: &Path, args: &str) -> Result<(), OpError> {
    std::process::Command::new(exe)
        .raw_arg(args)
        .spawn()
        .map(|_| ())
        .map_err(crate::fsops::io)
}
