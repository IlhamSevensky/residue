//! Install recording end to end: made-up installers (Inno Setup and Windows
//! Installer), the real program and its listener. It installs and uninstalls on
//! the machine it runs on, so it only runs where `RESIDUE_PLANT_TESTS=1` is set
//! (CI), and only where both installer compilers are there.
#![cfg(windows)]

mod common;

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, MutexGuard};

use common::*;
use serde_json::Value;
use winreg::enums::HKEY_LOCAL_MACHINE;
use winreg::RegKey;

fn one_at_a_time() -> MutexGuard<'static, ()> {
    static M: Mutex<()> = Mutex::new(());
    M.lock().unwrap_or_else(|e| e.into_inner())
}

/// A recording that runs until `finish`.
struct Running {
    child: Child,
    out: BufReader<std::process::ChildStdout>,
}

impl Running {
    fn start(args: &[&str]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_residue"))
            .arg("record")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let out = BufReader::new(child.stdout.take().unwrap());
        let mut r = Running { child, out };
        loop {
            let mut line = String::new();
            assert!(
                r.out.read_line(&mut line).unwrap() > 0,
                "record ended early"
            );
            if line.starts_with("Press Enter") {
                return r;
            }
        }
    }
    fn finish(mut self) -> String {
        self.child.stdin.take().unwrap().write_all(b"\r\n").unwrap();
        let mut said = String::new();
        std::io::Read::read_to_string(&mut self.out, &mut said).unwrap();
        self.child.wait().unwrap();
        eprintln!("> record\n{said}");
        said
    }
}

/// The finding of a new scan about the path that ends with `what`.
fn scanned(what: &str) -> Option<Value> {
    let out = PathBuf::from(r"C:\ResidueRecordTest\scan.json");
    residue(&["scan", "--out", &out.display().to_string()]);
    let v: Value = serde_json::from_str(&std::fs::read_to_string(out).unwrap()).unwrap();
    let hit = |f: &&Value| {
        let p = f["target"]["path"].as_str();
        p.is_some_and(|p| p.ends_with(what))
    };
    v["findings"].as_array()?.iter().find(hit).cloned()
}

