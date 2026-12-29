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

use crate::account::{self, folder, own_sid, sid_of};
use crate::{code, environment, from_win, setup, wide, Handle};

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
/// User Account Control is off and the desktop is an administrator's too. An error when
/// there should be such rights and nobody shows them: any program can end the desktop, and
/// must not get an administrator's rights for what is opened next.
fn desktop_rights() -> Result<Option<Handle>, OpError> {
    if !residue_winsys::WindowsView::new().is_elevated() {
        return Ok(None);
    }
    step_down(of_desktop(), account::is_split()?)
}

/// `split` is whether Windows gives this account's programs less than all of its rights.
fn step_down(desktop: Desktop, split: bool) -> Result<Option<Handle>, OpError> {
    match (desktop, split) {
        (Desktop::Usual(token), _) => Ok(Some(token)),
        (Desktop::Another, _) => Err(OpError::Refused(
            "Someone else is signed in to this desktop, so Residue can't open this without giving it administrator rights.".into(),
        )),
        (_, false) => Ok(None),
        // Any program can also say that a window of an administrator's program is the desktop.
        (Desktop::Administrators | Desktop::Unknown, true) => Err(OpError::Refused(
            "Windows' desktop isn't answering, so Residue can't open this without giving it administrator rights. Try again in a moment.".into(),
        )),
    }
}

/// Whose rights the desktop has.
enum Desktop {
    Usual(Handle),
    Administrators,
    /// Another account's, or Windows doesn't say whose. What is opened there with Residue's
    /// rights would be for someone who doesn't have them.
    Another,
    /// There is none.
    Unknown,
}

fn of_desktop() -> Desktop {
    let read = || -> Option<Desktop> {
        // SAFETY: plain queries with live out pointers; every handle closes itself.
        unsafe {
            let mut pid = 0u32;
            GetWindowThreadProcessId(GetShellWindow(), Some(&mut pid));
            if pid == 0 {
                // The person can have ended it.
                return account::is_someone_elses_session().then_some(Desktop::Another);
            }
            let shell = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid);
            let shell = shell.map(Handle);
            let whose = shell.as_ref().ok().and_then(|s| sid_of(s.0).ok());
            if whose.is_none() || whose != own_sid().ok() {
                return Some(Desktop::Another);
            }
            let shell = shell.ok()?;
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
                return Some(Desktop::Administrators);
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
            Some(Desktop::Usual(Handle(own)))
        }
    };
    read().unwrap_or(Desktop::Unknown)
}

/// What became of a program that should start with the desktop's rights.
pub(crate) enum Start {
    /// There are none to step down to, so the caller starts it itself.
    AsWeAre,
    /// It waits until its first thread is let go.
    Waits(PROCESS_INFORMATION),
    /// It wants an administrator, so Windows has to ask the person.
    WantsAdmin,
}

