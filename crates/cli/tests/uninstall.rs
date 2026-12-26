//! Uninstalling end to end with real uninstallers of made-up apps: one built
//! with Inno Setup, one with WiX, one Store package, and a few that behave badly.
//! It changes the machine, so it only runs where `RESIDUE_PLANT_TESTS=1` is set
//! (CI), and it never touches an app that it didn't make itself.
#![cfg(windows)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use residue_core::app::*;
use residue_removal::{Uninstalled, Uninstaller};
use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;
use winreg::enums::*;
use winreg::RegKey;

const UNINSTALL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
const RW64: u32 = KEY_ALL_ACCESS | KEY_WOW64_64KEY;

fn planted() -> bool {
    std::env::var("RESIDUE_PLANT_TESTS").is_ok_and(|v| v == "1")
}

fn env(n: &str) -> PathBuf {
    PathBuf::from(std::env::var(n).unwrap())
}

/// Runs a program to its end. One that waits for an answer nobody gives is
/// ended after two minutes, with what is on the screen in the test's output.
fn run(program: &str, args: &[&str]) -> (Option<i32>, String) {
    let log =
        std::env::temp_dir().join(format!("residue-run-{:?}.txt", std::thread::current().id()));
    let out = fs::File::create(&log).unwrap();
    let mut child = Command::new(program)
        .args(args)
        .stdout(out.try_clone().unwrap())
        .stderr(out)
        .spawn()
        .unwrap_or_else(|e| panic!("{program}: {e}"));
    let since = Instant::now();
    let code = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break s.code();
        }
        if since.elapsed() > Duration::from_secs(120) {
            println!("still open: {:#?}", windows_now());
            let _ = child.kill();
            break None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let text = String::from_utf8_lossy(&fs::read(&log).unwrap()).into_owned();
    println!("> {program} {args:?}\n{text}");
    (code, text)
}

fn residue(args: &[&str]) -> (Option<i32>, String) {
    run(env!("CARGO_BIN_EXE_residue"), args)
}

fn write(p: &Path, text: &str) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

/// A fresh folder for what a test builds.
fn work(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("residue-uninstall-{name}"));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

/// A harmless program to install.
fn payload(dir: &Path, name: &str) -> PathBuf {
    let p = dir.join(name);
    fs::copy(env("SystemRoot").join(r"System32\where.exe"), &p).unwrap();
    p
}

fn settings(key: &str) {
    let (k, _) = RegKey::predef(HKEY_CURRENT_USER)
        .create_subkey(key)
        .unwrap();
    k.set_value("Volume", &"70").unwrap();
}

fn has_settings(key: &str) -> bool {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(key)
        .and_then(|k| k.get_value::<String, _>("Volume"))
        .is_ok_and(|v| v == "70")
}

/// An entry among the installed apps, for apps made without an installer.
fn entry(key: &str, name: &str, dir: &Path, command: &str) {
    let (k, _) = RegKey::predef(HKEY_LOCAL_MACHINE)
        .create_subkey_with_flags(format!(r"{UNINSTALL}\{key}"), RW64)
        .unwrap();
    k.set_value("DisplayName", &name).unwrap();
    k.set_value("Publisher", &"Zq Harbor").unwrap();
    k.set_value("InstallLocation", &dir.to_str().unwrap())
        .unwrap();
    k.set_value("UninstallString", &command).unwrap();
}

fn listed(key: &str) -> bool {
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(format!(r"{UNINSTALL}\{key}"), KEY_READ | KEY_WOW64_64KEY)
        .is_ok()
}

fn unlist(key: &str) -> String {
    format!(r"reg delete HKLM\{UNINSTALL}\{key} /f /reg:64")
}

/// Removes what a test made, also when it failed.
struct Cleanup {
    folders: Vec<PathBuf>,
    entries: Vec<&'static str>,
    keys: Vec<&'static str>,
}
impl Drop for Cleanup {
    fn drop(&mut self) {
        for f in &self.folders {
            let _ = fs::remove_dir_all(f);
        }
        if let Ok(k) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(UNINSTALL, RW64) {
            for e in &self.entries {
                let _ = k.delete_subkey_all(e);
            }
        }
        for k in &self.keys {
            let _ = RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(k);
        }
    }
}