#[test]
fn an_install_for_everyone_and_its_update() {
    let Some(dir) = installers() else { return };
    let _one = one_at_a_time();
    clean();
    let app = env("ProgramFiles").join("Residue Test Harbor");
    let first_run = env("APPDATA").join("ZqFirstRun");
    let noise = env("ProgramData").join("ZqNoise");
    let setup = |v: &str| {
        dir.join(format!(r"out\harbor-{v}.exe"))
            .display()
            .to_string()
    };
    let args = format!("{SILENT} /ALLUSERS");

    let r = Running::start(&[&setup("1.0"), "--use-helper", "--args", &args]);
    // Another program makes a folder in the meantime.
    std::fs::create_dir_all(&noise).unwrap();
    wait_for(&app.join("unins000.exe"));
    std::thread::sleep(std::time::Duration::from_secs(3));
    // The user opens the app for the first time.
    run(
        app.join("harbor.exe"),
        &["/c", "mkdir", &first_run.display().to_string()],
    );
    assert!(first_run.exists());
    let said = r.finish();
    assert!(said.contains("from other programs were left out"), "{said}");

    let rec = record_of("Residue Test Harbor").expect("no record");
    assert_eq!(rec["app"]["id"], "HKLM:64:ResidueTestHarbor_is1");
    assert_eq!(rec["installs"][0]["complete"], true, "{}", rec["not_read"]);
    for what in [
        r"Program Files\Residue Test Harbor",
        "ResidueTestSailor",
        "ZqFirstRun",
        "Residue Test Harbor Works",
        r"WOW6432Node\Residue Test Harbor 32",
        "ResidueTest.Harbor",
        "ResidueTestHarbor_is1",
        "Residue Test Harbor.lnk",
    ] {
        let w = why(&rec, "items", what).unwrap_or_else(|| panic!("{what} missing: {rec:#}"));
        assert!(
            w.contains(&"created_during_install".to_string()),
            "{what}: {w:?}"
        );
    }
    for what in [r"CurrentVersion\Run", "ResidueTestHarborTask"] {
        let w = why(&rec, "items", what).unwrap_or_else(|| panic!("{what} missing: {rec:#}"));
        assert!(
            w.contains(&"linked_during_install".to_string()),
            "{what}: {w:?}"
        );
    }
    assert!(!rec.to_string().contains("ZqNoise"), "{rec:#}");

    // An update adds one folder, and the first recording stays.
    residue(&["record", &setup("2.0"), "--until-done", "--args", &args]);
    let rec = record_of("Residue Test Harbor").unwrap();
    assert_eq!(rec["installs"].as_array().unwrap().len(), 2);
    assert_eq!(rec["app"]["version"], "2.0");
    assert!(why(&rec, "items", "ResidueTestSailor2").is_some());
    assert!(why(&rec, "items", "ZqFirstRun").is_some());
    assert!(residue(&["recordings"]).contains("\n  Installed"));

    // The same version once more: still the same app.
    residue(&["record", &setup("2.0"), "--until-done", "--args", &args]);
    let rec = record_of("Residue Test Harbor").unwrap();
    assert_eq!(rec["app"]["id"], "HKLM:64:ResidueTestHarbor_is1");
    assert_eq!(rec["installs"].as_array().unwrap().len(), 3);

    // A scan knows whose folder it is now, though its name says nothing.
    assert!(scanned("ZqFirstRun").is_none());
    let what = residue(&["uninstall", "HKLM:64:ResidueTestHarbor_is1", "--show"]);
    assert!(what.contains("ZqFirstRun"), "{what}");

    uninstall_harbor(&app);
    assert!(residue(&["recordings"]).contains("No longer installed"));
    let f = scanned("ZqFirstRun").expect("not found by the scan");
    // Its name says nothing, so others may use it too.
    assert_eq!(f["class"], "weak", "{f:#}");
    let verdict = f["verdict"].as_str().unwrap();
    assert!(verdict.contains("doesn't say whose it is"), "{f:#}");
    assert_eq!(f["would_preselect"], false, "{f:#}");
    assert!(f.to_string().contains("created_during_install"), "{f:#}");
    residue(&[
        "remove",
        r"C:\ResidueRecordTest\scan.json",
        f["id"].as_str().unwrap(),
    ]);
    assert!(!first_run.exists(), "should be in quarantine");

    residue(&["forget", "HKLM:64:ResidueTestHarbor_is1"]);
    assert!(record_of("Residue Test Harbor").is_none());
    assert!(noise.exists(), "forgetting must not touch anything");
    std::fs::remove_dir_all(&noise).unwrap();
    for f in ["ResidueTestSailor", "ResidueTestSailor2"] {
        let _ = std::fs::remove_dir_all(env("ProgramData").join(f));
    }
}

#[test]
fn an_install_for_one_user_without_permission_to_listen() {
    let Some(dir) = installers() else { return };
    let _one = one_at_a_time();
    clean();
    let setup = dir.join(r"out\harbor-1.0.exe").display().to_string();
    let args = format!("{SILENT} /CURRENTUSER");
    residue(&[
        "record",
        &setup,
        "--without-admin",
        "--until-done",
        "--args",
        &args,
    ]);
    let rec = record_of("Residue Test Harbor").expect("no record");
    assert_eq!(rec["app"]["id"], "HKCU:64:ResidueTestHarbor_is1");
    assert_eq!(rec["app"]["all_users"], false);
    assert_eq!(rec["installs"][0]["complete"], false);
    // Its own line in Installed apps names its folder, and that leads to more.
    assert_eq!(
        why(&rec, "items", r"Programs\Residue Test Harbor").unwrap(),
        ["install_folder"]
    );
    assert_eq!(
        why(&rec, "items", "Residue Test Harbor.lnk").unwrap(),
        ["linked_during_install"]
    );
    assert_eq!(
        why(&rec, "items", "Residue Test Harbor Works").unwrap(),
        ["appeared_during_install", "named_after_app"]
    );
    // Nobody saw who made this one.
    assert!(why(&rec, "items", "ResidueTestSailor").is_none(), "{rec:#}");
    assert_eq!(
        why(&rec, "unconfirmed", "ResidueTestSailor").unwrap(),
        ["appeared_during_install"]
    );
    uninstall_harbor(&env("LOCALAPPDATA").join(r"Programs\Residue Test Harbor"));
    residue(&["forget", "HKCU:64:ResidueTestHarbor_is1"]);
    let _ = std::fs::remove_dir_all(env("APPDATA").join("ResidueTestSailor"));
}