/// Starts a program with the desktop's rights and variables, not running yet.
pub(crate) fn suspended(
    program: &str,
    line: &str,
    more: &[(&str, &str)],
    hidden: bool,
) -> Result<Start, OpError> {
    let Some(token) = desktop_rights()? else {
        return Ok(Start::AsWeAre);
    };
    let variables = environment::block_for(token.0, more).map_err(from_win)?;
    let (exe, mut line) = (wide(program), wide(line));
    let cwd = wide(folder("SystemRoot").unwrap_or_else(|| r"C:\".into()));
    let setup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    let mut info = PROCESS_INFORMATION::default();
    let window = if hidden {
        CREATE_NO_WINDOW
    } else {
        Default::default()
    };
    // SAFETY: every string is zero-terminated and outlives the call, `line` is writable,
    // and the variables are the kind of block that the flag promises.
    let made = unsafe {
        CreateProcessWithTokenW(
            token.0,
            LOGON_WITH_PROFILE,
            PCWSTR(exe.as_ptr()),
            Some(PWSTR(line.as_mut_ptr())),
            CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT | window,
            Some(variables.as_ptr().cast()),
            PCWSTR(cwd.as_ptr()),
            &setup,
            &mut info,
        )
    };
    match made {
        Ok(()) => Ok(Start::Waits(info)),
        Err(e) if code(&e) == ERROR_ELEVATION_REQUIRED.0 => Ok(Start::WantsAdmin),
        Err(e) => Err(from_win(e)),
    }
}

/// Lets a program go that waits, and closes what we had of it.
pub(crate) fn let_go(info: &PROCESS_INFORMATION) -> Handle {
    let (process, thread) = (Handle(info.hProcess), Handle(info.hThread));
    // SAFETY: a live handle of a thread that waits.
    unsafe { ResumeThread(thread.0) };
    process
}

/// Opens a folder, a web page or a launcher's address the way the desktop would.
pub fn open(what: &str) -> Result<(), OpError> {
    by_explorer(what, "", || {
        crate::launch::shell("open", what, "").map(|_| ())
    })
}

/// Opens the folder of a file in File Explorer, with the file selected. Asking the shell
/// for it would open the folder with Residue's own rights, by a command that any program of
/// the person can change.
pub fn show_file(path: &Path) -> Result<(), OpError> {
    let text = path.to_string_lossy();
    if !residue_core::paths::is_judgeable(&text) {
        return Err(OpError::Refused("Not a normal path on a drive.".into()));
    }
    by_explorer(&text, "/select,", || {
        std::process::Command::new(explorer())
            .raw_arg(format!("/select,\"{text}\""))
            .spawn()
            .map(|_| ())
            .map_err(crate::fsops::io)
    })
}

fn explorer() -> String {
    let windows = folder("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    format!(r"{windows}\explorer.exe")
}

fn by_explorer(
    what: &str,
    how: &str,
    as_we_are: impl FnOnce() -> Result<(), OpError>,
) -> Result<(), OpError> {
    if what.contains('"') || what.chars().any(char::is_control) {
        return Err(OpError::Refused("Not something that can be opened.".into()));
    }
    let explorer = explorer();
    let line = format!("\"{explorer}\" {how}\"{what}\"");
    match suspended(&explorer, &line, &[], false)? {
        Start::Waits(info) => {
            let_go(&info);
            Ok(())
        }
        Start::WantsAdmin => Err(OpError::Refused("Windows didn't open it.".into())),
        Start::AsWeAre => as_we_are(),
    }
}

/// Marks a Residue that only opens one file for the Residue that started it.
pub const OPEN_ARG: &str = "--open-with-normal-rights";

/// Opens a setup file as a double-click would, with Windows' own warnings and its
/// administrator question, whatever rights Residue has itself.
pub fn open_setup(file: &Path, args: Option<&str>) -> Result<setup::Program, OpError> {
    let args = args.unwrap_or_default();
    let me = std::env::current_exe().map_err(crate::fsops::io)?;
    let me = me.to_string_lossy();
    let path = file.to_string_lossy();
    if path.contains('"') {
        return Err(OpError::Refused("Not a normal path on a drive.".into()));
    }
    // What the person typed can hold anything, so it goes over as plain numbers.
    let args_hex = residue_core::release::hex(args.as_bytes());
    let line = format!("\"{me}\" {OPEN_ARG} \"{path}\" x{args_hex}");
    let process = match suspended(&me, &line, &[], false)? {
        Start::Waits(info) => let_go(&info),
        Start::WantsAdmin => {
            return Err(OpError::Io("Windows couldn't start this setup.".into()));
        }
        Start::AsWeAre => return setup::open(file, args),
    };
    let mut exit = 0u32;
    // SAFETY: a live handle and a live out pointer. It ends when the setup has started or
    // the person said no.
    unsafe {
        // The person's programs can stop it, and it only waits for the answer to a question.
        if WaitForSingleObject(process.0, PATIENCE) != WAIT_OBJECT_0 {
            return Err(OpError::Io("Windows couldn't start this setup.".into()));
        }
        GetExitCodeProcess(process.0, &mut exit).map_err(from_win)?;
    }
    match exit {
        REFUSED => Err(OpError::Refused("The setup wasn't started.".into())),
        FAILED => Err(OpError::Io("Windows couldn't start this setup.".into())),
        pid => Ok(setup::Program::of(pid)),
    }
}

/// Milliseconds. Someone may think about Windows' question for a while.
const PATIENCE: u32 = 10 * 60 * 1000;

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
    // Only for the one with fewer rights. Otherwise the question for an administrator that
    // names Residue would open anyone's file.
    if residue_winsys::rights::was_asked_for() {
        return Some(FAILED as i32);
    }
    let args = args.to_str().unwrap_or_default();
    let hex = args.strip_prefix('x').unwrap_or_default();
    let args = residue_core::release::unhex(hex).unwrap_or_default();
    let args = String::from_utf8(args).unwrap_or_default();
    let code = match setup::open(Path::new(file), &args) {
        Ok(p) => p.pid,
        Err(OpError::Refused(_)) => REFUSED,
        Err(_) => FAILED,
    };
    Some(code as i32)
}

/// Starts Residue again as administrator; Windows asks first. `Ok(false)` when the
/// person says no. `args` is the whole command line after the program.
pub fn restart_as_admin(args: &str) -> Result<bool, OpError> {
    // Nobody can put another program in its place while Windows asks, nor lead a folder above
    // it elsewhere.
    let held = crate::own::Held::own()?;
    let me = held.real_path()?;
    Ok(crate::launch::shell("runas", &me.to_string_lossy(), args)?.is_some())
}

/// Starts a program with the desktop's rights when this one has more.
pub fn open_program(exe: &Path) -> Result<(), OpError> {
    let path = exe.to_string_lossy();
    match suspended(&path, &format!("\"{path}\""), &[], false)? {
        Start::Waits(info) => {
            let_go(&info);
            Ok(())
        }
        Start::WantsAdmin => open_setup(exe, None).map(|_| ()),
        Start::AsWeAre => start_again(exe, ""),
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

/// Starts this very program once more, with the same rights and arguments. Not when
/// another file has taken its place.
pub fn start_this_again() -> Result<(), OpError> {
    let me = crate::own::Held::own()?;
    std::process::Command::new(me.real_path()?)
        .args(std::env::args_os().skip(1))
        .spawn()
        .map(|_| ())
        .map_err(crate::fsops::io)
}

/// Runs one of Windows' own programs without a window and without waiting, with the rights
/// that the person's programs have.
pub(crate) fn run_hidden(
    exe: &Path,
    args: &str,
    variables: &[(&str, &str)],
) -> Result<(), OpError> {
    let path = exe.to_string_lossy();
    match suspended(&path, &format!("\"{path}\" {args}"), variables, true)? {
        Start::Waits(info) => {
            let_go(&info);
            Ok(())
        }
        Start::WantsAdmin => Err(OpError::AccessDenied),
        Start::AsWeAre => std::process::Command::new(exe)
            .raw_arg(args)
            .envs(variables.iter().copied())
            .creation_flags(CREATE_NO_WINDOW.0)
            .current_dir(folder("SystemRoot").unwrap_or_else(|| r"C:\".into()))
            .spawn()
            .map(|_| ())
            .map_err(crate::fsops::io),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_desktop_gives_an_administrators_rights() {
        for desktop in [|| Desktop::Administrators, || Desktop::Unknown] {
            assert!(step_down(desktop(), true).is_err());
            assert!(matches!(step_down(desktop(), false), Ok(None)));
        }
        for split in [true, false] {
            assert!(step_down(Desktop::Another, split).is_err());
        }
    }
}