struct Window {
    handle: HWND,
    class: String,
    title: String,
}
impl std::fmt::Debug for Window {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{} ({})", self.title, self.class)
    }
}

/// Every window on the screen.
fn windows_now() -> Vec<Window> {
    unsafe extern "system" fn each(w: HWND, p: LPARAM) -> BOOL {
        // SAFETY: called by EnumWindows below, with a live list.
        unsafe {
            let out = &mut *(p.0 as *mut Vec<Window>);
            let (mut class, mut text) = ([0u16; 64], [0u16; 256]);
            let n = GetClassNameW(w, &mut class) as usize;
            let m = GetWindowTextW(w, &mut text) as usize;
            if IsWindowVisible(w).as_bool() {
                out.push(Window {
                    handle: w,
                    class: String::from_utf16_lossy(&class[..n]),
                    title: String::from_utf16_lossy(&text[..m]),
                });
            }
            true.into()
        }
    }
    let mut out: Vec<Window> = Vec::new();
    // SAFETY: `out` outlives the call.
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut out as isize)) };
    out
}

/// Answers questions whose title holds some words, like the person at the desk
/// would, until dropped: the first with the first button, and so on.
struct Answer {
    stop: Arc<AtomicBool>,
    pressed: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

fn answer(title: &'static str, buttons: &'static [MESSAGEBOX_RESULT]) -> Answer {
    let stop = Arc::new(AtomicBool::new(false));
    let pressed = Arc::new(AtomicBool::new(false));
    let (s, p) = (stop.clone(), pressed.clone());
    let thread = std::thread::spawn(move || {
        let mut seen: Vec<isize> = Vec::new();
        while !s.load(Ordering::Relaxed) {
            for w in windows_now() {
                if w.class != "#32770" || !w.title.contains(title) {
                    continue;
                }
                let at = w.handle.0 as isize;
                let n = seen.iter().position(|x| *x == at).unwrap_or_else(|| {
                    println!("asked: {w:?}");
                    seen.push(at);
                    seen.len() - 1
                });
                let Some(button) = buttons.get(n) else {
                    continue;
                };
                p.store(true, Ordering::Relaxed);
                let id = button.0;
                // SAFETY: plain messages to a window, which may be gone by now.
                unsafe {
                    match GetDlgItem(Some(w.handle), id) {
                        Ok(b) => {
                            let _ = PostMessageW(Some(b), BM_CLICK, WPARAM(0), LPARAM(0));
                        }
                        // The newer kind of question has its own message for it.
                        Err(_) => {
                            let press = WM_USER + 102;
                            let id = WPARAM(id as usize);
                            let _ = PostMessageW(Some(w.handle), press, id, LPARAM(0));
                        }
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    });
    Answer {
        stop,
        pressed,
        thread: Some(thread),
    }
}
impl Answer {
    fn was_asked(&self) -> bool {
        self.pressed.load(Ordering::Relaxed)
    }
}
impl Drop for Answer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.thread.take().unwrap().join();
    }
}

/// The findings of a report: id, label (Protected or the class) and target.
fn findings(report: &Path) -> Vec<(String, String, String)> {
    let r: residue_core::Report =
        serde_json::from_str(&fs::read_to_string(report).unwrap()).unwrap();
    r.findings
        .iter()
        .map(|f| {
            let label = match f.protected {
                Some(_) => "Protected".to_string(),
                None => f.class.label().to_string(),
            };
            (f.id.clone(), label, f.target.display())
        })
        .collect()
}

fn quarantined_as(text: &str) -> String {
    text.lines()
        .find_map(|l| l.strip_prefix("In quarantine as "))
        .expect("something was moved")
        .trim()
        .to_string()
}

#[test]
fn an_inno_setup_app_goes_and_its_leftovers_come_back() {
    if !planted() {
        return;
    }
    let dir = work("inno");
    let app = env("ProgramFiles").join("Quillbarn");
    let data = env("APPDATA").join("Quillbarn");
    let key = r"Software\Zq Harbor\Quillbarn";
    let _clean = Cleanup {
        folders: vec![app.clone(), data.clone(), dir.clone()],
        entries: vec!["Quillbarn_is1"],
        keys: vec![key],
    };
    let exe = payload(&dir, "quillbarn.exe");
    write(
        &dir.join("app.iss"),
        &format!(
            r#"[Setup]
AppId=Quillbarn
AppName=Quillbarn
AppVersion=1.2
AppPublisher=Zq Harbor
DefaultDirName={{commonpf64}}\Quillbarn
DefaultGroupName=Quillbarn
OutputDir={0}
OutputBaseFilename=setup
ArchitecturesInstallIn64BitMode=x64compatible
[Files]
Source: "{1}"; DestDir: "{{app}}"
[Icons]
Name: "{{commonprograms}}\Quillbarn"; Filename: "{{app}}\quillbarn.exe"
"#,
            dir.display(),
            exe.display()
        ),
    );
    let iscc = env("ProgramFiles(x86)").join(r"Inno Setup 6\ISCC.exe");
    let script = dir.join("app.iss");
    let built = run(iscc.to_str().unwrap(), &["/Q", script.to_str().unwrap()]);
    assert_eq!(built.0, Some(0));
    let setup = dir.join("setup.exe");
    let installed = run(
        setup.to_str().unwrap(),
        &["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"],
    );
    assert_eq!(installed.0, Some(0));
    assert!(listed("Quillbarn_is1"));
    // What the app made while it was used.
    write(&app.join("crash.log"), "log");
    write(&data.join("settings.ini"), "theme=dark");
    settings(key);

    let (code, shown) = residue(&["uninstall", "Quillbarn version 1.2", "--show"]);
    assert_eq!(code, Some(0));
    assert!(shown.contains("unins000.exe"));
    assert!(listed("Quillbarn_is1"), "--show changes nothing");

    let report = dir.join("left.json");
    let report = report.to_str().unwrap();
    // Its uninstaller asks, copies itself elsewhere, and says when it is done.
    let desk = answer("Quillbarn", &[IDYES, IDOK]);
    let (code, _) = residue(&["uninstall", "Quillbarn version 1.2", "--out", report]);
    assert!(desk.was_asked());
    drop(desk);
    assert_eq!(code, Some(0));
    assert!(!listed("Quillbarn_is1"));
    assert!(!app.join("quillbarn.exe").exists());

    let left = findings(Path::new(report));
    let mut targets: Vec<&str> = left.iter().map(|(_, _, t)| t.as_str()).collect();
    targets.sort();
    let hkcu = format!(r"HKCU\{key}");
    let mut want = [app.to_str().unwrap(), data.to_str().unwrap(), &hkcu];
    want.sort();
    assert_eq!(targets, want, "the shortcut and the entry are gone already");

    let ids: Vec<&str> = left.iter().map(|(id, _, _)| id.as_str()).collect();
    let id = "HKLM:64:Quillbarn_is1";
    let mut args = vec!["remove", report];
    args.extend(&ids);
    // Without the app's record these are not for Residue to remove.
    assert_ne!(residue(&args).0, Some(0));
    args.extend(["--app", id]);
    let (code, text) = residue(&args);
    assert_eq!(code, Some(0));
    assert!(!app.exists() && !data.exists() && !has_settings(key));
    assert_eq!(residue(&["restore", &quarantined_as(&text)]).0, Some(0));
    assert_eq!(fs::read_to_string(app.join("crash.log")).unwrap(), "log");
    assert_eq!(
        fs::read_to_string(data.join("settings.ini")).unwrap(),
        "theme=dark"
    );
    assert!(has_settings(key));
    // Shown again later, from the record.
    let (code, text) = residue(&["leftovers", id]);
    assert_eq!(code, Some(0));
    assert!(text.contains(&hkcu));
}

#[test]
fn a_windows_installer_app_can_be_canceled_and_then_goes() {
    if !planted() {
        return;
    }
    let dir = work("msi");
    let app = env("ProgramFiles").join("Larkspool");
    let data = env("LOCALAPPDATA").join("Larkspool");
    let _clean = Cleanup {
        folders: vec![app.clone(), data.clone(), dir.clone()],
        entries: vec![],
        keys: vec![],
    };
    let exe = payload(&dir, "larkspool.exe");
    write(
        &dir.join("app.wxs"),
        &format!(
            r#"<?xml version="1.0"?>
<Wix xmlns="http://schemas.microsoft.com/wix/2006/wi">
  <Product Id="*" Name="Larkspool" Language="1033" Version="2.0.0" Manufacturer="Zq Harbor" UpgradeCode="6f1f3f0e-6b8c-4c0e-9d1b-0a4b7d2e9c11">
    <Package InstallerVersion="500" Compressed="yes" InstallScope="perMachine" Platform="x64"/>
    <MediaTemplate EmbedCab="yes"/>
    <Directory Id="TARGETDIR" Name="SourceDir">
      <Directory Id="ProgramFiles64Folder"><Directory Id="APPDIR" Name="Larkspool">
        <Component Id="Main" Guid="0c9b0a53-0a55-4c02-8a4a-5b1a3c5de0f7" Win64="yes"><File Id="Exe" Source="{}" KeyPath="yes"/></Component>
      </Directory></Directory>
    </Directory>
    <Feature Id="All"><ComponentRef Id="Main"/></Feature>
  </Product>
</Wix>"#,
            exe.display()
        ),
    );
    let bin = env("ProgramFiles(x86)").join(r"WiX Toolset v3.14\bin");
    let (wxs, obj, msi) = (
        dir.join("app.wxs"),
        dir.join("app.wixobj"),
        dir.join("app.msi"),
    );
    let (wxs, obj, msi) = (
        wxs.to_str().unwrap(),
        obj.to_str().unwrap(),
        msi.to_str().unwrap(),
    );
    let made = run(
        bin.join("candle.exe").to_str().unwrap(),
        &["-nologo", "-arch", "x64", "-out", obj, wxs],
    );
    assert_eq!(made.0, Some(0));
    let made = run(
        bin.join("light.exe").to_str().unwrap(),
        &["-nologo", "-sval", "-out", msi, obj],
    );
    assert_eq!(made.0, Some(0));
    assert_eq!(run("msiexec", &["/i", msi, "/qn", "/norestart"]).0, Some(0));
    write(&app.join("cache.dat"), "x");
    write(&data.join("notes.txt"), "mine");

    let desk = answer("Windows Installer", &[IDNO]);
    let (code, text) = residue(&["uninstall", "Larkspool"]);
    assert!(desk.was_asked());
    drop(desk);
    assert_eq!(code, Some(1));
    assert!(text.contains("The uninstall was canceled."), "{text}");
    assert!(app.join("larkspool.exe").exists());

    let report = dir.join("left.json");
    let desk = answer("Windows Installer", &[IDYES]);
    let (code, _) = residue(&["uninstall", "Larkspool", "--out", report.to_str().unwrap()]);
    drop(desk);
    assert_eq!(code, Some(0));
    assert!(!app.join("larkspool.exe").exists());
    let left = findings(&report);
    assert_eq!(left.len(), 2, "{left:?}");
}

#[test]
fn badly_behaved_uninstallers_are_told_apart() {
    if !planted() {
        return;
    }
    let base = env("ProgramFiles");
    let keys = [
        "ZqEarly",
        "ZqFails",
        "ZqLies",
        "ZqRestart",
        "ZqSlow",
        "ZqMoved",
    ];
    let dir = |k: &str| base.join(k);
    let _clean = Cleanup {
        folders: keys.iter().map(|k| dir(k)).collect(),
        entries: keys.to_vec(),
        keys: vec![],
    };
    for k in keys {
        fs::create_dir_all(dir(k)).unwrap();
        payload(&dir(k), "main.exe");
    }
    let add = |k: &str, command: String| entry(k, k, &dir(k), &command);

    // Ends at once; a second process does the work seconds later.
    let script = dir("ZqEarly").join("un.cmd");
    write(
        &script,
        &format!(
            "@ping -n 4 127.0.0.1 >nul\r\n@{} >nul\r\n",
            unlist("ZqEarly")
        ),
    );
    add(
        "ZqEarly",
        format!(r#"cmd.exe /c start "" /min cmd /c "{}""#, script.display()),
    );
    let (code, text) = residue(&["uninstall", "ZqEarly"]);
    assert_eq!(code, Some(0));
    assert!(text.contains("Uninstalled.") && text.contains(r"\ZqEarly"));

    add("ZqFails", "cmd.exe /c exit 5".into());
    let (code, text) = residue(&["uninstall", "ZqFails"]);
    assert_eq!(code, Some(1));
    assert!(text.contains("code 5"), "{text}");

    add("ZqLies", "cmd.exe /c exit 0".into());
    let (code, text) = residue(&["uninstall", "ZqLies"]);
    assert_eq!(code, Some(1));
    assert!(text.contains("still installed"), "{text}");
    assert_ne!(residue(&["leftovers", "HKLM:64:ZqLies"]).0, Some(0));

    add(
        "ZqRestart",
        format!(r#"cmd.exe /c "{} & exit 3010""#, unlist("ZqRestart")),
    );
    let (code, text) = residue(&["uninstall", "ZqRestart"]);
    assert_eq!(code, Some(0));
    assert!(text.contains("Restart Windows to finish"), "{text}");
    let (code, text) = residue(&["leftovers", "HKLM:64:ZqRestart"]);
    assert_eq!(code, Some(1), "not before the restart");
    assert!(text.contains("Restart Windows first"));

    // The user stops waiting: the uninstaller is left alone.
    let u = Uninstaller::new().unwrap();
    let find = |k: &str| {
        let id = format!("HKLM:64:{k}");
        let list = u.apps();
        list.apps.into_iter().find(|a| a.identity.id == id).unwrap()
    };
    add(
        "ZqSlow",
        format!(
            r#"cmd.exe /c "ping -n 9 127.0.0.1 >nul & {}""#,
            unlist("ZqSlow")
        ),
    );
    let app = find("ZqSlow");
    let mut record = u.before(&app).record;
    let since = Instant::now();
    let stop = || since.elapsed() > Duration::from_secs(2);
    let end = u.run(&app, &mut record, &stop).unwrap();
    assert_eq!(end, Uninstalled::StillRunning);
    assert!(listed("ZqSlow"));
    assert!(u.leftovers(&record).is_empty());
    std::thread::sleep(Duration::from_secs(10));
    assert!(!listed("ZqSlow"), "it finished by itself");
    let caught = u.catch_up();
    assert!(caught.iter().any(|r| r.app.name == "ZqSlow"), "{caught:?}");

    // Another command than the one that was shown is not started.
    let mark = dir("ZqMoved").join("ran.txt");
    add("ZqMoved", "cmd.exe /c exit 0".into());
    let app = find("ZqMoved");
    let mut record = u.before(&app).record;
    add(
        "ZqMoved",
        format!(r#"cmd.exe /c echo x> "{}""#, mark.display()),
    );
    assert!(u.run(&app, &mut record, &|| false).is_err());
    assert!(!mark.exists());
    assert!(listed("ZqMoved"));
}

#[test]
fn an_app_without_its_uninstaller_is_removed_and_comes_back() {
    if !planted() {
        return;
    }
    let dir = work("missing");
    let app = env("ProgramFiles").join("Fernwick");
    let twin = env("ProgramFiles").join("Mossgate");
    let key = r"Software\Fernwick";
    let _clean = Cleanup {
        folders: vec![app.clone(), twin.clone(), dir.clone()],
        entries: vec!["Fernwick", "Mossgate One", "Mossgate Two"],
        keys: vec![key],
    };
    fs::create_dir_all(&app).unwrap();
    payload(&app, "fernwick.exe");
    settings(key);
    entry(
        "Fernwick",
        "Fernwick",
        &app,
        &format!(r#""{}\uninstall.exe""#, app.display()),
    );
    let (_, text) = residue(&["uninstall", "Fernwick"]);
    assert!(text.contains("Uninstaller is missing"), "{text}");
    assert!(listed("Fernwick"));
    let report = dir.join("left.json");
    let report = report.to_str().unwrap();
    let (code, _) = residue(&[
        "uninstall",
        "Fernwick",
        "--without-uninstaller",
        "--out",
        report,
    ]);
    assert_eq!(code, Some(0));
    assert!(listed("Fernwick"), "nothing is removed before it is picked");
    let left = findings(Path::new(report));
    assert_eq!(left.len(), 3, "{left:?}");
    for by_helper in [false, true] {
        let mut args = vec!["remove", report, "--app", "HKLM:64:Fernwick"];
        args.extend(left.iter().map(|(id, _, _)| id.as_str()));
        let mut back = vec!["restore"];
        if by_helper {
            args.push("--use-helper");
            back.push("--use-helper");
        }
        let (code, text) = residue(&args);
        assert_eq!(code, Some(0));
        assert!(!app.exists() && !listed("Fernwick") && !has_settings(key));
        let group = quarantined_as(&text);
        back.push(&group);
        assert_eq!(residue(&back).0, Some(0));
        assert!(app.join("fernwick.exe").exists() && listed("Fernwick") && has_settings(key));
    }

    // Two editions in one folder: when one goes, the folder stays the other's.
    fs::create_dir_all(&twin).unwrap();
    payload(&twin, "mossgate.exe");
    entry(
        "Mossgate One",
        "Mossgate One",
        &twin,
        &format!(r#"cmd.exe /c reg delete "HKLM\{UNINSTALL}\Mossgate One" /f /reg:64"#),
    );
    entry("Mossgate Two", "Mossgate Two", &twin, "cmd.exe /c exit 0");
    let (code, _) = residue(&["uninstall", "Mossgate One", "--out", report]);
    assert_eq!(code, Some(0));
    let left = findings(Path::new(report));
    assert!(
        left.iter().all(|(_, label, _)| label == "Protected"),
        "{left:?}"
    );
}

#[test]
fn a_store_app_goes_through_windows() {
    if !planted() {
        return;
    }
    let dir = work("store");
    let _clean = Cleanup {
        folders: vec![dir.clone()],
        entries: vec![],
        keys: vec![],
    };
    payload(&dir, "pebblewell.exe");
    // The smallest valid picture; Windows only wants it to be there.
    let png = [
        0x89u8, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, 0x49, 0x48, 0x44, 0x52, 0,
        0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1f, 0x15, 0xc4, 0x89, 0, 0, 0, 0x0d, 0x49, 0x44,
        0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0, 0x1f, 0, 5, 0, 1, 0xff, 0x89, 0x99,
        0x3d, 0x1d, 0, 0, 0, 0, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];
    fs::write(dir.join("logo.png"), png).unwrap();
    write(
        &dir.join("AppxManifest.xml"),
        r#"<?xml version="1.0" encoding="utf-8"?>
<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10" xmlns:uap="http://schemas.microsoft.com/appx/manifest/uap/windows10" xmlns:rescap="http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities" IgnorableNamespaces="uap rescap">
  <Identity Name="ZqHarbor.Pebblewell" Publisher="CN=ZqHarbor" Version="1.0.0.0" ProcessorArchitecture="x64"/>
  <Properties><DisplayName>Pebblewell</DisplayName><PublisherDisplayName>Zq Harbor</PublisherDisplayName><Logo>logo.png</Logo></Properties>
  <Dependencies><TargetDeviceFamily Name="Windows.Desktop" MinVersion="10.0.17763.0" MaxVersionTested="10.0.26100.0"/></Dependencies>
  <Resources><Resource Language="en-us"/></Resources>
  <Applications><Application Id="App" Executable="pebblewell.exe" EntryPoint="Windows.FullTrustApplication">
    <uap:VisualElements DisplayName="Pebblewell" Description="Pebblewell" BackgroundColor="transparent" Square150x150Logo="logo.png" Square44x44Logo="logo.png"/>
  </Application></Applications>
  <Capabilities><rescap:Capability Name="runFullTrust"/></Capabilities>
</Package>"#,
    );
    // Lets Windows register an unsigned app from a folder; this machine is thrown
    // away after the test.
    let (k, _) = RegKey::predef(HKEY_LOCAL_MACHINE)
        .create_subkey_with_flags(
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\AppModelUnlock",
            RW64,
        )
        .unwrap();
    k.set_value("AllowDevelopmentWithoutDevLicense", &1u32)
        .unwrap();
    let register = format!(
        r"$ErrorActionPreference='Stop'; Add-AppxPackage -Register '{}\AppxManifest.xml'",
        dir.display()
    );
    let (code, _) = run("powershell", &["-NoProfile", "-Command", &register]);
    assert_eq!(code, Some(0));
    let u = Uninstaller::new().unwrap();
    let list = u.apps();
    let app = list
        .apps
        .iter()
        .find(|a| a.identity.name == "Pebblewell")
        .expect("listed");
    assert_eq!(app.identity.source, AppSource::Store);
    let id = app.identity.id.clone();
    let (code, text) = residue(&["uninstall", &id]);
    assert_eq!(code, Some(0));
    assert!(text.contains("Nothing left."), "{text}");
    assert!(!u.apps().apps.iter().any(|a| a.identity.id == id));
}
