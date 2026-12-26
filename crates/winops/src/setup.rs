//! Starts a program the way a double-click in File Explorer does, with
//! Windows' own warnings and administrator question.

use std::path::Path;

use residue_quarantine::OpError;
use windows::core::PCWSTR;
use windows::Win32::Foundation::ERROR_CANCELLED;
use windows::Win32::System::Threading::{GetProcessId, OpenProcess, PROCESS_SYNCHRONIZE};
use windows::Win32::UI::Shell::{
    ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::{code, from_win, wide, Handle};

pub struct Program {
    /// 0 when Windows handed the file to a program that already ran.
    pub pid: u32,
    process: Option<Handle>,
}

impl Program {
    /// A program that is already running, by its number.
    pub(crate) fn of(pid: u32) -> Self {
        // SAFETY: only asks for the right to wait for it.
        let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) };
        Program {
            pid,
            process: process.ok().filter(|_| pid != 0).map(Handle),
        }
    }

    pub fn is_running(&self) -> bool {
        self.process.as_ref().is_some_and(crate::pipe::running)
    }
}

/// Opens a setup program or package. [`OpError::Refused`] when the user said no
/// to one of Windows' questions.
pub fn open(file: &Path, args: Option<&str>) -> Result<Program, OpError> {
    let dir = file.parent().unwrap_or(Path::new(""));
    let (name, dir, args) = (wide(file), wide(dir), wide(args.unwrap_or_default()));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpFile: PCWSTR(name.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        lpDirectory: PCWSTR(dir.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: every string is zero-terminated and outlives the call.
    match unsafe { ShellExecuteExW(&mut info) } {
        Ok(()) if info.hProcess.is_invalid() => Ok(Program {
            pid: 0,
            process: None,
        }),
        Ok(()) => {
            let process = Handle(info.hProcess);
            Ok(Program {
                // SAFETY: a live process handle.
                pid: unsafe { GetProcessId(process.0) },
                process: Some(process),
            })
        }
        Err(e) if code(&e) == ERROR_CANCELLED.0 => {
            Err(OpError::Refused("The setup wasn't started.".into()))
        }
        Err(e) => Err(from_win(e)),
    }
}
