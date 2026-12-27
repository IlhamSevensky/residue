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
    let list = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
    let list = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE).open_subkey(list);
    notes.push(format!("read Installed apps: {:?}", list.as_ref().map(|k| k.enum_keys().count())));
    let own = std::fs::write(r"C:\ProgramData\Residue probe\note.txt", b"x");
    notes.push(format!("write to its own folder: {own:?}"));
    match crate::begin("Residue probe service", m, user) {
        Ok((Some(trace), rx)) => {
            let total: f64 = secs.parse().unwrap_or(10.0);
            let since = Instant::now();
            let mut kept = 0;
            let mut wide = false;
            let mut late = (0, 0);
            let (mut starts, mut files, mut keys) = (0, 0, 0);
            while since.elapsed().as_secs_f64() < total && !STOP.load(SeqCst) {
                std::thread::sleep(Duration::from_millis(if m == "real" { 5 } else { 250 }));
                if m == "one" {
                    // The last seconds but three: everything, then only starts again.
                    let left = total - since.elapsed().as_secs_f64();
                    if !wide && left < 12.0 && left > 5.0 {
                        crate::append(out, &crate::report("light part", since.elapsed().as_secs_f64(), Some(&trace), kept, before));
                        let t = Instant::now();
                        let r = trace.more(true);
                        notes.push(format!("more: {r:?} in {:?}", t.elapsed()));
                        wide = true;
                    } else if wide && left < 4.0 {
                        crate::append(out, &crate::report("full part", since.elapsed().as_secs_f64(), Some(&trace), kept, before));
                        let t = Instant::now();
                        let r = trace.more(false);
                        notes.push(format!("less: {r:?} in {:?}", t.elapsed()));
                        wide = false;
                    }
                }
                for e in rx.try_iter() {
                    kept += 1;
                    if let (false, "real", crate::plain::Change::Started { image, .. }) = (wide, m.as_str(), &e.change) {
                        if image.contains("zephyr-setup") {
                            let seen = crate::now();
                            let r = trace.more(true);
                            notes.push(format!("setup seen after {} ms, listening after {} ms: {r:?}", (seen - e.time) / 10_000, (crate::now() - e.time) / 10_000));
                            wide = true;
                        }
                    }
                    match &e.change {
                        crate::plain::Change::Created { path, .. } if path.contains("late-files") => late.0 += 1,
                        crate::plain::Change::KeyCreated { key } if key.path.contains("Zephyr late") => late.1 += 1,
                        _ => {}
                    }
                    match &e.change {
                        crate::plain::Change::Started { image, .. } if image.contains(':') => starts += 1,
                        crate::plain::Change::Created { .. } => files += 1,
                        crate::plain::Change::KeyCreated { .. } => keys += 1,
                        _ => {}
                    }
                }
            }
            let unplaced = crate::trace::UNPLACED.lock().unwrap().iter().filter(|k| k.contains("Zephyr late")).count();
            notes.push(format!("of the late setup: files {} of 600, keys named {}, keys with only their end {unplaced}, of 42", late.0, late.1));
            notes.push(format!("starts with a path {starts}, new files {files}, new keys {keys}"));
            crate::append(out, &crate::report(m, since.elapsed().as_secs_f64(), Some(&trace), kept, before));
        }
        Ok(_) => {}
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
