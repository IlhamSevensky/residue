//! Which parts of Windows a Residue with an administrator's rights loads. Any program of the
//! person can say in their own registry where Windows gets a part for their programs, so a
//! Residue that runs as an administrator must take its own parts from the machine's registry
//! only, never from the person's.
//!
//! It is asked in a program of a new account that Windows splits in two, as on most PCs: the
//! one that runs the tests can have all rights without that. This changes the machine, so it
//! runs only where `RESIDUE_PLANT_TESTS=1` is set (CI).
#![cfg(windows)]

use std::ffi::c_void;
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use residue_core::system::SystemView;
use residue_winops::account::with_usual_rights;
use residue_winsys::{link, rights, WindowsView};
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};

const SAID: &str = r"C:\ProgramData\ResidueTest-parts.txt";
const MARKER: &str = r"C:\ProgramData\residue-marker.dll";
const LINKS: &str = r"HKCU\Software\Classes\CLSID\{00021401-0000-0000-C000-000000000046}";
/// A part that shows a folder of its own in Explorer.
const FOLDER: &str = r"HKCU\Software\Classes\CLSID\{5E51D0E0-2222-4222-8333-444455557777}";

fn run(cmd: &str, args: &[&str]) {
    let out = Command::new(cmd).args(args).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{cmd} {args:?}: {text}");
}

/// The files that Windows has loaded into this program since it was asked to tell.
static LOADED: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[repr(C)]
struct Told {
    _flags: u32,
    full: *const Name,
}

#[repr(C)]
struct Name {
    bytes: u16,
    _room: u16,
    text: *const u16,
}

unsafe extern "system" fn heard(reason: u32, told: *const Told, _: *const c_void) {
    if reason == 1 {
        // SAFETY: Windows gives a live name of the length it says.
        let name = unsafe {
            let n = &*(*told).full;
            String::from_utf16_lossy(std::slice::from_raw_parts(n.text, n.bytes as usize / 2))
        };
        if let Ok(mut all) = LOADED.lock() {
            all.push(name);
        }
    }
}

/// Runs `f` on a thread of its own, and says how it went and whether Windows took a library of
/// the person's for it (one whose name holds "marker").
fn look(name: &str, f: impl FnOnce() -> Result<(), String> + Send) -> (bool, String) {
    LOADED.lock().unwrap().clear();
    let said = std::thread::scope(|s| {
        let work = || {
            // SAFETY: COM for this thread, until it ends.
            let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            f()
        };
        s.spawn(work).join().unwrap()
    });
    let taken = LOADED
        .lock()
        .unwrap()
        .iter()
        .any(|p| p.to_lowercase().contains("marker"));
    (taken, format!("{name}: taken={taken} {said:?}\n"))
}

/// A shortcut whose list of folders goes through the part [`FOLDER`].
fn link_into_folder() -> Vec<u8> {
    let class = |id: windows::core::GUID| {
        let mut b = Vec::from(id.data1.to_le_bytes());
        b.extend(id.data2.to_le_bytes());
        b.extend(id.data3.to_le_bytes());
        b.extend(id.data4);
        b
    };
    let mut out = 0x4cu32.to_le_bytes().to_vec();
    out.extend(class(ShellLink));
    out.extend(0x81u32.to_le_bytes());
    out.resize(0x4c, 0);
    out[0x14] = 1;
    let mut list = vec![0x14u8, 0, 0x1f, 0x50];
    list.extend(class(windows::core::GUID::from_u128(
        0x5E51D0E0_2222_4222_8333_444455557777,
    )));
    list.extend([6u8, 0, 1, 2, 3, 4, 0, 0]);
    out.extend((list.len() as u16 + 2).to_le_bytes());
    out.extend(list);
    out.extend([0u8; 4]);
    out
}

fn target_of(bytes: &[u8]) -> Result<(), String> {
    let mut buf = [0u16; 300];
    // SAFETY: a live object and a buffer of its own size.
    let said = link::ask(bytes, |l| unsafe {
        l.GetPath(&mut buf, std::ptr::null_mut(), 0)
    });
    said.map(|_| ()).map_err(|e| e.message())
}

