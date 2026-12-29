//! What lies next to Residue in the folder where someone saved it, such as Downloads. Any
//! program can put a DLL there, and Residue can have more rights than that program. It opens
//! the real window, so it runs only where `RESIDUE_PLANT_TESTS=1` is set (CI).
#![cfg(windows)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::Duration;

/// Every part that a process has loaded, in small letters.
fn parts(app: &Child) -> BTreeSet<String> {
    let ask = format!("(Get-Process -Id {}).Modules.FileName", app.id());
    let out = Command::new("pwsh")
        .args(["-NoProfile", "-Command", &ask])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).to_lowercase();
    text.lines().map(|l| l.trim().to_string()).collect()
}

/// Opens the program, waits until its window is there, and says what it has loaded.
fn opened(program: &Path) -> BTreeSet<String> {
    let mut app = Command::new(program).spawn().unwrap();
    std::thread::sleep(Duration::from_secs(12));
    let still_there = app.try_wait().unwrap().is_none();
    let all = parts(&app);
    let _ = app.kill();
    let _ = app.wait();
    assert!(still_there, "it ended by itself");
    all
}

/// The two other ways to give a program parts of its own from its folder: a manifest that
/// names them, and a folder with the program's name.
fn plant(program: &Path, names: &[&str]) {
    let name = program.file_name().unwrap().to_str().unwrap();
    let files: String = names
        .iter()
        .map(|n| format!("<file name=\"{n}\"/>"))
        .collect();
    let text = format!(
        "<assembly xmlns=\"urn:schemas-microsoft-com:asm.v1\" manifestVersion=\"1.0\">{files}</assembly>"
    );
    std::fs::write(program.with_file_name(format!("{name}.manifest")), text).unwrap();
    let local = program.with_file_name(format!("{name}.local"));
    std::fs::create_dir(&local).unwrap();
    for n in names {
        std::fs::copy(program.with_file_name(n), local.join(n)).unwrap();
    }
}

#[test]
fn a_part_of_windows_never_comes_from_next_to_it() {
    if std::env::var("RESIDUE_PLANT_TESTS").as_deref() != Ok("1") {
        return;
    }
    let dir = std::env::temp_dir().join("residue next to it");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dir = PathBuf::from(dir.canonicalize().unwrap().to_str().unwrap()[4..].to_string());
    let program = dir.join("Residue-Portable.exe");
    std::fs::copy(env!("CARGO_BIN_EXE_residue-app"), &program).unwrap();

    let usual = opened(&program);
    let windows = r"c:\windows\system32\";
    let names = usual.iter().filter_map(|p| p.strip_prefix(windows));
    let names: Vec<&str> = names.filter(|n| !n.contains('\\')).collect();
    assert!(
        names.contains(&"opengl32.dll") && names.len() > 40,
        "{usual:?}"
    );
    // Real ones, which would be used without a word.
    for name in &names {
        std::fs::copy(format!("{windows}{name}"), dir.join(name)).unwrap();
    }
    plant(&program, &names);
    let now = opened(&program);
    let here = dir.to_str().unwrap().to_lowercase();
    let from_here: Vec<_> = now
        .iter()
        .filter(|p| p.starts_with(&here) && p.ends_with(".dll"))
        .collect();
    assert!(from_here.is_empty(), "{from_here:#?}");
    std::fs::remove_dir_all(&dir).unwrap();
}
