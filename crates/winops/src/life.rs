//! Living next to everything else on the PC: one window for each person, sleep, the end
//! of a Windows session, and too little memory.

use std::ffi::c_void;
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;
use std::time::{Duration, Instant};

use residue_core::keep::changing;
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Security::SECURITY_ATTRIBUTES;
use windows::Win32::System::Power::{
    SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED, EXECUTION_STATE,
};
use windows::Win32::System::Shutdown::{ShutdownBlockReasonCreate, ShutdownBlockReasonDestroy};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::account::own_sid;
use crate::machine::Descriptor;
use crate::{wide, Handle};

/// The file that only one window of a person can have open, whatever its rights are.
pub struct Lock(fs::File);

impl Lock {
    /// Takes the lock and says what the run before left in it. Waits for `patience`,
    /// for a window that is just closing. `None` when another window has it.
    pub fn take(path: &Path, patience: Duration) -> std::io::Result<Option<(Self, String)>> {
        if let Some(dir) = path.parent() {
            changing(|| fs::create_dir_all(dir))?;
        }
        let start = Instant::now();
        loop {
            let file = || {
                fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .share_mode(0)
                    .open(path)
            };
            match changing(file) {
                Ok(mut f) => {
                    let mut text = String::new();
                    // It is a few words, and any program of the person can make it longer.
                    let _ = (&mut f).take(4096).read_to_string(&mut text);
                    return Ok(Some((Lock(f), text)));
                }
                Err(e) if e.raw_os_error() == Some(32) => {
                    if start.elapsed() >= patience {
                        return Ok(None);
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// Leaves this for the next run; an empty text says that all is well.
    pub fn write(&mut self, text: &str) {
        let f = &mut self.0;
        let _ = f
            .seek(SeekFrom::Start(0))
            .and_then(|_| f.set_len(0))
            .and_then(|()| f.write_all(text.as_bytes()))
            .and_then(|()| f.sync_all());
    }
}

/// Something that only one program on the PC does at a time, for as long as this exists.
pub struct Mark {
    _held: Handle,
}

impl Mark {
    /// `None` when another program has it.
    pub fn take(name: &str) -> Option<Self> {
        if Self::is_taken(name) {
            return None;
        }
        let w = wide(format!(r"Global\{name}"));
        // SAFETY: a zero-terminated name that outlives the call.
        let h = unsafe { CreateMutexW(None, false, PCWSTR(w.as_ptr())) }.ok()?;
        Some(Mark { _held: Handle(h) })
    }

    /// One that may not be looked at is there too.
    pub fn is_taken(name: &str) -> bool {
        let w = wide(format!(r"Global\{name}"));
        // SAFETY: a zero-terminated name that outlives the call.
        match unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, PCWSTR(w.as_ptr())) } {
            Ok(h) => {
                drop(Handle(h));
                true
            }
            Err(e) => crate::code(&e) == windows::Win32::Foundation::ERROR_ACCESS_DENIED.0,
        }
    }
}

/// Lets a second Residue call the first one's window.
pub struct Bell(Handle);

fn bell_name() -> Vec<u16> {
    let name = residue_core::channel::Channel::current().app_name();
    let sid = own_sid().unwrap_or_default();
    wide(format!(r"Local\{name} show {sid}"))
}

impl Bell {
    /// The person and administrators may ring it, also from a program with fewer rights.
    pub fn new() -> Option<Self> {
        let sid = own_sid().ok()?;
        let d = Descriptor::parse(&format!(
            "D:(A;;GA;;;{sid})(A;;GA;;;BA)(A;;GA;;;SY)S:(ML;;NW;;;ME)"
        ))
        .ok()?;
        let sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: d.as_ptr().0,
            bInheritHandle: false.into(),
        };
        let name = bell_name();
        // SAFETY: the descriptor and the name outlive the call.
        unsafe { CreateEventW(Some(&sa), false, false, PCWSTR(name.as_ptr())) }
            .ok()
            .map(|h| Bell(Handle(h)))
    }

    /// Waits until someone rings.
    pub fn wait(&self) -> bool {
        // SAFETY: a live event.
        unsafe { WaitForSingleObject(self.0 .0, INFINITE) }.0 == 0
    }

    /// Rings the bell of the open window and lets it come to the front.
    pub fn ring() -> bool {
        let name = bell_name();
        // SAFETY: a zero-terminated name; the handle closes itself.
        unsafe {
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            let Ok(h) = OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(name.as_ptr())) else {
                return false;
            };
            let h = Handle(h);
            SetEvent(h.0).is_ok()
        }
    }
}

/// Shows a window over the others, also one that was minimized.
pub fn bring_forward(window: isize) {
    let w = HWND(window as *mut c_void);
    // SAFETY: a window of this very program.
    unsafe {
        if IsIconic(w).as_bool() {
            let _ = ShowWindow(w, SW_RESTORE);
        }
        let _ = SetForegroundWindow(w);
    }
}

/// Keeps the PC from falling asleep by itself until this is dropped, on the thread that
/// made it. The person can still send it to sleep.
pub struct Awake(EXECUTION_STATE);

impl Awake {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        // SAFETY: only changes a state of this thread.
        Awake(unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) })
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        // SAFETY: as above.
        unsafe { SetThreadExecutionState(self.0 | ES_CONTINUOUS) };
    }
}

/// How many bytes Windows can still give to programs.
pub fn memory_left() -> u64 {
    let mut m = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: a live structure that knows its size.
    match unsafe { GlobalMemoryStatusEx(&mut m) } {
        Ok(()) => m.ullAvailPageFile,
        Err(_) => u64::MAX,
    }
}

/// A plain message of Windows' own, for when Residue can't draw anything.
pub fn message(title: &str, text: &str) {
    let (title, text) = (wide(title), wide(text));
    // SAFETY: zero-terminated texts that outlive the call.
    unsafe {
        MessageBoxW(
            None,
            PCWSTR(text.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | MB_ICONERROR | MB_SETFOREGROUND,
        );
    }
}

/// What a window does when Windows ends the session.
pub trait Ending {
    /// Windows asks. Returns whether something has to be finished first.
    fn asked(&self) -> Option<String>;
    /// Windows ends the program when this returns.
    fn finish(&self);
}

type Listener = Box<dyn Ending>;

/// Tells `listener` when Windows shuts down, restarts or signs the person out. It
/// always agrees; the few seconds that one item takes are announced to the person.
pub fn on_session_end(window: isize, listener: Listener) -> bool {
    const ID: usize = 0x5265;
    unsafe extern "system" fn hear(
        w: HWND,
        message: u32,
        wp: WPARAM,
        lp: LPARAM,
        _: usize,
        listener: usize,
    ) -> LRESULT {
        // SAFETY: the listener was leaked for as long as the program runs, and Windows
        // calls this on the window's own thread.
        unsafe {
            let listener = &*(listener as *const Listener);
            match message {
                WM_QUERYENDSESSION => {
                    if let Some(why) = listener.asked() {
                        let _ = ShutdownBlockReasonCreate(w, &HSTRING::from(why));
                    }
                    LRESULT(1)
                }
                WM_ENDSESSION => {
                    if wp.0 != 0 {
                        listener.finish();
                    }
                    let _ = ShutdownBlockReasonDestroy(w);
                    LRESULT(0)
                }
                _ => DefSubclassProc(w, message, wp, lp),
            }
        }
    }
    let listener = Box::into_raw(Box::new(listener)) as usize;
    // SAFETY: a window of this very thread; the listener is never freed.
    unsafe { SetWindowSubclass(HWND(window as *mut c_void), Some(hear), ID, listener) }.as_bool()
}