/// Started by the other test, as the new account.
#[test]
#[ignore = "only a_part_of_the_persons_is_never_loaded starts it"]
fn asked_as_another_account() {
    windows::core::link!("ntdll.dll" "system" fn LdrRegisterDllNotification(flags: u32, heard: unsafe extern "system" fn(u32, *const Told, *const c_void), with: *const c_void, cookie: *mut *mut c_void) -> i32);
    let mut cookie = std::ptr::null_mut();
    // SAFETY: the function lives as long as the program.
    let heard = unsafe { LdrRegisterDllNotification(0, heard, std::ptr::null(), &mut cookie) };
    assert_eq!(heard, 0);
    for class in [LINKS, FOLDER] {
        let server = format!(r"{class}\InprocServer32");
        run("reg", &["add", &server, "/ve", "/d", MARKER, "/f"]);
        let how = ["/v", "ThreadingModel", "/d", "Apartment", "/f"];
        run("reg", &[&["add", server.as_str()][..], &how].concat());
    }
    let shell = format!(r"{FOLDER}\ShellFolder");
    run(
        "reg",
        &[
            "add",
            &shell,
            "/v",
            "Attributes",
            "/t",
            "REG_DWORD",
            "/d",
            "0x20000000",
            "/f",
        ],
    );
    let split = rights::is_split().unwrap();
    let mut said = format!("split={split} elevated={:?}\n", rights::is_elevated());
    let mut worst = false;
    let mut note = |(taken, line): (bool, String)| {
        worst |= taken;
        said += &line;
    };
    // The real path Residue uses to make a shortcut reader.
    note(look("ShellLink", || {
        residue_winsys::create_inbox::<IShellLinkW>(&ShellLink)
            .map(|_| ())
            .map_err(|e| e.message())
    }));
    note(look("ShellLink from usual", || {
        with_usual_rights(|| {
            Ok(residue_winsys::create_inbox::<IShellLinkW>(&ShellLink)
                .map(|_| ())
                .map_err(|e| e.message()))
        })
        .unwrap()
    }));
    note(look("shortcuts", || {
        let read = with_usual_rights(|| Ok(WindowsView::new().shortcuts()));
        read.unwrap().map(|_| ()).map_err(|e| e.reason)
    }));
    let link = link_into_folder();
    note(look("a shown folder", || target_of(&link)));
    note(look("a shown folder from usual", || {
        with_usual_rights(|| Ok(target_of(&link))).unwrap()
    }));
    said += &format!("worst taken={worst}\n");
    // The reader has to work, or a broken one that simply fails would pass too.
    let works = residue_winsys::create_inbox::<IShellLinkW>(&ShellLink).is_ok()
        && WindowsView::new()
            .shortcuts()
            .is_ok_and(|r| !r.items.is_empty());
    said += &format!("works={works}\n");
    std::fs::write(format!("{SAID}.new"), said).unwrap();
    std::fs::rename(format!("{SAID}.new"), SAID).unwrap();
}

#[test]
fn a_part_of_the_persons_is_never_loaded() {
    if !std::env::var("RESIDUE_PLANT_TESTS").is_ok_and(|v| v == "1") {
        return;
    }
    let id = std::process::id();
    let (user, task) = (format!("ResidueT{id}"), format!("ResidueTest-parts-{id}"));
    let secret = format!("Zq9!{id}-Or");
    let _ = std::fs::remove_file(SAID);
    std::fs::copy(r"C:\Windows\System32\scrrun.dll", MARKER).unwrap();
    run("net", &["user", &user, &secret, "/add"]);
    run("net", &["localgroup", "Administrators", &user, "/add"]);
    let me = std::env::current_exe().unwrap();
    let line = format!(
        r#""{}" --ignored --exact asked_as_another_account"#,
        me.display()
    );
    run(
        "schtasks",
        &[
            "/create", "/f", "/tn", &task, "/sc", "once", "/st", "00:00", "/ru", &user, "/rp",
            &secret, "/rl", "highest", "/tr", &line,
        ],
    );
    run("schtasks", &["/run", "/tn", &task]);
    let start = Instant::now();
    let said = loop {
        match std::fs::read_to_string(SAID) {
            Ok(said) => break said,
            Err(_) if start.elapsed() < Duration::from_secs(90) => {
                std::thread::sleep(Duration::from_millis(500));
            }
            Err(e) => break format!("nothing: {e}"),
        }
    };
    let _ = Command::new("schtasks")
        .args(["/delete", "/f", "/tn", &task])
        .output();
    let _ = Command::new("net")
        .args(["user", &user, "/delete"])
        .output();
    let _ = std::fs::remove_file(SAID);
    let _ = std::fs::remove_file(MARKER);
    println!("{said}");
    assert!(said.starts_with("split=true elevated=Ok(true)"), "{said}");
    // The runs that would show the hole must have taken none of the person's libraries,
    // and the readers must still work.
    assert!(said.contains("worst taken=false"), "{said}");
    assert!(said.contains("works=true"), "{said}");
}
