//! Removal end to end with the real program and its administrator helper, on
//! made-up leftovers: scan, remove, look, restore, delete. It changes the machine,
//! so it only runs where `RESIDUE_PLANT_TESTS=1` is set (CI).
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use winreg::enums::*;
use winreg::RegKey;

const GONE: &str = r"C:\ResidueRemovalGone";
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const UNINSTALL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\ResidueRemovalQx";
const SERVICE: &str = "ResidueRemovalQxSvc";
const TASK: &str = r"\ResidueRemovalQx\Updater";

fn env(n: &str) -> PathBuf {
    PathBuf::from(std::env::var(n).unwrap())
}

// Named unlike the entries above, which would otherwise claim them.
fn user_folder() -> PathBuf {
    env("LOCALAPPDATA").join("ZqPlumeData")
}

fn machine_folder() -> PathBuf {
    env("ProgramData").join("ZqPlumeShared")
}

fn sh(cmd: &str, args: &[&str]) -> Output {
    Command::new(cmd).args(args).output().unwrap()
}

fn plant() {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let (run, _) = hkcu.create_subkey(RUN).unwrap();
    run.set_value("ResidueRemovalQx", &format!(r#""{GONE}\tray.exe" /min"#))
        .unwrap();
    let (u, _) = hklm
        .create_subkey_with_flags(UNINSTALL, KEY_ALL_ACCESS | KEY_WOW64_64KEY)
        .unwrap();
    u.set_value("DisplayName", &"Residue Removal Qx").unwrap();
    u.set_value("UninstallString", &format!(r"{GONE}\unins000.exe"))
        .unwrap();
    u.set_value("InstallLocation", &GONE).unwrap();
    for f in [user_folder(), machine_folder()] {
        std::fs::create_dir_all(f.join("saves")).unwrap();
        std::fs::write(f.join("saves").join("slot1.sav"), b"level 7").unwrap();
    }
    let svc = sh(
        "sc",
        &[
            "create",
            SERVICE,
            "start=",
            "demand",
            "binPath=",
            &format!(r"{GONE}\svc.exe"),
        ],
    );
    assert!(svc.status.success());
    let task = sh(
        "schtasks",
        &[
            "/create",
            "/f",
            "/tn",
            TASK,
            "/sc",
            "daily",
            "/st",
            "09:00",
            "/tr",
            &format!(r"{GONE}\up.exe"),
        ],
    );
    assert!(task.status.success());
}

struct Cleanup;
impl Drop for Cleanup {
    fn drop(&mut self) {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        if let Ok(k) = hkcu.open_subkey_with_flags(RUN, KEY_SET_VALUE) {
            let _ = k.delete_value("ResidueRemovalQx");
        }
        let _ = RegKey::predef(HKEY_LOCAL_MACHINE).delete_subkey_all(UNINSTALL);
        let _ = std::fs::remove_dir_all(user_folder());
        let _ = std::fs::remove_dir_all(machine_folder());
        sh("sc", &["delete", SERVICE]);
        sh("schtasks", &["/delete", "/f", "/tn", TASK]);
    }
}

fn residue(args: &[&str], crash_at: Option<&str>) -> (Option<i32>, String) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_residue"));
    c.args(args);
    if let Some(at) = crash_at {
        c.env("RESIDUE_CRASH_AT", at);
    }
    let o = c.output().unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    println!("> residue {args:?}\n{text}");
    (o.status.code(), text)
}

/// Scans and returns the report's path and the ids of the planted items.
fn scan(name: &str) -> (String, Vec<(String, String)>) {
    let out = std::env::temp_dir().join(format!("residue-removal-{name}.json"));
    let out = out.to_str().unwrap().to_string();
    assert_eq!(residue_quiet(&["scan", "--out", &out]), Some(0));
    let r: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    let mine = r["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| {
            let t = f["target"].to_string();
            t.contains("ResidueRemovalQx") || t.contains("ZqPlume")
        })
        .map(|f| (f["id"].as_str().unwrap().into(), f["target"].to_string()))
        .collect();
    (out, mine)
}

fn residue_quiet(args: &[&str]) -> Option<i32> {
    Command::new(env!("CARGO_BIN_EXE_residue"))
        .args(args)
        .output()
        .unwrap()
        .status
        .code()
}