#[test]
fn windows_installer_alone_and_together_with_another_one() {
    let Some(dir) = installers() else { return };
    let _one = one_at_a_time();
    clean();
    let msi = dir.join("vale.msi").display().to_string();
    let folder = r"Program Files\Residue Test Vale";
    for busy in [false, true] {
        // What could be another setup, should this one not be told apart.
        for (pid, up, image) in residue_winsys::processes() {
            let sign = residue_watch::sign::of(&image, "", r"C:\Windows");
            if let Some(sign) = sign {
                println!("{pid} of {up}: {image} ({sign:?})");
            }
        }
        let r = Running::start(&[&msi, "--args", "/qn"]);
        if busy {
            // Another program uses Windows Installer at the same time.
            run(
                "msiexec",
                &["/x", "{6B1A44E0-6E1D-4D0C-9B6E-6B0C0D0E5AFF}", "/qn"],
            );
        }
        wait_for(&env("ProgramFiles").join(r"Residue Test Vale\vale.exe"));
        std::thread::sleep(std::time::Duration::from_secs(4));
        r.finish();
        let rec = record_of("Residue Test Vale").expect("no record");
        assert_eq!(rec["app"]["source"], "windows_installer");
        if busy {
            assert_eq!(
                why(&rec, "items", folder).unwrap(),
                ["appeared_during_install", "named_after_app"],
                "{rec:#}"
            );
            assert!(rec["not_read"].to_string().contains("Another installation"));
        } else {
            assert_eq!(
                why(&rec, "items", folder).unwrap(),
                ["created_during_install"]
            );
            assert_eq!(
                why(&rec, "items", "Residue Test Vale Works").unwrap(),
                ["created_during_install"]
            );
            assert_eq!(
                why(&rec, "items", "ResidueTestValeSvc").unwrap(),
                ["linked_during_install"]
            );
        }
        run("msiexec", &["/x", &msi, "/qn"]);
        residue(&["forget", rec["app"]["id"].as_str().unwrap()]);
    }
}

#[test]
fn a_recording_that_was_cut_off_can_be_finished() {
    let Some(dir) = installers() else { return };
    let _one = one_at_a_time();
    clean();
    let app = env("ProgramFiles").join("Residue Test Harbor");
    let setup = dir.join(r"out\harbor-1.0.exe").display().to_string();
    let args = format!("{SILENT} /ALLUSERS");
    let mut r = Running::start(&[&setup, "--use-helper", "--args", &args]);
    wait_for(&app.join("unins000.exe"));
    std::thread::sleep(std::time::Duration::from_secs(2));
    r.child.kill().unwrap();
    r.child.wait().unwrap();
    // The listener notices that nobody listens to it any more.
    std::thread::sleep(std::time::Duration::from_secs(3));
    let sessions = run("logman", &["query", "-ets"]);
    assert!(!sessions.contains("Residue"), "{sessions}");
    assert!(residue(&["record", &setup]).contains("interrupted"));
    residue(&["record", "--finish"]);
    let rec = record_of("Residue Test Harbor").expect("no record");
    assert_eq!(rec["installs"][0]["complete"], false);
    assert!(rec["not_read"].to_string().contains("Residue was closed"));
    assert!(why(&rec, "items", r"Program Files\Residue Test Harbor").is_some());
    uninstall_harbor(&app);
    residue(&["forget", "HKLM:64:ResidueTestHarbor_is1"]);
    let _ = std::fs::remove_dir_all(env("ProgramData").join("ResidueTestSailor"));
    let _ =
        RegKey::predef(HKEY_LOCAL_MACHINE).delete_subkey_all(r"SOFTWARE\Residue Test Harbor Works");
}
