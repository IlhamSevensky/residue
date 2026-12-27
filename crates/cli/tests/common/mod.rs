//! Made-up installers (Inno Setup and Windows Installer) for the tests of recordings.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use serde_json::Value;
use winreg::enums::*;
use winreg::RegKey;

pub fn env(n: &str) -> PathBuf {
    PathBuf::from(std::env::var(n).unwrap())
}

pub fn run(cmd: impl AsRef<std::ffi::OsStr>, args: &[&str]) -> String {
    let out = Command::new(cmd).args(args).output().unwrap();
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// The folder with the built installers, or `None` where they can't be built.
pub fn installers() -> Option<&'static Path> {
    static BUILT: OnceLock<Option<PathBuf>> = OnceLock::new();
    BUILT
        .get_or_init(|| {
            if std::env::var("RESIDUE_PLANT_TESTS").as_deref() != Ok("1") {
                eprintln!("skipped: set RESIDUE_PLANT_TESTS=1 to run");
                return None;
            }
            let iscc = env("ProgramFiles(x86)").join(r"Inno Setup 6\ISCC.exe");
            let wix = PathBuf::from(std::env::var("WIX").unwrap_or_default()).join("bin");
            if !iscc.exists() || !wix.join("candle.exe").exists() {
                eprintln!("skipped: Inno Setup or WiX is not here");
                return None;
            }
            let dir = PathBuf::from(r"C:\ResidueRecordTest");
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let from = Path::new(env!("CARGO_MANIFEST_DIR")).join(r"tests\installers");
            for f in ["harbor.iss", "vale.wxs", "notes.txt"] {
                std::fs::copy(from.join(f), dir.join(f)).unwrap();
            }
            // A command prompt stands in for the app: it can make folders when run.
            std::fs::copy(
                env("SystemRoot").join(r"System32\cmd.exe"),
                dir.join("app.exe"),
            )
            .unwrap();
            let at = |f: &str| dir.join(f).to_string_lossy().into_owned();
            for v in ["1.0", "2.0"] {
                let said = run(
                    &iscc,
                    &["/Q", &format!("/DHarborVer={v}"), &at("harbor.iss")],
                );
                assert!(dir.join(format!(r"out\harbor-{v}.exe")).exists(), "{said}");
            }
            let said = run(
                wix.join("candle.exe"),
                &[
                    "-nologo",
                    "-arch",
                    "x64",
                    "-out",
                    &at("vale.wixobj"),
                    &at("vale.wxs"),
                ],
            );
            let said = said
                + &run(
                    wix.join("light.exe"),
                    &[
                        "-nologo",
                        "-sval",
                        "-b",
                        &dir.to_string_lossy(),
                        "-out",
                        &at("vale.msi"),
                        &at("vale.wixobj"),
                    ],
                );
            assert!(dir.join("vale.msi").exists(), "{said}");
            Some(dir)
        })
        .as_deref()
}

pub fn residue(args: &[&str]) -> String {
    let out = run(env!("CARGO_BIN_EXE_residue"), args);
    eprintln!("> residue {}\n{out}", args.join(" "));
    out
}

pub fn record_of(name: &str) -> Option<Value> {
    let dir = env("LOCALAPPDATA").join(r"Residue Staging\apps");
    std::fs::read_dir(dir).ok()?.flatten().find_map(|e| {
        let v: Value = serde_json::from_str(&std::fs::read_to_string(e.path()).ok()?).ok()?;
        (v["app"]["name"].as_str()?.starts_with(name) && v["installs"].is_array()).then_some(v)
    })
}

/// The kinds of evidence for the item whose target holds `what`.
pub fn why(record: &Value, list: &str, what: &str) -> Option<Vec<String>> {
    let what = what.to_lowercase().replace('\\', "\\\\");
    let item = record[list]
        .as_array()?
        .iter()
        .find(|i| i["target"].to_string().to_lowercase().contains(&what))?;
    let kinds = item["evidence"].as_array()?.iter();
    Some(
        kinds
            .map(|e| e["kind"].as_str().unwrap().to_string())
            .collect(),
    )
}

pub fn wait_for(path: &Path) {
    for _ in 0..300 {
        if path.exists() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("{} never came", path.display());
}

pub fn uninstall_harbor(dir: &Path) {
    let un = dir.join("unins000.exe");
    if un.exists() {
        run(&un, &["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"]);
        // The uninstaller goes on in a copy of itself.
        for _ in 0..100 {
            if !un.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
    run(
        "schtasks",
        &["/delete", "/f", "/tn", "ResidueTestHarborTask"],
    );
}

/// What an earlier test may have left when it failed.
pub fn clean() {
    residue(&["record", "--discard"]);
    uninstall_harbor(&env("ProgramFiles").join("Residue Test Harbor"));
    uninstall_harbor(&env("LOCALAPPDATA").join(r"Programs\Residue Test Harbor"));
    let data = env("LOCALAPPDATA").join(r"Residue Staging\apps");
    let _ = std::fs::remove_dir_all(data);
    for root in ["ProgramData", "APPDATA"] {
        for f in [
            "ResidueTestSailor",
            "ResidueTestSailor2",
            "ZqFirstRun",
            "ZqNoise",
        ] {
            let _ = std::fs::remove_dir_all(env(root).join(f));
        }
    }
    for hive in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
        if let Ok(run) = RegKey::predef(hive).open_subkey_with_flags(
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run",
            KEY_SET_VALUE,
        ) {
            let _ = run.delete_value("ResidueTestHarbor");
        }
        for k in [
            r"Classes\ResidueTest.Harbor",
            "Residue Test Harbor Works",
            r"WOW6432Node\Residue Test Harbor 32",
        ] {
            let _ = RegKey::predef(hive).delete_subkey_all(format!(r"SOFTWARE\{k}"));
        }
    }
}

pub const SILENT: &str = "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART";
