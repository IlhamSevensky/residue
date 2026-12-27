//! The same listener as a real Windows service, to see what each account may do.
//! `probe service <mode> <user's SID> <seconds> <out> <file of the user>`

use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::{Duration, Instant};

use windows::core::{w, PWSTR};
use windows::Win32::System::Services::*;

static STOP: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn control(code: u32, _: u32, _: *mut core::ffi::c_void, _: *mut core::ffi::c_void) -> u32 {
    if code == SERVICE_CONTROL_STOP || code == SERVICE_CONTROL_SHUTDOWN {
        STOP.store(true, SeqCst);
    }
    0
}

fn say(h: SERVICE_STATUS_HANDLE, state: SERVICE_STATUS_CURRENT_STATE) {
    let s = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: state,
        dwControlsAccepted: SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN,
        ..Default::default()
    };
    // SAFETY: a live status and handle.
    let _ = unsafe { SetServiceStatus(h, &s) };
}

unsafe extern "system" fn service_main(_: u32, _: *mut PWSTR) {
    // SAFETY: called by the service manager on a thread of ours.
    let Ok(h) = (unsafe { RegisterServiceCtrlHandlerExW(w!("probe"), Some(control), None) }) else {
        return;
    };
    say(h, SERVICE_RUNNING);
    job();
    say(h, SERVICE_STOPPED);
}

fn job() {
    let a: Vec<String> = std::env::args().skip(2).collect();
    let [m, user, secs, out, theirs, ..] = a.as_slice() else { return };
    let before = crate::used();
    let at = Instant::now();
    let mut notes = Vec::new();
    for one in ["process", "file", "registry"] {
        let ask = crate::trace::Ask {
            process: if one == "process" { 0x10 } else { 0 },
            file: if one == "file" { 0x1000 } else { 0 },
            registry: if one == "registry" { 0x1000 } else { 0 },
        };
        let (tx, _rx) = std::sync::mpsc::channel();
        let r = crate::trace::Trace::start("Residue probe rights", user, ask, tx);
        if one == "process" {
            // Only a session, no provider: which of the two is refused?
            let none = crate::trace::Ask { process: 0, file: 0, registry: 0 };
            let (tx, _rx) = std::sync::mpsc::channel();
            let r = crate::trace::Trace::start("Residue probe session", user, none, tx);
            notes.push(format!("session: {}", r.map(|_| "ok".into()).unwrap_or_else(|e| e.to_string())));
        }
        notes.push(format!("{one}: {}", r.map(|_| "ok".into()).unwrap_or_else(|e| e.to_string())));
    }
    notes.push(format!("read the user's file: {:?}", std::fs::read(theirs).map(|b| b.len())));
    let hive = winreg::RegKey::predef(winreg::enums::HKEY_USERS)
        .open_subkey(format!(r"{user}\Software"))
        .map(|k| k.enum_keys().count());
    notes.push(format!("read the user's settings: {hive:?}"));
    let write = std::fs::write(format!(r"C:\Program Files\probe-{}.txt", std::process::id()), b"x");
    notes.push(format!("write to Program Files: {write:?}"));
    let hklm = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE).create_subkey(r"SOFTWARE\ResidueProbe");
    notes.push(format!("write to HKLM: {:?}", hklm.map(|_| ())));
    let start = at.elapsed();
    match crate::begin("Residue probe service", m, user) {
        Ok((trace, rx)) => {
            let since = Instant::now();
            let mut kept = 0;
            let mut seen_images = 0;
            while since.elapsed().as_secs_f64() < secs.parse::<f64>().unwrap_or(10.0) && !STOP.load(SeqCst) {
                std::thread::sleep(Duration::from_millis(500));
                for e in rx.try_iter() {
                    kept += 1;
                    if matches!(&e.change, crate::plain::Change::Started { image, .. } if image.contains(':')) {
                        seen_images += 1;
                    }
                }
            }
            notes.push(format!("starts seen with a path: {seen_images}"));
            crate::append(out, &crate::report(m, since.elapsed().as_secs_f64(), trace.as_ref(), kept, before));
        }
        Err(e) => notes.push(format!("listen: {e}")),
    }
    crate::append(out, &format!("{} ({start:?})", notes.join("\n")));
}

pub fn run() -> std::io::Result<()> {
    let mut name: Vec<u16> = "probe\0".encode_utf16().collect();
    let table = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: PWSTR(name.as_mut_ptr()),
            lpServiceProc: Some(service_main),
        },
        SERVICE_TABLE_ENTRYW::default(),
    ];
    // SAFETY: a table that ends with an empty line and lives through the call.
    unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) }.map_err(std::io::Error::other)
}
