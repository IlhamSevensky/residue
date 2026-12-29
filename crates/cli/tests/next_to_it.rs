//! The same as `crates/app/tests/next_to_it.rs`, for the program without a window.
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::Command;

/// Everything that a scan loads, in small letters. Asked again and again while it runs.
fn parts(program: &Path) -> Vec<String> {
    let script = format!(
        r#"
$p = Start-Process -FilePath '{}' -ArgumentList 'scan', '--json' -PassThru -WindowStyle Hidden
$all = @{{}}
while (!$p.HasExited) {{
  $p.Refresh()
  try {{ $p.Modules | ForEach-Object {{ $all[$_.FileName.ToLower()] = 1 }} }} catch {{ }}
}}
$all.Keys"#,
        program.display()
    );
    let out = Command::new("pwsh")
        .args(["-NoProfile", "-Command", &script])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).to_lowercase();
    text.lines().map(|l| l.trim().to_string()).collect()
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
    let dir = std::env::temp_dir().join("residue scan next to it");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dir = PathBuf::from(dir.canonicalize().unwrap().to_str().unwrap()[4..].to_string());
    let program = dir.join("residue.exe");
    std::fs::copy(env!("CARGO_BIN_EXE_residue"), &program).unwrap();
    let windows = r"c:\windows\system32\";
    let usual = parts(&program);
    let names = usual.iter().filter_map(|p| p.strip_prefix(windows));
    let names: Vec<&str> = names.filter(|n| !n.contains('\\')).collect();
    assert!(names.len() > 20, "{usual:?}");
    for name in &names {
        std::fs::copy(format!("{windows}{name}"), dir.join(name)).unwrap();
    }
    plant(&program, &names);
    let here = dir.to_str().unwrap().to_lowercase();
    let from_here: Vec<_> = parts(&program)
        .into_iter()
        .filter(|p| p.starts_with(&here) && p.ends_with(".dll"))
        .collect();
    assert!(from_here.is_empty(), "{from_here:#?}");
    std::fs::remove_dir_all(&dir).unwrap();
}
