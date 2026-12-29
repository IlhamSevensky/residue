//! The newer kinds of finds end to end, with the real program and its administrator
//! helper: a sound, firewall rules, a game's folder in a Steam library, Package Cache,
//! a known app inside a maker's folder, a developer cache and an empty Start menu
//! folder. All are planted, found, moved and restored exactly. It changes the machine,
//! so it only runs where `RESIDUE_PLANT_TESTS=1` is set (CI).
#![cfg(windows)]

use residue_winsys::Listed;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use residue_core::protect::FIREWALL_RULES;
use residue_scan::known::{Known, Place};
use winreg::enums::*;
use winreg::{RegKey, RegValue};

const GONE: &str = r"C:\ResidueSourcesGone";
const LIBRARY: &str = r"C:\ResidueSourcesSteam";
const SOUND: &str = r"AppEvents\Schemes\Apps\ZqPlumeChime\Ding\.Current";
const STEAM: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\ResidueSourcesSteam";
const MAKER: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\ResidueSourcesMaker";
const RULES: [&str; 2] = ["ZqPlume in", "ZqPlume block"];
const PACKAGE: &str = "{0D15EA5E-1111-4222-8333-ABCDEF987654}v1.2.3";

/// Both tests move things, and only one Residue at a time may.
static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn env(n: &str) -> PathBuf {
    PathBuf::from(std::env::var(n).unwrap())
}

fn sh(cmd: &str, args: &[&str]) -> Output {
    Command::new(cmd).args(args).output().unwrap()
}

/// An app from the list that has a folder inside its maker's folder and only this
/// user's settings as a sign, none of it on this PC.
fn known_app() -> (String, String) {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let known = Known::default();
    let mut all = known.apps().iter();
    let found = all.find_map(|a| {
        let [(Place::Local, folder)] = a.folders.as_slice() else {
            return None;
        };
        let (maker, app) = folder.split_once('\\')?;
        let gone = !a.signs.is_empty()
            && a.signs.iter().all(|s| {
                s.strip_prefix(r"HKCU\")
                    .is_some_and(|k| !k.contains('*') && hkcu.open_subkey(k).is_err())
            });
        let plain = !folder.contains('*') && app.len() > 5 && maker.len() > 5;
        let free = !env("LOCALAPPDATA").join(maker).exists();
        (gone && plain && free).then(|| (maker.to_string(), app.to_string()))
    });
    found.expect("the list has such an app")
}

struct Planted {
    maker: PathBuf,
    folders: Vec<PathBuf>,
}

/// A folder with a file in it, both last changed two months ago.
fn old_folder(path: &Path, file: &str, bytes: usize) {
    std::fs::create_dir_all(path).unwrap();
    std::fs::write(path.join(file), vec![7u8; bytes]).unwrap();
    let set = format!(
        "$t = (Get-Date).AddDays(-60); (Get-Item -LiteralPath '{0}\\{file}').LastWriteTime = $t; (Get-Item -LiteralPath '{0}').LastWriteTime = $t",
        path.display()
    );
    let ps = sh("powershell", &["-NoProfile", "-Command", &set]);
    assert!(ps.status.success(), "{ps:?}");
}

fn plant() -> Planted {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (k, _) = hkcu.create_subkey(SOUND).unwrap();
    k.set_value("", &format!(r"{GONE}\ding.wav")).unwrap();
    for (name, action) in RULES.iter().zip(["allow", "block"]) {
        let rule = sh(
            "netsh",
            &[
                "advfirewall",
                "firewall",
                "add",
                "rule",
                &format!("name={name}"),
                "dir=in",
                &format!("action={action}"),
                &format!(r"program={GONE}\zqplume.exe"),
            ],
        );
        assert!(rule.status.success(), "{rule:?}");
    }
    let entry = |key: &str, name: &str, publisher: &str, dir: &Path| {
        let (k, _) = hkcu.create_subkey(key).unwrap();
        let program = dir.join("unins.exe");
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(&program, b"x").unwrap();
        k.set_value("DisplayName", &name).unwrap();
        k.set_value("Publisher", &publisher).unwrap();
        k.set_value("InstallLocation", &dir.display().to_string())
            .unwrap();
        k.set_value("UninstallString", &program.display().to_string())
            .unwrap();
    };
    entry(STEAM, "Steam", "", Path::new(LIBRARY));
    let (maker, app) = known_app();
    println!("known app: {maker}\\{app}");
    entry(
        MAKER,
        "Zq Other Tool",
        &maker,
        &Path::new(LIBRARY).join("other"),
    );

    let maker = env("LOCALAPPDATA").join(maker);
    let menu = env("APPDATA").join(r"Microsoft\Windows\Start Menu\Programs\ZqPlume Menu");
    std::fs::create_dir_all(&menu).unwrap();
    let folders = vec![
        Path::new(LIBRARY).join(r"steamapps\common\ZqPlume Game"),
        env("ProgramData").join("Package Cache").join(PACKAGE),
        maker.join(app),
        env("USERPROFILE").join(r".bun\install\cache"),
    ];
    old_folder(&folders[0], "mod.pak", 10);
    let list = format!(
        r#""libraryfolders" {{ "0" {{ "path" "{}" "apps" {{ }} }} }}"#,
        LIBRARY.replace('\\', r"\\")
    );
    std::fs::write(
        Path::new(LIBRARY).join(r"steamapps\libraryfolders.vdf"),
        list,
    )
    .unwrap();
    old_folder(&folders[1], "zqplume.msi", 10);
    old_folder(&folders[2], "settings.ini", 10);
    old_folder(&folders[3], "package.tgz", 3 << 20);
    let mut folders = folders;
    folders.push(menu);
    Planted { maker, folders }
}

impl Drop for Planted {
    fn drop(&mut self) {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let _ = hkcu.delete_subkey_all(r"AppEvents\Schemes\Apps\ZqPlumeChime");
        let _ = hkcu.delete_subkey_all(STEAM);
        let _ = hkcu.delete_subkey_all(MAKER);
        for r in RULES {
            let name = format!("name={r}");
            sh(
                "netsh",
                &["advfirewall", "firewall", "delete", "rule", &name],
            );
        }
        for f in &self.folders {
            let _ = std::fs::remove_dir_all(f);
        }
        let _ = std::fs::remove_dir_all(&self.maker);
        let _ = std::fs::remove_dir_all(LIBRARY);
        let _ = std::fs::remove_dir_all(env("USERPROFILE").join(".bun"));
    }
}

/// Every file below a folder, with its bytes.
fn tree(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        if e.path().is_dir() {
            out.extend(tree(&e.path()));
        } else {
            out.push((e.path(), std::fs::read(e.path()).unwrap()));
        }
    }
    out.sort();
    out
}

