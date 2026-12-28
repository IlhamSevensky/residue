//! Uninstalling end to end with real uninstallers of made-up apps: one built
//! with Inno Setup, one with WiX, one Store package, and a few that behave badly.
//! It changes the machine, so it only runs where `RESIDUE_PLANT_TESTS=1` is set
//! (CI), and it never touches an app that it didn't make itself.
#![cfg(windows)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use residue_core::app::*;
use residue_removal::{Uninstalled, Uninstaller};
use winreg::enums::*;
use winreg::RegKey;

const UNINSTALL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
const RW64: u32 = KEY_ALL_ACCESS | KEY_WOW64_64KEY;

/// Residue lets one removal work at a time, and so do these tests.
static REMOVING: Mutex<()> = Mutex::new(());

fn planted() -> bool {
    std::env::var("RESIDUE_PLANT_TESTS").is_ok_and(|v| v == "1")
}

fn env(n: &str) -> PathBuf {
    PathBuf::from(std::env::var(n).unwrap())
}

/// Runs a program to its end. One that waits for an answer nobody gives is
/// ended after 80 seconds.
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
        if since.elapsed() > Duration::from_secs(80) {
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

/// Answers questions whose title holds some words, like the person at the desk
/// would, until dropped: the first with the first button, and so on. With the
/// mouse, because a question that isn't in front ignores a mere message.
struct Answer {
    script: Child,
    log: PathBuf,
}

fn answer(title: &str, buttons: &[&str]) -> Answer {
    let log = work(&format!("answers-{}", title.replace(' ', "-"))).join("log.txt");
    let script = format!(
        r#"Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
Add-Type 'using System; using System.Runtime.InteropServices; public static class Desk {{
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint f);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, uint d, IntPtr e);
}}'
$A = [System.Windows.Automation.AutomationElement]
$T = [System.Windows.Automation.TreeScope]
$buttons = @({})
$seen = @()
$one = New-Object System.Threading.Mutex $false, 'ResidueTestMouse'
while ($true) {{
  foreach ($w in $A::RootElement.FindAll($T::Children, [System.Windows.Automation.Condition]::TrueCondition)) {{
    $h = $w.Current.NativeWindowHandle
    if ($w.Current.Name -notlike '*{title}*' -or $seen -contains $h -or $seen.Count -ge $buttons.Count) {{ continue }}
    $c = New-Object System.Windows.Automation.PropertyCondition ($A::ClassNameProperty), "Button"
    $all = $w.FindAll($T::Descendants, $c)
    "window '$($w.Current.Name)' has: $(($all | ForEach-Object {{ $_.Current.Name }}) -join ', ')" | Add-Content '{}'
    $b = $all | Where-Object {{ $_.Current.Name -eq $buttons[$seen.Count] }} | Select-Object -First 1
    if ($b) {{
      # On top of everything, and one question at a time: there is one mouse.
      [void]$one.WaitOne()
      [void][Desk]::SetWindowPos([IntPtr]$h, [IntPtr](-1), 0, 0, 0, 0, 0x43)
      Start-Sleep -Milliseconds 300
      $r = $b.Current.BoundingRectangle
      [void][Desk]::SetCursorPos([int]($r.X + $r.Width / 2), [int]($r.Y + $r.Height / 2))
      [Desk]::mouse_event(2, 0, 0, 0, [IntPtr]::Zero)
      [Desk]::mouse_event(4, 0, 0, 0, [IntPtr]::Zero)
      Start-Sleep -Milliseconds 300
      $one.ReleaseMutex()
      "pressed $($b.Current.Name)" | Add-Content '{}'
      $seen += $h
    }}
  }}
  Start-Sleep -Milliseconds 400
}}"#,
        buttons
            .iter()
            .map(|b| format!("'{b}'"))
            .collect::<Vec<_>>()
            .join(","),
        log.display(),
        log.display(),
    );
    let script = Command::new("powershell")
        .args(["-NoProfile", "-Command", &script])
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    Answer { script, log }
}