/// What is there of the planted items: startup value, uninstall key, service,
/// task, and the two folders with their file.
fn there() -> [bool; 6] {
    let file =
        |f: &Path| std::fs::read(f.join("saves").join("slot1.sav")).is_ok_and(|b| b == b"level 7");
    [
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(RUN)
            .and_then(|k| k.get_value::<String, _>("ResidueRemovalQx"))
            .is_ok(),
        RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey(UNINSTALL)
            .is_ok(),
        sh("sc", &["qc", SERVICE]).status.success(),
        sh("schtasks", &["/query", "/tn", TASK]).status.success(),
        file(&user_folder()),
        file(&machine_folder()),
    ]
}

fn group(text: &str) -> String {
    text.lines()
        .find_map(|l| l.strip_prefix("In quarantine as "))
        .unwrap()
        .trim()
        .to_string()
}

#[test]
fn leftovers_are_removed_restored_and_deleted() {
    if std::env::var("RESIDUE_PLANT_TESTS").as_deref() != Ok("1") {
        eprintln!("skipped: set RESIDUE_PLANT_TESTS=1 to run");
        return;
    }
    let _cleanup = Cleanup;
    plant();

    // Through the administrator helper, then in one elevated program.
    for helper in [true, false] {
        let extra: &[&str] = if helper { &["--use-helper"] } else { &[] };
        let (report, mine) = scan("round");
        println!("{mine:#?}");
        assert_eq!(mine.len(), 6, "{mine:#?}");
        let mut args = vec!["remove", &report];
        args.extend(mine.iter().map(|(id, _)| id.as_str()));
        args.extend(extra);
        let (code, text) = residue(&args, None);
        assert_eq!(code, Some(0), "{text}");
        assert_eq!(there(), [false; 6]);
        // The scan has nothing left to say about them.
        assert_eq!(scan("after").1, vec![]);
        let g = group(&text);
        let (_, list) = residue(&["quarantine"], None);
        assert!(list.contains(&g) && list.contains("machine:4"), "{list}");

        // One item, then the rest.
        let mut args = vec!["restore", &g, "user:1"];
        args.extend(extra);
        assert_eq!(residue(&args, None).0, Some(0));
        assert_eq!(there(), [true, false, false, false, false, false]);
        let mut args = vec!["restore", &g];
        args.extend(extra);
        assert_eq!(residue(&args, None).0, Some(0));
        assert_eq!(there(), [true; 6]);
        assert!(!residue(&["quarantine"], None).1.contains(&g));
    }

    // Something changed since the scan: that item stays, the others go.
    let (report, mine) = scan("changed");
    std::fs::write(user_folder().join("new.txt"), b"new").unwrap();
    let pick = |needle: &str| {
        mine.iter()
            .find(|(_, t)| t.contains(needle))
            .map(|(id, _)| id.clone())
            .unwrap()
    };
    let (data, shared) = (pick("ZqPlumeData"), pick("ZqPlumeShared"));
    let (code, text) = residue(&["remove", &report, &data, &shared, "--use-helper"], None);
    assert_ne!(code, Some(0));
    assert!(text.contains("It changed since the scan"), "{text}");
    assert_eq!(there(), [true, true, true, true, true, false]);
    // Never over something that is there now.
    let g = group(&text);
    std::fs::create_dir(machine_folder()).unwrap();
    let (code, text) = residue(&["restore", &g, "--use-helper"], None);
    assert_ne!(code, Some(0));
    assert!(text.contains("already exists"), "{text}");
    std::fs::remove_dir(machine_folder()).unwrap();
    // Gone for good.
    let (code, _) = residue(&["delete", &g, "--use-helper"], None);
    assert_eq!(code, Some(0));
    assert_ne!(residue(&["restore", &g, "--use-helper"], None).0, Some(0));
    assert!(!there()[5]);

    // The program dies in the middle: nothing is lost, and all of it comes back.
    for at in ["SavedWritten", "RecordWritten", "Taken"] {
        let (report, mine) = scan("crash");
        let id = mine
            .iter()
            .find(|(_, t)| t.contains("ZqPlumeData"))
            .map(|(id, _)| id.clone())
            .unwrap();
        assert_eq!(residue(&["remove", &report, &id], Some(at)).0, Some(99));
        assert_eq!(there()[4], at != "Taken", "{at}");
        let (_, list) = residue(&["quarantine"], None);
        assert!(list.contains("(interrupted)"), "{at}: {list}");
        let g = list
            .lines()
            .find(|l| l.contains("(interrupted)"))
            .and_then(|l| l.split_whitespace().next())
            .unwrap()
            .to_string();
        assert_eq!(residue(&["restore", &g], None).0, Some(0), "{at}");
        assert!(there()[4], "{at}");
        assert!(!residue(&["quarantine"], None).1.contains(&g), "{at}");
    }
}
