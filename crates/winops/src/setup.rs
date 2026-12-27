//! Starts a program the way a double-click in File Explorer does, with
//! Windows' own warnings and administrator question.

use std::path::Path;

use residue_quarantine::OpError;
use windows::Win32::System::Threading::{GetProcessId, OpenProcess, PROCESS_SYNCHRONIZE};

use crate::launch::Shell;
use crate::Handle;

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
    let setup = Shell {
        verb: None,
        file: file.as_os_str(),
        args: args.unwrap_or_default(),
        dir: Some(file.parent().unwrap_or(Path::new(""))),
        hidden: false,
    };
    match setup.start()? {
        Some(process) if !process.0.is_invalid() => Ok(Program {
            // SAFETY: a live process handle.
            pid: unsafe { GetProcessId(process.0) },
            process: Some(process),
        }),
        Some(_) => Ok(Program {
            pid: 0,
            process: None,
        }),
        None => Err(OpError::Refused("The setup wasn't started.".into())),
    }
}
