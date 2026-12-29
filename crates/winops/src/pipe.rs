//! Talking to the administrator helper: a pipe that only this PC, and only one
//! program at a time, can connect to. One JSON text per line.

use std::path::Path;

use residue_quarantine::OpError;
use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Security::SECURITY_ATTRIBUTES;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Pipes::*;
use windows::Win32::System::Threading::{GetProcessId, WaitForSingleObject};

use crate::launch::Shell;
use crate::machine::Descriptor;
use crate::own::Held;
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

    /// Reads and writes of this side wait from now on.
    fn waiting(handle: Handle) -> Result<Self, OpError> {
        let mode = PIPE_READMODE_BYTE | PIPE_WAIT;
        // SAFETY: a live handle.
        unsafe { SetNamedPipeHandleState(handle.0, Some(&mode), None, None) }.map_err(from_win)?;
        Ok(Pipe {
            handle,
            pending: Vec::new(),
        })
    }

    /// Makes a pipe for one answer.
    pub(crate) fn offer(name: &str) -> Result<Offered, OpError> {
        let plain = name.len() < 100 && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        match plain {
            true => make(name).map(Offered),
            false => Err(OpError::Refused("Not a helper connection.".into())),
        }
    }

    /// The program at the other end that made this pipe.
    pub fn server(&self) -> Result<u32, OpError> {
        let mut pid = 0u32;
        // SAFETY: a live pipe and out pointer.
        unsafe { GetNamedPipeServerProcessId(self.handle.0, &mut pid) }.map_err(from_win)?;
        Ok(pid)
    }

    /// Whether the program that made this pipe runs the very same file as `exe`. The helper
    /// checks this against its own program: a program of the person's can start the helper
    /// itself (Windows still asks), with a pipe and a job of its own, but it cannot make
    /// Residue's own file serve a job the person never chose. The file is told apart by its
    /// place on the disk, not its name, so a copy of Residue put elsewhere does not pass.
    /// Anything it can't read means no, so a forged helper never slips through.
    pub fn server_is(&self, exe: &Path) -> Result<bool, OpError> {
        let their_path = crate::launch::image_of(self.server()?).ok_or(OpError::Missing)?;
        let ours = crate::fsops::identity(exe)?;
        Ok(crate::fsops::identity(Path::new(&their_path)).is_ok_and(|theirs| theirs == ours))
    }

    /// Whether this program's own file made the pipe: the helper's test that a real Residue,
    /// not a program of the person's, asked for the administrator step.
    pub fn made_by_our_program(&self) -> Result<bool, OpError> {
        self.server_is(&crate::own::Held::own()?.real_path()?)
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

/// A pipe that waits for the one who gets the only thing that is said in it.
pub(crate) struct Offered(Handle);

impl Offered {
    /// Says it, and returns when it was read.
    pub(crate) fn give(self, line: &str, until: std::time::Instant) -> Result<(), OpError> {
        loop {
            // SAFETY: a live pipe; does not block in this mode.
            match unsafe { ConnectNamedPipe(self.0 .0, None) } {
                Err(e) if code(&e) == ERROR_PIPE_CONNECTED.0 => break,
                Ok(()) => {}
                Err(e) if code(&e) == ERROR_PIPE_LISTENING.0 => {}
                Err(e) => return Err(from_win(e)),
            }
            if std::time::Instant::now() > until {
                return Err(OpError::Missing);
            }
            std::thread::sleep(TICK);
        }
        let pipe = Pipe::waiting(self.0)?;
        pipe.send(line)?;
        // SAFETY: a live pipe.
        unsafe { FlushFileBuffers(pipe.handle.0) }.map_err(from_win)
    }
}

/// Makes a pipe that nobody has made before. Only this account and administrators can open it:
/// without permissions of its own, everyone could read what is said in it.
fn make(name: &str) -> Result<Handle, OpError> {
    let w = wide(format!(r"\\.\pipe\{name}"));
    let who = crate::account::own_sid()?;
    let closed = Descriptor::parse(&format!("D:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;FA;;;{who})"))?;
    let security = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: closed.as_ptr().0,
        bInheritHandle: false.into(),
    };
    // SAFETY: `w` is zero-terminated, and it and the descriptor outlive the call.
    let pipe = unsafe {
        CreateNamedPipeW(
            PCWSTR(w.as_ptr()),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_NOWAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            1 << 16,
            1 << 16,
            0,
            Some(&raw const security),
        )
    };
    match pipe.is_invalid() {
        true => Err(from_win(windows::core::Error::from_thread())),
        false => Ok(Handle(pipe)),
    }
}

