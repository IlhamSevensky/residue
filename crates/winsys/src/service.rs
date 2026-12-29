//! Being a Windows service: Windows starts the program, asks it to stop, and is told how
//! it goes.

use std::io;
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::Duration;

use windows::core::PWSTR;
use windows::Win32::Foundation::{ERROR_CALL_NOT_IMPLEMENTED, NO_ERROR};
use windows::Win32::System::Services::*;

/// Whether Windows, or Residue, asked the service to stop.
#[derive(Default)]
pub struct Stop {
    asked: Mutex<bool>,
    news: Condvar,
}

impl Stop {
    /// Waits for at most this long. True as soon as the service has to stop.
    pub fn within(&self, time: Duration) -> bool {
        let Ok(asked) = self.asked.lock() else {
            return true;
        };
        let wait = self.news.wait_timeout_while(asked, time, |asked| !*asked);
        wait.map_or(true, |(asked, _)| *asked)
    }

    fn ask(&self) {
        if let Ok(mut asked) = self.asked.lock() {
            *asked = true;
        }
        self.news.notify_all();
    }
}

type Work = fn(&Stop) -> io::Result<()>;

struct Job {
    name: Vec<u16>,
    work: Work,
    stop: Stop,
}

static JOB: OnceLock<Job> = OnceLock::new();
/// What Windows gave this service to report with.
static HANDLE: OnceLock<usize> = OnceLock::new();
/// How long it may take to end, in milliseconds.
const ENDING: u32 = 20_000;

/// Hands this program over to Windows as the service `name`, and returns when `work` has
/// ended. An error means that it wasn't started as a service.
pub fn run(name: &str, work: Work) -> io::Result<()> {
    let job = JOB.get_or_init(|| Job {
        name: name.encode_utf16().chain([0]).collect(),
        work,
        stop: Stop::default(),
    });
    let table = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: PWSTR(job.name.as_ptr().cast_mut()),
            lpServiceProc: Some(service_main),
        },
        SERVICE_TABLE_ENTRYW::default(),
    ];
    // SAFETY: the table ends with an empty line, and it and the name live through the call.
    unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) }.map_err(io::Error::other)
}

unsafe extern "system" fn service_main(_: u32, _: *mut PWSTR) {
    let Some(job) = JOB.get() else { return };
    // SAFETY: a zero-terminated name that stays, on the thread that Windows made for this.
    let handle = unsafe {
        RegisterServiceCtrlHandlerExW(PWSTR(job.name.as_ptr().cast_mut()), Some(control), None)
    };
    let Ok(handle) = handle else { return };
    let _ = HANDLE.set(handle.0 as usize);
    tell(handle, SERVICE_RUNNING, 0);
    let result = (job.work)(&job.stop);
    let code = result.map_or_else(|e| e.raw_os_error().unwrap_or(1).max(1) as u32, |()| 0);
    tell(handle, SERVICE_STOPPED, code);
}

unsafe extern "system" fn control(
    what: u32,
    _: u32,
    _: *mut core::ffi::c_void,
    _: *mut core::ffi::c_void,
) -> u32 {
    match what {
        SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
            if let Some(h) = HANDLE.get() {
                let handle = SERVICE_STATUS_HANDLE(*h as *mut _);
                tell(handle, SERVICE_STOP_PENDING, 0);
            }
            if let Some(job) = JOB.get() {
                job.stop.ask();
            }
            NO_ERROR.0
        }
        SERVICE_CONTROL_INTERROGATE => NO_ERROR.0,
        _ => ERROR_CALL_NOT_IMPLEMENTED.0,
    }
}

fn tell(handle: SERVICE_STATUS_HANDLE, state: SERVICE_STATUS_CURRENT_STATE, code: u32) {
    let status = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: state,
        dwControlsAccepted: SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN,
        dwWin32ExitCode: code,
        dwWaitHint: if state == SERVICE_STOP_PENDING {
            ENDING
        } else {
            0
        },
        ..Default::default()
    };
    // SAFETY: the handle that Windows gave this service, and a live status.
    let _ = unsafe { SetServiceStatus(handle, &status) };
}
