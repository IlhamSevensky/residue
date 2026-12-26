//! End-to-end test on a real Windows machine: plants known leftovers in HKCU,
//! runs `residue scan --json`, checks the report, then removes what it planted.
//!
//! It changes the registry of the machine it runs on, so it only runs when
//! `RESIDUE_PLANT_TESTS=1` is set (CI sets it on the throwaway runner).
#![cfg(windows)]

use std::process::Command;

use winreg::enums::*;
use winreg::RegKey;

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
const RUN_NAME: &str = "ResidueTestTray";
const ENTRY: &str = "ResidueTestApp";
const KEPT_ENTRY: &str = "ResidueTestKept";
const TASK: &str = "ResidueTestTask";
const OPEN_WITH: &str = r"Software\Classes\Applications\residuetestviewer.exe";
const FILE_TYPE: &str = r"Software\Classes\ResidueTest.Document";
const VENDOR_KEY: &str = r"Software\ResidueTestVendorZq";

fn leftover_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var("LOCALAPPDATA").unwrap()).join("ResidueTestLeftoverZq")
}
const APP_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\App Paths\residuetestgone.exe";

struct Cleanup;

fn start_menu_link() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var("APPDATA").unwrap())
        .join(r"Microsoft\Windows\Start Menu\Programs\Residue Test Gone.lnk")
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        if let Ok(k) = hkcu.open_subkey_with_flags(RUN, KEY_SET_VALUE) {
            let _ = k.delete_value(RUN_NAME);
        }
        let _ = hkcu.delete_subkey_all(APP_PATH);
        let _ = hkcu.delete_subkey_all(OPEN_WITH);
        let _ = hkcu.delete_subkey_all(FILE_TYPE);
        let _ = hkcu.delete_subkey_all(VENDOR_KEY);
        let _ = std::fs::remove_dir_all(leftover_dir());
        let _ = std::fs::remove_file(start_menu_link());
        let _ = Command::new("schtasks")
            .args(["/Delete", "/TN", TASK, "/F"])
            .status();
        for e in [ENTRY, KEPT_ENTRY] {
            let _ = hkcu.delete_subkey_all(format!(r"{UNINSTALL}\{e}"));
        }
    }
}