impl Answer {
    fn was_asked(&self) -> bool {
        fs::read_to_string(&self.log).is_ok_and(|t| t.contains("pressed"))
    }
}
impl Drop for Answer {
    fn drop(&mut self) {
        let _ = self.script.kill();
        println!("{}", fs::read_to_string(&self.log).unwrap_or_default());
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
    // A maker of its own: other tests here use the same one for all their apps.
    let maker = env("ProgramFiles").join("Zq Quill");
    let app = maker.join("Quillbarn");
    let data = env("APPDATA").join("Quillbarn");
    let key = r"Software\Zq Quill\Quillbarn";
    let _clean = Cleanup {
        folders: vec![maker.clone(), data.clone(), dir.clone()],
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
AppPublisher=Zq Quill
DefaultDirName={{commonpf64}}\Zq Quill\Quillbarn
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
    // Settings for everyone that its uninstaller doesn't know: only to look at.
    let machine = r"HKLM\SOFTWARE\WOW6432Node\Zq Quill\Quillbarn";
    let made = run("reg", &["add", machine, "/f", "/reg:64"]);
    assert_eq!(made.0, Some(0));

    let (code, shown) = residue(&["uninstall", "Quillbarn version 1.2", "--show"]);
    assert_eq!(code, Some(0));
    assert!(shown.contains("unins000.exe"));
    assert!(listed("Quillbarn_is1"), "--show changes nothing");

    let report = dir.join("left.json");
    let report = report.to_str().unwrap();
    // Its uninstaller asks, copies itself elsewhere, and says when it is done.
    let desk = answer("Quillbarn", &["Yes", "OK"]);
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
    let mut want = [
        app.to_str().unwrap(),
        data.to_str().unwrap(),
        &hkcu,
        machine,
    ];
    want.sort();
    assert_eq!(targets, want, "the shortcut and the entry are gone already");

    let ids: Vec<&str> = left.iter().map(|(id, _, _)| id.as_str()).collect();
    let id = "HKLM:64:Quillbarn_is1";
    let mut args = vec!["remove", report];
    args.extend(&ids);
    let _alone = REMOVING.lock().unwrap_or_else(|e| e.into_inner());
    // Without the app's record its folder is not for Residue to remove.
    let own = left
        .iter()
        .find(|(_, _, t)| t == app.to_str().unwrap())
        .unwrap();
    assert_ne!(residue(&["remove", report, &own.0]).0, Some(0));
    assert!(app.exists());
    args.extend(["--app", id]);
    // What can only be viewed is passed over, and the rest goes.
    let (code, text) = residue(&args);
    assert_eq!(code, Some(1));
    assert!(text.contains(&format!("Skipped  {machine}")), "{text}");
    assert!(text.contains("1 skipped"), "{text}");
    assert!(!app.exists() && !data.exists() && !has_settings(key));
    let first = quarantined_as(&text);

    // Now the folder it was in is empty, and is offered too.
    let (code, _) = residue(&["leftovers", id, "--out", report]);
    assert_eq!(code, Some(0));
    let left = findings(Path::new(report));
    let empty = left.iter().find(|(_, _, t)| t == maker.to_str().unwrap());
    let empty = &empty.expect("the empty folder").0;
    assert_eq!(left.len(), 2, "that and the key to look at: {left:?}");
    let (code, text) = residue(&["remove", report, empty, "--app", id]);
    assert_eq!(code, Some(0));
    assert!(!maker.exists());
    // Whichever comes back first, both come back.
    assert_eq!(residue(&["restore", &first]).0, Some(0));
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
    assert!(text.contains(&hkcu) && text.contains("View only"), "{text}");
    run(
        "reg",
        &[
            "delete",
            r"HKLM\SOFTWARE\WOW6432Node\Zq Quill",
            "/f",
            "/reg:64",
        ],
    );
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

    let desk = answer("Windows Installer", &["No"]);
    let (code, text) = residue(&["uninstall", "Larkspool"]);
    assert!(desk.was_asked());
    drop(desk);
    assert_eq!(code, Some(1));
    assert!(text.contains("The uninstall was canceled."), "{text}");
    assert!(app.join("larkspool.exe").exists());

    let report = dir.join("left.json");
    let desk = answer("Windows Installer", &["Yes"]);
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
    // Noticed at the next start, by this one or by another test's.
    let (code, text) = residue(&["leftovers", "HKLM:64:ZqSlow"]);
    assert_eq!(code, Some(0));
    assert!(text.contains(r"\ZqSlow"), "{text}");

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
    assert!(text.contains("uninstaller is missing"), "{text}");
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
    let alone = REMOVING.lock().unwrap_or_else(|e| e.into_inner());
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

    drop(alone);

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

/// Registers a Store app from a folder. With `external` its program is in that
/// folder instead, as in the packages that classic installers add for their
/// Explorer menu.
fn register(dir: &Path, name: &str, external: Option<&Path>) {
    let (start, outside) = match external {
        None => (r#"EntryPoint="Windows.FullTrustApplication""#, ""),
        Some(_) => (
            r#"uap10:TrustLevel="mediumIL" uap10:RuntimeBehavior="win32App""#,
            "<uap10:AllowExternalContent>true</uap10:AllowExternalContent>",
        ),
    };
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
        &r#"<?xml version="1.0" encoding="utf-8"?>
<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10" xmlns:uap="http://schemas.microsoft.com/appx/manifest/uap/windows10" xmlns:uap10="http://schemas.microsoft.com/appx/manifest/uap/windows10/10" xmlns:rescap="http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities" IgnorableNamespaces="uap uap10 rescap">
  <Identity Name="ZqHarbor.NAME" Publisher="CN=ZqHarbor" Version="1.0.0.0" ProcessorArchitecture="x64"/>
  <Properties><DisplayName>NAME</DisplayName><PublisherDisplayName>Zq Harbor</PublisherDisplayName><Logo>logo.png</Logo>OUTSIDE</Properties>
  <Dependencies><TargetDeviceFamily Name="Windows.Desktop" MinVersion="10.0.19041.0" MaxVersionTested="10.0.26100.0"/></Dependencies>
  <Resources><Resource Language="en-us"/></Resources>
  <Applications><Application Id="App" Executable="LOWER.exe" START>
    <uap:VisualElements DisplayName="NAME" Description="NAME" BackgroundColor="transparent" Square150x150Logo="logo.png" Square44x44Logo="logo.png"/>
  </Application></Applications>
  <Capabilities><rescap:Capability Name="runFullTrust"/></Capabilities>
</Package>"#
            .replace("NAME", name)
            .replace("LOWER", &name.to_lowercase())
            .replace("START", start)
            .replace("OUTSIDE", outside),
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
    let command = format!(
        r"$ErrorActionPreference='Stop'; Add-AppxPackage -Register '{}\AppxManifest.xml'{}",
        dir.display(),
        external.map_or(String::new(), |e| format!(
            " -ExternalLocation '{}'",
            e.display()
        ))
    );
    let (code, _) = run("powershell", &["-NoProfile", "-Command", &command]);
    assert_eq!(code, Some(0));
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
    register(&dir, "Pebblewell", None);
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

#[test]
fn an_app_with_a_menu_package_is_one_app() {
    if !planted() {
        return;
    }
    let app = env("ProgramFiles").join("ZqLantern");
    let dir = work("package");
    let menu = env("ProgramData").join(r"Microsoft\Windows\Start Menu\Programs\ZqLantern");
    let _clean = Cleanup {
        folders: vec![app.clone(), dir.clone(), menu.clone()],
        entries: vec!["ZqLantern"],
        keys: vec![],
    };
    fs::create_dir_all(&app).unwrap();
    payload(&app, "lanternfish.exe");
    fs::create_dir_all(&menu).unwrap();
    let link = menu.join("Lanternfish.lnk");
    let script = format!(
        "$s=(New-Object -ComObject WScript.Shell).CreateShortcut('{}'); $s.TargetPath='{}'; $s.Save()",
        link.display(),
        app.join("lanternfish.exe").display()
    );
    let made = run("powershell", &["-NoProfile", "-Command", &script]);
    assert_eq!(made.0, Some(0));
    // This uninstaller forgets the package and the folder of its shortcut.
    let command = format!(
        r#"cmd.exe /c "del "{}" & {}""#,
        link.display(),
        unlist("ZqLantern")
    );
    entry("ZqLantern", "Lanternfish x64", &app, &command);
    register(&dir, "Lanternfish", Some(&app));

    let u = Uninstaller::new().unwrap();
    let named = || -> Vec<AppIdentity> {
        let all = u.apps().apps.into_iter().map(|a| a.identity);
        all.filter(|i| i.name.starts_with("Lanternfish")).collect()
    };
    let one = named();
    assert_eq!(one.len(), 1, "{one:?}");
    let id = "HKLM:64:ZqLantern";
    assert_eq!(one[0].id, id);

    let (code, text) = residue(&["uninstall", id]);
    assert_eq!(code, Some(1));
    assert!(
        text.contains("Lanternfish (Store) is still installed"),
        "{text}"
    );
    assert!(!listed("ZqLantern"));
    assert_ne!(residue(&["leftovers", id]).0, Some(0));

    // Now the package is all there is, so it can be uninstalled.
    let rest = named();
    assert_eq!(rest.len(), 1, "{rest:?}");
    assert_eq!(rest[0].source, AppSource::Store);
    assert_eq!(residue(&["uninstall", &rest[0].id]).0, Some(0));
    assert!(named().is_empty());
    let report = dir.join("left.json");
    let report = report.to_str().unwrap();
    let (code, text) = residue(&["leftovers", id, "--out", report]);
    assert_eq!(code, Some(0));
    assert!(text.contains(app.to_str().unwrap()), "{text}");
    // The empty Start menu folder its shortcut was in goes, and comes back.
    let left = findings(Path::new(report));
    let empty = left.iter().find(|(_, _, t)| t == menu.to_str().unwrap());
    let empty = &empty.unwrap_or_else(|| panic!("{left:?}")).0;
    let _alone = REMOVING.lock().unwrap_or_else(|e| e.into_inner());
    let (code, text) = residue(&["remove", report, empty, "--app", id]);
    assert_eq!(code, Some(0));
    assert!(!menu.exists());
    assert_eq!(residue(&["restore", &quarantined_as(&text)]).0, Some(0));
    assert!(menu.exists());
}