/// A running helper, seen from the app.
pub struct Helper {
    pub pipe: Pipe,
    process: Handle,
}

impl Helper {
    /// Starts this program as administrator (Windows asks the user) and waits until it
    /// connects. `args` gets the name of the pipe. [`OpError::AccessDenied`] when
    /// the user says no.
    pub fn start(args: impl Fn(&str) -> String) -> Result<Self, OpError> {
        let stamp = residue_core::time::nanos();
        let name = format!("residue-{}-{stamp:x}", std::process::id());
        let pipe = make(&name)?;
        // Nobody can put another program in its place while Windows asks, nor lead a folder
        // above it elsewhere.
        let me = Held::own()?;
        let process = run_as_admin(&me.real_path()?, &args(&name))?;
        // SAFETY: a live process handle.
        let helper = unsafe { GetProcessId(process.0) };
        let started = std::time::Instant::now();
        loop {
            // SAFETY: a live pipe; does not block in this mode.
            match unsafe { ConnectNamedPipe(pipe.0, None) } {
                Ok(()) => {}
                Err(e) if code(&e) == ERROR_PIPE_CONNECTED.0 => {
                    let mut pid = 0u32;
                    // SAFETY: a live pipe and out pointer.
                    let said = unsafe { GetNamedPipeClientProcessId(pipe.0, &mut pid) };
                    if said.is_ok() && pid == helper {
                        break;
                    }
                    // Any program can answer before the helper. It is sent away.
                    // SAFETY: a live pipe.
                    unsafe { DisconnectNamedPipe(pipe.0) }.map_err(from_win)?;
                }
                // Whoever was there has gone again.
                Err(e) if code(&e) == ERROR_NO_DATA.0 => {
                    // SAFETY: a live pipe.
                    unsafe { DisconnectNamedPipe(pipe.0) }.map_err(from_win)?;
                }
                Err(e) if code(&e) == ERROR_PIPE_LISTENING.0 => {}
                Err(e) => return Err(from_win(e)),
            }
            if !running(&process) || started.elapsed() > CONNECT {
                return Err(OpError::Io("The administrator step did not start.".into()));
            }
            std::thread::sleep(TICK);
        }
        Ok(Helper {
            pipe: Pipe::waiting(pipe)?,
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
    let helper = Shell {
        verb: Some("runas"),
        file: exe.as_os_str(),
        args,
        dir: None,
        hidden: true,
    };
    match helper.start()? {
        Some(process) if !process.0.is_invalid() => Ok(process),
        Some(_) => Err(OpError::Io("The administrator step did not start.".into())),
        None => Err(OpError::AccessDenied),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a person picks in a dialog goes through one, and other accounts see its name.
    #[test]
    fn only_the_same_account_and_administrators_get_into_a_pipe() {
        let name = format!("residue-test-{}", std::process::id());
        let pipe = make(&name).unwrap();
        let sddl = crate::machine::handle_sddl(&pipe).unwrap();
        let who = crate::account::own_sid().unwrap();
        let entries: Vec<&str> = sddl.split('(').skip(1).collect();
        assert_eq!(entries.len(), 3, "{sddl}");
        let known = |e: &&&str| {
            [";;;SY)", ";;;BA)", ";;;LA)", who.as_str()]
                .iter()
                .any(|k| e.contains(k))
        };
        assert_eq!(entries.iter().filter(known).count(), 3, "{sddl}");
        assert!(Pipe::connect(&name).is_ok());
    }

    /// The helper does a job only when Residue's own file made the pipe. A program of the
    /// person's that starts the helper with a pipe of its own runs a different file, so the
    /// server's file never matches the helper's and the job is refused.
    #[test]
    fn only_our_own_program_is_trusted_to_have_made_the_pipe() {
        let name = format!("residue-whose-test-{}", std::process::id());
        let _server = make(&name).unwrap();
        let client = Pipe::connect(&name).unwrap();
        // This test process made the pipe, so its own file counts as the server's file.
        let me = std::env::current_exe().unwrap();
        assert!(client.server_is(&me).unwrap(), "the same file should match");
        // Another real file on the disk is a different file, so it is turned away.
        let other = std::path::Path::new(r"C:\Windows\System32\cmd.exe");
        assert!(
            !client.server_is(other).unwrap(),
            "a different file must not pass"
        );
    }
}