#[test]
fn only_the_cache_of_an_app_can_be_moved() {
    if std::env::var("RESIDUE_PLANT_TESTS").as_deref() != Ok("1") {
        eprintln!("skipped: set RESIDUE_PLANT_TESTS=1 to run");
        return;
    }
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let machine = env("ProgramData").join("ZqPlume Radio");
    let user = env("APPDATA").join("ZqPlume Chat");
    let files = [
        (r"Cache\Cache_Data", "f_000001", 400_000),
        ("Code Cache", "index", 300_000),
        (r"Profile\GPUCache", "data_0", 500_000),
        ("Local Storage", "000003.log", 100_000),
        ("CacheStorage", "offline.bin", 100_000),
        (".", "Preferences", 200),
        (".", "messages.db", 200_000),
        (".", "letter.docx", 50_000),
        // Something of the person's own is in it, so this isn't taken for a cache.
        (r"Profile\ShaderCache", "photo.jpg", 60_000),
    ];
    for root in [&user, &machine] {
        for (dir, file, bytes) in files {
            old_folder(&root.join(dir), file, bytes);
        }
    }
    let age = r"$t = (Get-Date).AddDays(-60); $args | ForEach-Object { $r = Get-Item -LiteralPath $_; Get-ChildItem -LiteralPath $_ -Recurse | ForEach-Object { $_.LastWriteTime = $t }; $r.LastWriteTime = $t }";
    let script = std::env::temp_dir().join("residue-age.ps1");
    std::fs::write(&script, age).unwrap();
    let ps = sh(
        "powershell",
        &[
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
            script.to_str().unwrap(),
            user.to_str().unwrap(),
            machine.to_str().unwrap(),
        ],
    );
    assert!(ps.status.success(), "{ps:?}");

    for (root, extra) in [(&user, ""), (&machine, "--use-helper")] {
        let before = tree(root);
        let out = std::env::temp_dir().join("residue-inside.json");
        let out = out.to_str().unwrap();
        assert_eq!(residue(&["scan", "--out", out]).0, Some(0));
        let r: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(out).unwrap()).unwrap();
        let all = r["findings"].as_array().unwrap();
        let f = all
            .iter()
            .find(|f| f["target"]["path"].as_str().map(Path::new) == Some(root))
            .expect("the folder is found");
        let inside = &f["contents"]["inside"];
        println!("{inside:#}");
        assert_eq!(inside["cache"], 1_200_000);
        assert_eq!(inside["settings"], 100_200);
        assert_eq!(inside["personal"], 110_000);
        assert_eq!(inside["cache_folders"].as_array().unwrap().len(), 3);

        let mut args = vec!["remove", out, f["id"].as_str().unwrap(), "--only-cache"];
        args.extend((!extra.is_empty()).then_some(extra));
        let (code, text) = residue(&args);
        println!("{text}");
        assert_eq!(code, Some(0), "{text}");
        let left = tree(root);
        assert_eq!(left.len(), files.len() - 3);
        assert!(left.iter().all(|f| before.contains(f)));

        let group = text
            .lines()
            .find_map(|l| l.strip_prefix("In quarantine as "))
            .unwrap()
            .trim();
        let mut args = vec!["restore", group];
        args.extend((!extra.is_empty()).then_some(extra));
        let (code, text) = residue(&args);
        assert_eq!(code, Some(0), "{text}");
        assert_eq!(tree(root), before);
    }
    let _ = std::fs::remove_dir_all(user);
    let _ = std::fs::remove_dir_all(machine);
}

