//! Residue's own setup from start to end, with the real program: install, replace,
//! update from a made-up GitHub, go back when something fails, and leave nothing
//! behind. It installs for real, so it only runs where `RESIDUE_PLANT_TESTS=1` is set
//! (CI). `RESIDUE_USE_HELPER` makes the program ask its administrator helper, as it
//! does for someone who isn't running it as administrator.
#![cfg(windows)]

use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use residue_core::release;
use residue_core::system::{DriveKind, SystemView};
use residue_removal::own::State;
use residue_removal::{own, Engine, Entry, Picked, Quiet, Scope};
use winreg::enums::*;
use winreg::RegKey;

const NAME: &str = "Residue Staging";
const EXE: &str = "residue-staging.exe";
const RECORDER: &str = "residue-recorder-staging.exe";
/// What setup puts in Residue's folder.
const PROGRAMS: [&str; 2] = [RECORDER, EXE];

fn var(n: &str) -> PathBuf {
    PathBuf::from(std::env::var(n).unwrap())
}

fn powershell(script: &str) -> String {
    let out = Command::new("pwsh")
        .args(["-NoProfile", "-Command", script])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let errors = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{script}\n{text}\n{errors}");
    text
}

/// Exit code and what the program said.
fn run(exe: &Path, args: &[&str], env: &[(&str, &str)]) -> (i32, String) {
    let said = var("TEMP").join("residue-setup-said.txt");
    let _ = std::fs::remove_file(&said);
    let start = Instant::now();
    let code = Command::new(exe)
        .args(args)
        .arg("--result")
        .arg(&said)
        .envs(env.iter().copied())
        .status()
        .unwrap()
        .code()
        .unwrap_or(-1);
    let said = std::fs::read_to_string(said).unwrap_or_default();
    println!(
        "{} {args:?} {env:?}: {code} {said:?} in {:.1} s",
        exe.file_name().unwrap().to_string_lossy(),
        start.elapsed().as_secs_f32()
    );
    (code, said)
}

fn entry() -> Option<RegKey> {
    let key = format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{NAME}");
    RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(key).ok()
}

fn said_there(name: &str) -> String {
    entry()
        .and_then(|k| k.get_value::<String, _>(name).ok())
        .unwrap_or_default()
}

fn start_menu() -> PathBuf {
    var("ProgramData").join(format!(r"Microsoft\Windows\Start Menu\Programs\{NAME}.lnk"))
}

fn desktop() -> PathBuf {
    var("PUBLIC").join(format!(r"Desktop\{NAME}.lnk"))
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut all: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    all.sort();
    all
}