#[test]
fn planted_leftovers_are_found() {
    if std::env::var("RESIDUE_PLANT_TESTS").as_deref() != Ok("1") {
        eprintln!("skipped: set RESIDUE_PLANT_TESTS=1 to run");
        return;
    }
    let _cleanup = Cleanup;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let missing_dir = r"C:\ResidueTestGone";
    assert!(!std::path::Path::new(missing_dir).exists());

    let (run, _) = hkcu.create_subkey(RUN).unwrap();
    run.set_value(RUN_NAME, &format!(r#""{missing_dir}\tray.exe" /min"#))
        .unwrap();

    let (entry, _) = hkcu.create_subkey(format!(r"{UNINSTALL}\{ENTRY}")).unwrap();
    entry
        .set_value("DisplayName", &"Residue Test App 1.0")
        .unwrap();
    entry
        .set_value(
            "UninstallString",
            &format!(r#""{missing_dir}\unins000.exe""#),
        )
        .unwrap();
    entry
        .set_value("InstallLocation", &missing_dir.to_string())
        .unwrap();

    // Control: uninstaller missing but the install folder exists, so it is not proof.
    let kept_dir = std::env::temp_dir().join("ResidueTestKept");
    std::fs::create_dir_all(&kept_dir).unwrap();
    let (kept, _) = hkcu
        .create_subkey(format!(r"{UNINSTALL}\{KEPT_ENTRY}"))
        .unwrap();
    kept.set_value("DisplayName", &"Residue Test Kept").unwrap();
    kept.set_value(
        "UninstallString",
        &format!(r"{}\unins000.exe", kept_dir.display()),
    )
    .unwrap();
    kept.set_value("InstallLocation", &kept_dir.display().to_string())
        .unwrap();

    // A Start menu shortcut to a program that is gone, made the way installers do.
    let link = start_menu_link();
    let ps = format!(
        "$s = (New-Object -ComObject WScript.Shell).CreateShortcut('{}'); $s.TargetPath = '{}\\app.exe'; $s.Save()",
        link.display(),
        missing_dir
    );
    let made = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &ps])
        .status()
        .unwrap();
    assert!(
        made.success() && link.exists(),
        "could not make the test shortcut"
    );

    let (app_path, _) = hkcu.create_subkey(APP_PATH).unwrap();
    app_path
        .set_value("", &format!(r"{missing_dir}\app.exe"))
        .unwrap();

    // Weak: a folder and a settings key that no app claims.
    std::fs::create_dir_all(leftover_dir()).unwrap();
    std::fs::write(leftover_dir().join("settings.ini"), "x=1").unwrap();
    let (vendor, _) = hkcu.create_subkey(VENDOR_KEY).unwrap();
    vendor.set_value("Theme", &"dark").unwrap();

    // An "Open with" entry for a program that is gone.
    let (open, _) = hkcu
        .create_subkey(format!(r"{OPEN_WITH}\shell\open\command"))
        .unwrap();
    open.set_value("", &format!(r#""{missing_dir}\viewer.exe" "%1""#))
        .unwrap();

    // A file type that opens with a program that is gone.
    let (ft, _) = hkcu
        .create_subkey(format!(r"{FILE_TYPE}\shell\open\command"))
        .unwrap();
    ft.set_value("", &format!(r#""{missing_dir}\editor.exe" "%1""#))
        .unwrap();

    // A scheduled task that starts a program that is gone.
    let made = Command::new("schtasks")
        .args([
            "/Create", "/TN", TASK, "/SC", "ONCE", "/ST", "23:59", "/F", "/TR",
        ])
        .arg(format!(r"{missing_dir}\task.exe"))
        .status()
        .unwrap();
    assert!(made.success(), "could not make the test task");

    let out = std::env::temp_dir().join("residue-planted-report.json");
    let status = Command::new(env!("CARGO_BIN_EXE_residue"))
        .args(["scan", "--out"])
        .arg(&out)
        .status()
        .unwrap();
    assert!(status.success());
    let report: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    let findings = report["findings"].as_array().unwrap();
    let find = |needle: &str| {
        findings
            .iter()
            .find(|f| f["target"].to_string().contains(needle))
            .cloned()
    };

    let run_f = find(RUN_NAME).expect("planted Run value not found");
    assert_eq!(run_f["class"], "proof");
    assert_eq!(run_f["would_preselect"], true);

    let entry_f = find(ENTRY).expect("planted Uninstall entry not found");
    assert_eq!(entry_f["class"], "proof");
    assert_eq!(entry_f["app_guess"], "Residue Test App");

    for (needle, kind) in [
        ("Residue Test Gone.lnk", "shortcut"),
        (TASK, "task"),
        ("residuetestgone.exe", "reg_key"),
        ("residuetestviewer.exe", "reg_key"),
    ] {
        let f = find(needle).unwrap_or_else(|| panic!("planted {needle} not found"));
        assert_eq!(f["class"], "proof", "{needle}: {f}");
        assert_eq!(f["target"]["kind"], kind, "{needle}: {f}");
        assert_eq!(f["would_preselect"], true, "{needle}: {f}");
    }

    let ft_f = find("ResidueTest.Document").expect("planted file type not found");
    assert_eq!(ft_f["class"], "strong", "{ft_f}");
    assert!(ft_f["protected"].is_null(), "{ft_f}");

    let dir_f = find("ResidueTestLeftoverZq").expect("planted leftover folder not found");
    assert_eq!(dir_f["class"], "weak");
    assert_eq!(dir_f["size_bytes"], 3);
    let key_f = find("ResidueTestVendorZq").expect("planted settings key not found");
    assert_eq!(key_f["class"], "weak");
    for f in findings {
        if f["class"] != "proof" {
            assert_eq!(
                f["would_preselect"], false,
                "only proof is preselected: {f}"
            );
        }
    }

    assert!(
        find(KEPT_ENTRY).is_none(),
        "entry with an existing install folder must not be reported"
    );

    // Nothing in the report may point into the Windows folder without being protected.
    let windir = std::env::var("SystemRoot").unwrap().to_lowercase();
    for f in findings {
        let t = f["target"].to_string().to_lowercase().replace("\\\\", "\\");
        if t.contains(&windir) {
            assert!(
                !f["protected"].is_null(),
                "unprotected finding in the Windows folder: {f}"
            );
        }
    }
    let _ = std::fs::remove_dir_all(&kept_dir);
}
