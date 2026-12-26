//! Talking to the administrator helper: a pipe that only this PC, and only one
//! program at a time, can connect to. One JSON text per line.

use std::path::Path;

use residue_quarantine::OpError;
use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Pipes::*;
use windows::Win32::System::Threading::{GetProcessId, WaitForSingleObject};
use windows::Win32::UI::Shell::{
    ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

use crate::{code, from_win, wide, Handle};

/// A record of a removal is far smaller; more than this is not one of ours.
const MAX_LINE: usize = 64 * 1024 * 1024;
const TICK: std::time::Duration = std::time::Duration::from_millis(30);
/// How long a started helper may take to connect.
const CONNECT: std::time::Duration = std::time::Duration::from_secs(60);

/// One end of the pipe.
pub struct Pipe {
    handle: Handle,
    pending: Vec<u8>,
}

impl Pipe {
    /// Sends one line. `line` holds no line breaks (JSON never does).
    pub fn send(&self, line: &str) -> Result<(), OpError> {
        let bytes = [line.as_bytes(), b"\n"].concat();
        let mut left = &bytes[..];
        while !left.is_empty() {
            let mut n = 0u32;
            // SAFETY: the buffer and the counter are live.
            unsafe { WriteFile(self.handle.0, Some(left), Some(&mut n), None) }
                .map_err(from_win)?;
            left = &left[n as usize..];
        }
        Ok(())
    }

    /// The next line, if one has arrived. An error means the other side is gone.
    pub fn poll(&mut self) -> Result<Option<String>, OpError> {
        loop {
            if let Some(i) = self.pending.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = self.pending.drain(..=i).collect();
                return Ok(Some(String::from_utf8_lossy(&line[..i]).into_owned()));
            }
            let mut ready = 0u32;
            // SAFETY: only asks how many bytes wait.
            unsafe { PeekNamedPipe(self.handle.0, None, 0, None, Some(&mut ready), None) }
                .map_err(from_win)?;
            if ready == 0 {
                return Ok(None);
            }
            if self.pending.len() > MAX_LINE {
                return Err(OpError::Io("The message is too long.".into()));
            }
            let mut buf = vec![0u8; ready.min(64 * 1024) as usize];
            let mut n = 0u32;
            // SAFETY: the buffer and the counter are live.
            unsafe { ReadFile(self.handle.0, Some(&mut buf), Some(&mut n), None) }
                .map_err(from_win)?;
            self.pending.extend_from_slice(&buf[..n as usize]);
        }
    }

    /// Waits for a line.
    pub fn wait(&mut self) -> Result<String, OpError> {
        loop {
            if let Some(line) = self.poll()? {
                return Ok(line);
            }
            std::thread::sleep(TICK);
        }
    }

    /// The helper's side: connects to the program that started it, which may
    /// learn who we are but can't act as us.
    pub fn connect(name: &str) -> Result<Self, OpError> {
        let plain = name.len() < 100 && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        if !plain {
            return Err(OpError::Refused("Not a helper connection.".into()));
        }
        let w = wide(format!(r"\\.\pipe\{name}"));
        // SAFETY: `w` is zero-terminated and outlives the call.
        unsafe {
            CreateFileW(
                PCWSTR(w.as_ptr()),
                (GENERIC_READ | GENERIC_WRITE).0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                None,
            )
        }
        .map(|h| Pipe {
            handle: Handle(h),
            pending: Vec::new(),
        })
        .map_err(from_win)
    }
}

/// A running helper, seen from the app.
pub struct Helper {
    pub pipe: Pipe,
    process: Handle,
}

impl Helper {
    /// Starts `exe` as administrator (Windows asks the user) and waits until it
    /// connects. `args` gets the name of the pipe. [`OpError::AccessDenied`] when
    /// the user says no.
    pub fn start(exe: &Path, args: impl Fn(&str) -> String) -> Result<Self, OpError> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::SystemTime::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let name = format!("residue-{}-{stamp:x}", std::process::id());
        let w = wide(format!(r"\\.\pipe\{name}"));
        // The default permissions let this user and administrators in.
        // SAFETY: `w` is zero-terminated and outlives the call.
        let pipe = unsafe {
            CreateNamedPipeW(
                PCWSTR(w.as_ptr()),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_NOWAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                1 << 16,
                1 << 16,
                0,
                None,
            )
        };
        if pipe.is_invalid() {
            return Err(from_win(windows::core::Error::from_thread()));
        }
        let pipe = Handle(pipe);
        let process = run_as_admin(exe, &args(&name))?;
        let started = std::time::Instant::now();
        loop {
            // SAFETY: a live pipe; does not block in this mode.
            match unsafe { ConnectNamedPipe(pipe.0, None) } {
                Ok(()) => {}
                Err(e) if code(&e) == ERROR_PIPE_CONNECTED.0 => break,
                Err(e) if code(&e) == ERROR_PIPE_LISTENING.0 => {}
                Err(e) => return Err(from_win(e)),
            }
            if !running(&process) || started.elapsed() > CONNECT {
                return Err(OpError::Io("The administrator step did not start.".into()));
            }
            std::thread::sleep(TICK);
        }
        let mut pid = 0u32;
        // SAFETY: live handles and out pointers. Reads and writes wait from now on.
        unsafe {
            GetNamedPipeClientProcessId(pipe.0, &mut pid).map_err(from_win)?;
            if pid != GetProcessId(process.0) {
                return Err(OpError::Refused("Another program answered.".into()));
            }
            let mode = PIPE_READMODE_BYTE | PIPE_WAIT;
            SetNamedPipeHandleState(pipe.0, Some(&mode), None, None).map_err(from_win)?;
        }
        Ok(Helper {
            pipe: Pipe {
                handle: pipe,
                pending: Vec::new(),
            },
            process,
        })
    }

    pub fn is_running(&self) -> bool {
        running(&self.process)
    }
}

pub(crate) fn running(process: &Handle) -> bool {
    // SAFETY: a live process handle; returns at once.
    unsafe { WaitForSingleObject(process.0, 0) == WAIT_TIMEOUT }
}

fn run_as_admin(exe: &Path, args: &str) -> Result<Handle, OpError> {
    let (verb, exe, args) = (wide("runas"), wide(exe), wide(args));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(exe.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    // SAFETY: every string is zero-terminated and outlives the call.
    match unsafe { ShellExecuteExW(&mut info) } {
        Ok(()) if !info.hProcess.is_invalid() => Ok(Handle(info.hProcess)),
        Ok(()) => Err(OpError::Io("The administrator step did not start.".into())),
        Err(e) if code(&e) == ERROR_CANCELLED.0 => Err(OpError::AccessDenied),
        Err(e) => Err(from_win(e)),
    }
}