/// The planted firewall rules as Windows keeps them.
fn rules() -> Vec<(String, RegValue<'static>)> {
    let k = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(FIREWALL_RULES)
        .unwrap();
    let mut mine: Vec<_> = k
        .values()
        .flatten()
        .filter(|(_, v)| v.to_string().contains("ResidueSourcesGone"))
        .collect();
    mine.sort_by(|a, b| a.0.cmp(&b.0));
    mine
}

fn residue(args: &[&str]) -> (Option<i32>, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_residue"))
        .args(args)
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    (o.status.code(), text)
}

/// Scans, and returns the report's path and the planted findings.
fn scan(p: &Planted) -> (String, Vec<serde_json::Value>) {
    let out = std::env::temp_dir().join("residue-sources.json");
    let out = out.to_str().unwrap().to_string();
    assert_eq!(residue(&["scan", "--out", &out]).0, Some(0));
    let r: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    let rules: Vec<String> = rules().into_iter().map(|(n, _)| n).collect();
    let is_mine = |f: &&serde_json::Value| {
        let t = &f["target"];
        let path = t["path"].as_str().map(Path::new);
        path.is_some_and(|x| p.folders.iter().any(|f| f == x))
            || t["key"].as_str() == Some(SOUND)
            || t["name"]
                .as_str()
                .is_some_and(|n| rules.iter().any(|r| r == n))
    };
    let all = r["findings"].as_array().unwrap();
    let maker = p.maker.to_string_lossy().to_lowercase();
    for f in all {
        let path = f["target"]["path"].as_str().unwrap_or_default();
        if path.to_lowercase().starts_with(&maker) {
            println!("in the maker's folder: {f:#}");
        }
    }
    (out, all.iter().filter(is_mine).cloned().collect())
}

#[test]
fn the_newer_finds_are_moved_and_come_back() {
    if std::env::var("RESIDUE_PLANT_TESTS").as_deref() != Ok("1") {
        eprintln!("skipped: set RESIDUE_PLANT_TESTS=1 to run");
        return;
    }
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let p = plant();
    let before = rules();
    assert_eq!(before.len(), 2);
    let sound = || {
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(SOUND)
            .and_then(|k| k.get_value::<String, _>(""))
            .ok()
    };

    for helper in [true, false] {
        let extra: &[&str] = if helper { &["--use-helper"] } else { &[] };
        let (report, mine) = scan(&p);
        println!("{mine:#?}");
        assert_eq!(mine.len(), 8, "one sound, two rules, five folders");
        for f in &mine {
            assert!(f["protected"].is_null(), "{f}");
            assert!(f["view_only"].is_null(), "{f}");
            let is_sound = f["target"]["key"].as_str() == Some(SOUND);
            assert_eq!(f["would_preselect"], is_sound, "{f}");
            let is_cache = f["target"]["path"]
                .as_str()
                .is_some_and(|p| p.contains(".bun"));
            assert_eq!(f["group"] == "developer_cache", is_cache, "{f}");
            let class = if is_sound {
                "proof"
            } else if is_cache {
                "weak"
            } else {
                "strong"
            };
            assert_eq!(f["class"], class, "{f}");
        }
        let mut args = vec!["remove", &report];
        args.extend(mine.iter().map(|f| f["id"].as_str().unwrap()));
        args.extend(extra);
        let (code, text) = residue(&args);
        println!("{text}");
        assert_eq!(code, Some(0), "{text}");
        assert!(rules().is_empty() && sound().is_none());
        assert!(p.folders.iter().all(|f| !f.exists()));
        assert_eq!(scan(&p).1.len(), 0);

        let group = text
            .lines()
            .find_map(|l| l.strip_prefix("In quarantine as "))
            .unwrap()
            .trim();
        let mut args = vec!["restore", group];
        args.extend(extra);
        let (code, text) = residue(&args);
        assert_eq!(code, Some(0), "{text}");
        // To the byte, and Windows Firewall lists them again.
        let now = rules();
        assert_eq!(now.len(), 2);
        for ((n, v), (m, w)) in before.iter().zip(&now) {
            assert!(n == m && v.vtype == w.vtype && v.bytes == w.bytes, "{n}");
        }
        for r in RULES {
            let name = format!("name={r}");
            let shown = sh("netsh", &["advfirewall", "firewall", "show", "rule", &name]);
            assert!(shown.status.success(), "{r}");
        }
        assert_eq!(sound().as_deref(), Some(r"C:\ResidueSourcesGone\ding.wav"));
        for f in &p.folders[..4] {
            assert_eq!(std::fs::read_dir(f).unwrap().count(), 1, "{}", f.display());
        }
        assert!(p.folders[4].exists());
    }
}