/// A program's own file goes a moment after it has ended.
fn gone_soon(path: &Path) {
    let start = Instant::now();
    while path.exists() {
        assert!(
            start.elapsed() < Duration::from_secs(40),
            "{} is still there: {:?}",
            path.display(),
            names_in(path)
        );
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn no_program(dir: &Path) {
    gone_soon(dir);
    assert!(entry().is_none(), "still in Installed apps");
    assert!(!start_menu().exists() && !desktop().exists(), "a shortcut");
}

fn no_data() {
    for base in ["LOCALAPPDATA", "ProgramData"] {
        let dir = var(base).join(NAME);
        assert!(!dir.exists(), "{}: {:?}", dir.display(), names_in(&dir));
    }
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    assert!(hklm.open_subkey(format!(r"SOFTWARE\{NAME}")).is_err());
    let account = Path::new(r"C:\Users").join("ResidueStagingRecorder");
    assert!(!account.exists(), "the service's own folder");
}

/// Whether ordinary programs may not change anything in the folder.
fn is_locked(dir: &Path) {
    let acl = powershell(&format!(
        "(Get-Acl -LiteralPath '{}').Access | ForEach-Object {{ \"$($_.IdentityReference)=$($_.FileSystemRights)\" }}",
        dir.display()
    ));
    println!("{}: {}", dir.display(), acl.replace("\r\n", "; "));
    for line in acl.lines() {
        let trusted = ["Administrators", "SYSTEM", "TrustedInstaller"];
        assert!(
            trusted.iter().any(|t| line.contains(t)) || line.contains("ReadAndExecute"),
            "{line}"
        );
    }
}

/// Answers like GitHub does, for as long as the test runs.
struct GitHub {
    base: String,
    pages: Arc<Mutex<HashMap<String, Vec<u8>>>>,
}

impl GitHub {
    fn new() -> Self {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", server.local_addr().unwrap());
        let pages: Arc<Mutex<HashMap<String, Vec<u8>>>> = Arc::default();
        let serve = pages.clone();
        std::thread::spawn(move || {
            for mut c in server.incoming().flatten() {
                let mut asked = Vec::new();
                let mut buf = [0u8; 4096];
                while !asked.windows(4).any(|w| w == b"\r\n\r\n") {
                    match c.read(&mut buf) {
                        Ok(n) if n > 0 => asked.extend_from_slice(&buf[..n]),
                        _ => break,
                    }
                }
                let asked = String::from_utf8_lossy(&asked).into_owned();
                println!("asked: {}", asked.replace("\r\n", " | "));
                let path = asked.split(' ').nth(1).unwrap_or_default().to_string();
                let body = serve.lock().unwrap().get(&path).cloned();
                let status = if body.is_some() {
                    "200 OK"
                } else {
                    "404 Not Found"
                };
                let body = body.unwrap_or_default();
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = c.write_all(head.as_bytes());
                let _ = c.write_all(&body);
            }
        });
        GitHub { base, pages }
    }

    /// Publishes `setup` as version 0.2.0; `sent` is what a download gives.
    fn publish(&self, setup: &[u8], sent: &[u8]) {
        let v = release::Version::parse("0.2.0").unwrap();
        let name = release::setup_name(v);
        let path = format!("/releases/download/v0.2.0/{name}");
        let answer = serde_json::json!({
            "tag_name": "v0.2.0",
            "assets": [{
                "name": name,
                "size": setup.len(),
                "digest": format!("sha256:{}", release::hex(&release::sha256(setup))),
                "browser_download_url": format!("{}{path}", self.base),
            }],
        });
        let mut pages = self.pages.lock().unwrap();
        pages.insert("/latest".into(), answer.to_string().into_bytes());
        pages.insert(path, sent.to_vec());
    }
}

/// Puts one folder of the person's own and one of everyone in Quarantine.
fn fill_quarantine() -> [PathBuf; 2] {
    let folders = ["LOCALAPPDATA", "ProgramData"].map(|b| var(b).join("ZqLanternKeeper"));
    for f in &folders {
        std::fs::create_dir_all(f).unwrap();
        std::fs::write(f.join("notes.dat"), b"keep me").unwrap();
    }
    let report = residue_removal::full_scan(&|_, _| {}).unwrap();
    let picked: Vec<Picked> = report
        .findings
        .iter()
        .filter(|f| f.target.display().contains("ZqLanternKeeper"))
        .map(Picked::from)
        .collect();
    assert_eq!(picked.len(), 2, "{picked:?}");
    let out = Engine::new().remove(picked, &Quiet);
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    assert_eq!(out.records.len(), 2);
    assert!(folders.iter().all(|f| !f.exists()));
    folders
}

fn held() -> usize {
    let list = Engine::new().list();
    let count = |e: &Entry| match e {
        Entry::Removal(r) => r.held().count(),
        Entry::Damaged { .. } => 1,
    };
    list.iter().map(count).sum()
}

struct Files {
    portable: PathBuf,
    first: PathBuf,
    second: PathBuf,
    program: Vec<u8>,
    newer: Vec<u8>,
    recorder: Vec<u8>,
}

impl Files {
    fn setup_of(&self, program: &[u8]) -> Vec<u8> {
        release::pack(release::Packed {
            program,
            recorder: &self.recorder,
        })
    }
}

/// The service's program, as setup files have it in them.
fn recorder() -> Vec<u8> {
    let mut cargo = Command::new(env!("CARGO"));
    cargo.args(["build", "--locked", "-p", "residue-recorder"]);
    let target = Path::new(env!("CARGO_BIN_EXE_residue-app"))
        .parent()
        .unwrap();
    if target.ends_with("release") {
        cargo.arg("--release");
    }
    assert!(cargo.status().unwrap().success());
    std::fs::read(target.join("residue-recorder.exe")).unwrap()
}

fn files(dir: &Path) -> Files {
    let program = std::fs::read(env!("CARGO_BIN_EXE_residue-app")).unwrap();
    // The same program with a different fingerprint.
    let newer = [&program[..], b"a newer Residue"].concat();
    let f = Files {
        portable: dir.join("Residue-Portable.exe"),
        first: dir.join("Residue-Setup-1.exe"),
        second: dir.join("Residue-Setup-2.exe"),
        program,
        newer,
        recorder: recorder(),
    };
    std::fs::write(&f.portable, &f.program).unwrap();
    std::fs::write(&f.first, f.setup_of(&f.program)).unwrap();
    std::fs::write(&f.second, f.setup_of(&f.newer)).unwrap();
    f
}

#[test]
fn installs_updates_goes_back_and_leaves_nothing() {
    if std::env::var("RESIDUE_PLANT_TESTS").as_deref() != Ok("1") {
        return;
    }
    let temp = var("TEMP").join("residue own setup");
    let _ = std::fs::remove_dir_all(&temp);
    std::fs::create_dir_all(&temp).unwrap();
    let f = files(&temp);
    let usual = PathBuf::from(own::usual_place());
    assert!(own::installed().is_none(), "Residue is installed here");
    // Whatever other tests of this run left behind.
    let _ = run(
        &f.portable,
        &[
            "--uninstall",
            "--quiet",
            "--remove-data",
            "--delete-quarantine",
        ],
        &[],
    );
    gone_soon(&f.portable);
    no_data();
    std::fs::write(&f.portable, &f.program).unwrap();

    beside_another_one(&f, &usual);
    installing(&f, &usual);
    going_back(&f, &usual);
    updating(&f, &usual);
    closing_an_open_one(&f, &usual);
    with_the_recorder(&f, &usual);
    keeping_and_removing(&f, &usual);
    a_portable_one(&f);
    another_drive(&f, &temp, &usual);
    let _ = std::fs::remove_dir_all(&temp);
}

/// Another app can have the same name.
fn beside_another_one(f: &Files, usual: &Path) {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let line = format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{NAME}");
    let (theirs, _) = hklm.create_subkey(&line).unwrap();
    theirs
        .set_value("UninstallString", &r"C:\Windows\System32\notepad.exe")
        .unwrap();
    let (code, said) = run(&f.first, &["--quiet"], &[]);
    assert_ne!(code, 0);
    assert!(said.contains("Another app called Residue"), "{said}");
    assert!(!usual.exists());
    assert_eq!(
        said_there("UninstallString"),
        r"C:\Windows\System32\notepad.exe"
    );
    hklm.delete_subkey_all(&line).unwrap();

    let (settings, _) = hklm
        .create_subkey(format!(r"SOFTWARE\{NAME}\Other"))
        .unwrap();
    settings.set_value("theirs", &"1").unwrap();
    for link in [start_menu(), desktop()] {
        powershell(&format!(
            "$l = (New-Object -ComObject WScript.Shell).CreateShortcut('{}'); $l.TargetPath = 'C:\\Windows\\System32\\notepad.exe'; $l.Save()",
            link.display()
        ));
    }
    let links = || [start_menu(), desktop()].map(|l| std::fs::read(l).unwrap());
    let before = links();
    assert_eq!(run(&f.first, &["--quiet", "--desktop-shortcut"], &[]).0, 0);
    assert_eq!(links(), before);
    let exe = usual.join(EXE);
    let args = ["--uninstall", "--quiet", "--remove-data"];
    assert_eq!(run(&exe, &args, &[]).0, 0);
    gone_soon(usual);
    assert!(entry().is_none());
    assert_eq!(links(), before);
    assert_eq!(settings.get_value::<String, _>("theirs").unwrap(), "1");
    for link in [start_menu(), desktop()] {
        std::fs::remove_file(link).unwrap();
    }
    hklm.delete_subkey_all(format!(r"SOFTWARE\{NAME}")).unwrap();
    no_data();
}

fn installing(f: &Files, usual: &Path) {
    // What a newer Residue left in Quarantine is safe from an older one.
    let data = var("LOCALAPPDATA").join(NAME);
    let kept = data.join("quarantine").join("20270101-101500-7f3a");
    std::fs::create_dir_all(&kept).unwrap();
    std::fs::write(kept.join("manifest.json"), r#"{"manifest_version":99}"#).unwrap();
    let (code, said) = run(&f.first, &["--quiet"], &[]);
    assert_ne!(code, 0);
    assert!(said.contains("newer version of Residue"), "{said}");
    assert!(!usual.exists());
    std::fs::remove_dir_all(&data).unwrap();

    // Files that would run instead of Windows' own, if Residue looked for them here.
    let next_to_it = f.first.parent().unwrap();
    let planted = [
        "version",
        "uxtheme",
        "dwmapi",
        "vcruntime140",
        "winhttp",
        "opengl32",
        "propsys",
        "cryptbase",
        "profapi",
        "userenv",
        "dbghelp",
        "wtsapi32",
        "netapi32",
        "imm32",
        "winmm",
        "bcrypt",
        "oleacc",
        "uiautomationcore",
        "d3d11",
        "dxgi",
        "msimg32",
        "shcore",
        "dcomp",
        "secur32",
        "sspicli",
        "ntmarta",
        "textshaping",
        "coremessaging",
    ]
    .map(|n| next_to_it.join(format!("{n}.dll")));
    for p in &planted {
        std::fs::write(p, b"MZ not a real library").unwrap();
    }
    let (code, said) = run(&f.first, &["--quiet"], &[("RESIDUE_USE_HELPER", "1")]);
    if code != 0 {
        for p in &planted {
            let _ = std::fs::remove_file(p);
        }
        for p in &planted {
            std::fs::write(p, b"MZ not a real library").unwrap();
            println!("only {}:", p.display());
            run(&f.first, &["--quiet", "--dir"], &[]);
            let _ = std::fs::remove_file(p);
        }
    }
    assert_eq!((code, said.as_str()), (0, ""));
    for p in &planted {
        // Nothing holds it, so nothing loaded it.
        std::fs::remove_file(p).unwrap();
    }
    assert_eq!(names_in(usual), PROGRAMS);
    assert_eq!(std::fs::read(usual.join(EXE)).unwrap(), f.program);
    is_locked(usual);
    assert!(start_menu().exists() && !desktop().exists());
    assert_eq!(said_there("DisplayName"), NAME);
    assert_eq!(said_there("InstallLocation"), usual.to_string_lossy());
    let exe = usual.join(EXE).display().to_string();
    assert_eq!(
        said_there("UninstallString"),
        format!("\"{exe}\" --uninstall")
    );
    // Another setup replaces it in the same place, whatever folder it is given.
    let args = ["--quiet", "--dir", r"C:\Elsewhere", "--desktop-shortcut"];
    assert_eq!(run(&f.second, &args, &[]).0, 0);
    assert_eq!(names_in(usual), PROGRAMS);
    assert_eq!(std::fs::read(usual.join(EXE)).unwrap(), f.newer);
    assert!(desktop().exists() && !Path::new(r"C:\Elsewhere").exists());
    assert_eq!(run(&f.first, &["--quiet"], &[]).0, 0);
    assert_eq!(std::fs::read(usual.join(EXE)).unwrap(), f.program);
    // An older setup leaves a newer Residue alone.
    let key = format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{NAME}");
    let (k, _) = RegKey::predef(HKEY_LOCAL_MACHINE)
        .create_subkey(key)
        .unwrap();
    let real = said_there("DisplayVersion");
    k.set_value("DisplayVersion", &"9.8.7").unwrap();
    let (code, said) = run(&f.second, &["--quiet"], &[]);
    assert_eq!(code, 1);
    assert!(said.contains("9.8.7"), "{said}");
    assert_eq!(std::fs::read(usual.join(EXE)).unwrap(), f.program);
    k.set_value("DisplayVersion", &real).unwrap();
    // A damaged setup installs nothing.
    let mut bytes = f.setup_of(&f.newer);
    let at = bytes.len() - 100;
    bytes[at] ^= 1;
    let bad = next_to_it.join("Residue-Setup-bad.exe");
    std::fs::write(&bad, bytes).unwrap();
    let (code, said) = run(&bad, &["--quiet"], &[]);
    assert_eq!(code, 1);
    assert!(said.contains("damaged"), "{said}");
}

const STEPS: [&str; 7] = ["folder", "copy", "swap", "placed", "entry", "links", "none"];

fn going_back(f: &Files, usual: &Path) {
    let link = std::fs::read(start_menu()).unwrap();
    let day = said_there("InstallDate");
    for step in &STEPS[..6] {
        let (code, said) = run(&f.second, &["--quiet"], &[("RESIDUE_FAIL_AT", step)]);
        assert_eq!(code, 1, "{step}");
        assert!(said.contains(step), "{said}");
        assert_eq!(names_in(usual), PROGRAMS, "{step}");
        assert_eq!(std::fs::read(usual.join(EXE)).unwrap(), f.program, "{step}");
        assert_eq!(std::fs::read(start_menu()).unwrap(), link, "{step}");
        assert_eq!(said_there("InstallDate"), day, "{step}");
    }
    let (code, _) = run(&usual.join(EXE), &["--uninstall", "--quiet"], &[]);
    assert_eq!(code, 0);
    no_program(usual);
    for step in &STEPS[..6] {
        if *step == "swap" {
            continue; // Nothing to swap with.
        }
        let args = ["--quiet", "--desktop-shortcut"];
        let (code, _) = run(&f.first, &args, &[("RESIDUE_FAIL_AT", step)]);
        assert_eq!(code, 1, "{step}");
        no_program(usual);
    }
    // Another program makes a link of the empty folder above, right after setup looked at it.
    let above = var("ProgramData").join("ResidueTest-above");
    let (dir, to) = (above.join(NAME), var("TEMP").join("residue-led-to"));
    for d in [&above, &to] {
        std::fs::create_dir_all(d).unwrap();
    }
    let args = ["--quiet", "--dir", dir.to_str().unwrap()];
    let swap = [("RESIDUE_SWAP_ABOVE", to.to_str().unwrap())];
    let (code, said) = run(&f.first, &args, &swap);
    let is_link = std::fs::symlink_metadata(&above).unwrap().is_symlink();
    assert!(code == 1 && is_link, "{code}: {said}");
    assert!(names_in(&to).is_empty());
    no_program(usual);
    std::fs::remove_dir(&above).unwrap();
    std::fs::remove_dir(&to).unwrap();
}

fn updating(f: &Files, usual: &Path) {
    assert_eq!(run(&f.first, &["--quiet"], &[]).0, 0);
    let exe = usual.join(EXE);
    let web = GitHub::new();
    let feed = web.base.clone();
    let update = |more: &[(&str, &str)]| {
        let env = [&[("RESIDUE_TEST_FEED", feed.as_str())], more].concat();
        run(&exe, &["--update", "--quiet"], &env)
    };
    // No release yet.
    assert_eq!(update(&[]).0, 1);
    let setup = f.setup_of(&f.newer);
    // A download that was changed, or cut off.
    let mut wrong = setup.clone();
    wrong[5000] ^= 1;
    for sent in [&wrong[..], &setup[..setup.len() / 2]] {
        web.publish(&setup, sent);
        let (code, said) = update(&[]);
        assert_eq!(code, 1, "{said}");
        assert_eq!(names_in(usual), PROGRAMS);
        assert_eq!(std::fs::read(&exe).unwrap(), f.program);
    }
    web.publish(&setup, &setup);
    for step in ["copy", "swap", "links"] {
        assert_eq!(update(&[("RESIDUE_FAIL_AT", step)]).0, 1);
        assert_eq!(names_in(usual).len(), 2, "{step}: {:?}", names_in(usual));
        assert_eq!(std::fs::read(&exe).unwrap(), f.program, "{step}");
    }
    let (code, said) = update(&[("RESIDUE_USE_HELPER", "1")]);
    assert_eq!((code, said.as_str()), (0, ""));
    assert_eq!(std::fs::read(&exe).unwrap(), f.newer);
    println!("after the update: {:?}", names_in(usual));
    is_locked(usual);
    // The old program ran during the update; the next setup or start clears it up.
    assert_eq!(run(&f.second, &["--quiet"], &[]).0, 0);
    assert_eq!(names_in(usual), PROGRAMS);
}

/// Setup and uninstall ask a Residue that is open to close, and it really ends.
fn closing_an_open_one(f: &Files, usual: &Path) {
    let exe = usual.join(EXE);
    let open = || {
        let app = Command::new(&exe).spawn().unwrap();
        let ask = format!("(Get-Process -Id {}).MainWindowTitle", app.id());
        let start = Instant::now();
        while powershell(&ask) != NAME {
            assert!(start.elapsed() < Duration::from_secs(60), "no window");
        }
        app
    };
    let ended = |mut app: std::process::Child, what: &str| {
        let status = app.try_wait().unwrap();
        println!("{what}: the open one ended with {status:?}");
        let _ = app.kill();
        assert!(status.is_some_and(|s| s.success()), "{what}");
    };
    let app = open();
    let (code, said) = run(&f.first, &["--quiet"], &[]);
    ended(app, "update");
    assert_eq!((code, said.as_str()), (0, ""));
    assert_eq!(std::fs::read(&exe).unwrap(), f.program);
    let app = open();
    let (code, said) = run(&exe, &["--uninstall", "--quiet"], &[]);
    ended(app, "uninstall");
    assert_eq!((code, said.as_str()), (0, ""));
    no_program(usual);
    assert_eq!(run(&f.second, &["--quiet"], &[]).0, 0);
}

/// The service that records apps comes, stays over updates and goes with Residue.
fn with_the_recorder(f: &Files, usual: &Path) {
    let runs = || own::records_apps() == State::On { runs: true };
    assert_eq!(own::records_apps(), State::Off, "nobody asked for it");
    let args = ["--quiet", "--record-apps"];
    let helper = [("RESIDUE_USE_HELPER", "1")];
    let (code, said) = run(&f.first, &args, &helper);
    assert_eq!((code, said.as_str()), (0, ""));
    assert!(runs());
    // An update that fails in the middle leaves it as it was.
    let (code, _) = run(&f.second, &["--quiet"], &[("RESIDUE_FAIL_AT", "placed")]);
    assert_eq!(code, 1);
    assert!(runs());
    assert_eq!(names_in(usual), PROGRAMS);
    // A newer one takes its place, also one with another recorder.
    let changed = [&f.recorder[..], b"a newer recorder"].concat();
    let third = f.first.with_file_name("Residue-Setup-3.exe");
    let packed = release::pack(release::Packed {
        program: &f.program,
        recorder: &changed,
    });
    std::fs::write(&third, packed).unwrap();
    assert_eq!(run(&third, &["--quiet"], &helper).0, 0);
    assert!(runs());
    assert_eq!(std::fs::read(usual.join(RECORDER)).unwrap(), changed);
    assert_eq!(names_in(usual), PROGRAMS);
    // Off and on again.
    assert_eq!(run(&f.first, &["--quiet", "--no-record-apps"], &[]).0, 0);
    assert_eq!(own::records_apps(), State::Off);
    assert_eq!(run(&f.first, &args, &[]).0, 0);
    assert!(runs());
    let args = ["--uninstall", "--quiet", "--remove-data"];
    let (code, said) = run(&usual.join(EXE), &args, &helper);
    assert_eq!((code, said.as_str()), (0, ""));
    assert_eq!(own::records_apps(), State::Off);
    no_program(usual);
    no_data();
    assert_eq!(run(&f.first, &["--quiet"], &[]).0, 0);
    assert_eq!(own::records_apps(), State::Off);
}

fn keeping_and_removing(f: &Files, usual: &Path) {
    let exe = usual.join(EXE);
    let data = var("LOCALAPPDATA").join(NAME);
    let folders = fill_quarantine();
    assert_eq!(held(), 2);
    // A copy can't go where it would be deleted with Residue.
    let list = Engine::new().list();
    let record = list
        .iter()
        .find_map(|e| match e {
            Entry::Removal(r) => r.records.iter().find(|m| m.scope == Scope::User),
            Entry::Damaged { .. } => None,
        })
        .unwrap();
    let items: Vec<u32> = record.held().map(|i| i.n).collect();
    let copy = |to: &Path| Engine::new().save_copy(Scope::User, &record.batch, Some(&items), to);
    for inside in [data.clone(), data.join("quarantine")] {
        let no = copy(&inside).unwrap_err().to_string();
        assert!(no.contains("belongs to Residue"), "{no}");
    }
    let elsewhere = f.portable.parent().unwrap().join("copies");
    std::fs::create_dir_all(&elsewhere).unwrap();
    assert_eq!(copy(&elsewhere).unwrap(), (1, 0));
    // Removing data is refused while something is in Quarantine.
    let (code, said) = run(&exe, &["--uninstall", "--quiet", "--remove-data"], &[]);
    assert_eq!(code, 1);
    assert!(said.contains("Quarantine"), "{said}");
    assert!(exe.exists() && entry().is_some());
    assert_eq!(held(), 2);
    // Without a word about data, all of it stays.
    assert_eq!(run(&exe, &["--uninstall", "--quiet"], &[]).0, 0);
    no_program(usual);
    assert_eq!(held(), 2);
    assert!(data.join("history.json").exists());
    // Installed again, it still has them, and gives them back when asked to.
    assert_eq!(run(&f.first, &["--quiet"], &[]).0, 0);
    let args = [
        "--uninstall",
        "--quiet",
        "--remove-data",
        "--restore-quarantine",
    ];
    let (code, said) = run(&exe, &args, &[("RESIDUE_USE_HELPER", "1")]);
    assert_eq!((code, said.as_str()), (0, ""));
    no_program(usual);
    no_data();
    for d in &folders {
        assert_eq!(std::fs::read(d.join("notes.dat")).unwrap(), b"keep me");
    }
    // One that can't go back keeps Residue there, with everything else.
    assert_eq!(run(&f.first, &["--quiet"], &[]).0, 0);
    fill_quarantine();
    std::fs::create_dir_all(&folders[1]).unwrap();
    std::fs::write(folders[1].join("other.txt"), b"in the way").unwrap();
    let (code, said) = run(&exe, &args, &[]);
    assert_eq!(code, 1);
    assert!(said.contains("couldn't be restored"), "{said}");
    assert!(exe.exists() && entry().is_some());
    // The person's own items wait for those for everyone, which they can need.
    assert_eq!(held(), 2);
    assert!(!folders[0].exists());
    std::fs::remove_dir_all(&folders[1]).unwrap();
    let args = [
        "--uninstall",
        "--quiet",
        "--remove-data",
        "--delete-quarantine",
    ];
    assert_eq!(run(&exe, &args, &[]).0, 0);
    no_program(usual);
    no_data();
    assert!(!folders[1].exists());
    // What tells Residue's own records of apps from others is data too.
    let seals = format!(r"SOFTWARE\{NAME}\Records");
    let seals = || RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(&seals);
    assert_eq!(run(&f.first, &["--quiet"], &[]).0, 0);
    let key = format!(r"SOFTWARE\{NAME}\Records");
    let (key, _) = RegKey::predef(HKEY_LOCAL_MACHINE)
        .create_subkey(key)
        .unwrap();
    key.set_value("S-1-5-21-1 orbit.json", &"00").unwrap();
    drop(key);
    assert_eq!(run(&exe, &["--uninstall", "--quiet"], &[]).0, 0);
    no_program(usual);
    assert!(seals().is_ok());
    // Only one at a time changes the program's folder.
    assert_eq!(run(&f.first, &["--quiet"], &[]).0, 0);
    let busy = std::fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .share_mode(0)
        .open(usual.join("setup.lock"))
        .unwrap();
    for (program, args) in [
        (&f.first, &["--quiet"][..]),
        (&exe, &["--uninstall", "--quiet"]),
    ] {
        let (code, said) = run(program, args, &[]);
        assert_eq!(code, 1);
        assert!(said.contains("already"), "{said}");
        assert!(exe.exists() && entry().is_some());
    }
    drop(busy);
    assert_eq!(run(&f.first, &["--quiet"], &[]).0, 0);
    let args = ["--uninstall", "--quiet", "--remove-data"];
    assert_eq!(run(&exe, &args, &[]).0, 0);
    no_program(usual);
    no_data();
    assert!(seals().is_err());
}

fn a_portable_one(f: &Files) {
    fill_quarantine();
    // A copy that an older Residue put in its own folder.
    let data = var("LOCALAPPDATA").join(NAME);
    let copy = data.join("Residue 20261227-101500-7f3a");
    std::fs::create_dir_all(&copy).unwrap();
    std::fs::write(copy.join("letter.txt"), b"keep me").unwrap();
    let args = [
        "--uninstall",
        "--quiet",
        "--remove-data",
        "--delete-quarantine",
    ];
    let (code, said) = run(&f.portable, &args, &[("RESIDUE_USE_HELPER", "1")]);
    assert_eq!((code, said.as_str()), (0, ""));
    gone_soon(&f.portable);
    assert_eq!(names_in(&data), ["Residue 20261227-101500-7f3a"]);
    assert_eq!(std::fs::read(copy.join("letter.txt")).unwrap(), b"keep me");
    std::fs::remove_dir_all(&data).unwrap();
    no_data();
}

fn another_drive(f: &Files, temp: &Path, usual: &Path) {
    let disk = temp.join("drive.vhd");
    let part = |script: &str| {
        let file = temp.join("disk.txt");
        std::fs::write(&file, script).unwrap();
        let out = Command::new("diskpart")
            .arg("/s")
            .arg(&file)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(out.status.success(), "{text}");
    };
    let select = format!("select vdisk file=\"{}\"\n", disk.display());
    part(&format!(
        "create vdisk file=\"{}\" maximum=700 type=expandable\n{select}attach vdisk\n\
         create partition primary size=500\nformat fs=ntfs quick label=Second\nassign letter=R\n\
         create partition primary\nformat fs=exfat quick label=Third\nassign letter=S\n",
        disk.display()
    ));
    let second = PathBuf::from(format!(r"R:\{NAME}"));
    let place = |chosen: &str| own::place_in(chosen);
    // Windows calls both fixed. A file that is opened as a disk can be closed again.
    let view = residue_winsys::WindowsView::new();
    let kind = |path: &str| SystemView::drive_kind(&view, path);
    assert_eq!(kind(r"R:\Orbit"), DriveKind::Removable);
    assert_eq!(kind(&f.first.to_string_lossy()), DriveKind::Fixed);
    println!("R: {:?}\nS: {:?}", place(r"R:\"), place(r"S:\"));
    assert!(place(r"S:\").unwrap_err().to_string().contains("exFAT"));
    assert!(place(r"Q:\Apps")
        .unwrap_err()
        .to_string()
        .contains("isn't connected"));
    assert!(place(r"\\localhost\C$\Apps").is_err());
    // Many drives let everyone change the folders on them, so Residue goes next to such
    // a folder.
    std::fs::create_dir(r"R:\Apps").unwrap();
    let grant = [r"R:\Apps", "/grant", "*S-1-5-11:(OI)(CI)M"];
    for args in [&[r"R:\"][..], &[r"R:\Apps"], &grant] {
        let o = Command::new("icacls").args(args).output().unwrap();
        println!("{}", String::from_utf8_lossy(&o.stdout));
        assert!(o.status.success());
    }
    let p = place(r"R:\Apps").unwrap();
    assert_eq!(Path::new(&p.dir), second);
    assert!(p.note.unwrap().contains(r"R:\Apps"));
    // Someone else's files are in the way.
    std::fs::create_dir(&second).unwrap();
    std::fs::write(second.join("mine.txt"), b"x").unwrap();
    assert!(place(r"R:\")
        .unwrap_err()
        .to_string()
        .contains("other files"));
    assert_eq!(run(&f.first, &["--quiet", "--dir", r"R:\"], &[]).0, 1);
    assert_eq!(names_in(&second), ["mine.txt"]);
    assert!(entry().is_none());
    std::fs::remove_file(second.join("mine.txt")).unwrap();
    // An empty folder that anyone can change is replaced by a locked one.
    assert_eq!(run(&f.first, &["--quiet", "--dir", r"R:\"], &[]).0, 0);
    assert_eq!(names_in(&second), PROGRAMS);
    is_locked(&second);
    assert!(!usual.exists());
    assert_eq!(said_there("InstallLocation"), second.to_string_lossy());
    // Updates and removal follow it there.
    let web = GitHub::new();
    let setup = f.setup_of(&f.newer);
    web.publish(&setup, &setup);
    let feed = [("RESIDUE_TEST_FEED", web.base.as_str())];
    assert_eq!(run(&second.join(EXE), &["--update", "--quiet"], &feed).0, 0);
    assert_eq!(std::fs::read(second.join(EXE)).unwrap(), f.newer);
    // Files that someone put there later stay, and so does their folder.
    std::fs::write(second.join("mine.txt"), b"x").unwrap();
    let args = ["--uninstall", "--quiet", "--remove-data"];
    assert_eq!(run(&second.join(EXE), &args, &[]).0, 0);
    gone_soon(&second.join(EXE));
    assert!(entry().is_none());
    no_data();
    let start = Instant::now();
    while names_in(&second) != ["mine.txt"] {
        assert!(start.elapsed().as_secs() < 40, "{:?}", names_in(&second));
        std::thread::sleep(Duration::from_millis(200));
    }
    std::fs::remove_dir_all(&second).unwrap();
    // The drive is gone: Windows still lists Residue, and a setup installs a new one.
    assert_eq!(run(&f.first, &["--quiet", "--dir", r"R:\"], &[]).0, 0);
    assert!(second.join(EXE).exists());
    let unplug = format!(
        "Dismount-DiskImage -ImagePath '{}' 2>&1; exit 0",
        disk.display()
    );
    println!("{}", powershell(&unplug));
    if Path::new(r"R:\").exists() {
        // Without its letter it is just as gone.
        let o = Command::new("mountvol").args(["R:", "/D"]).output();
        println!("{o:?}");
    }
    assert!(!Path::new(r"R:\").exists());
    assert!(own::installed().is_some_and(|i| !i.is_there() && !i.drive_is_there()));
    assert_eq!(run(&f.first, &["--quiet"], &[]).0, 0);
    assert_eq!(said_there("InstallLocation"), usual.to_string_lossy());
    assert_eq!(run(&usual.join(EXE), &args, &[]).0, 0);
    no_program(usual);
    no_data();
}
