//! A made-up removed app next to an installed one with a similar name, on real Windows:
//! its component, file type and Explorer menu entry, and links in its data folder that
//! lead to a person's own files. It changes the machine, so it only runs where
//! `RESIDUE_PLANT_TESTS=1` is set (CI). The rules themselves are tested on any OS in
//! `crates/scan/tests/lookalikes.rs`.
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;
use winreg::enums::*;
use winreg::RegKey;

const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
const HOME: &str = r"C:\ResidueLookalikes\Zephyrnote";
const NEIGHBOUR: &str = r"C:\ResidueLookalikes\Zephyr";
const CLASSES: &str = r"SOFTWARE\Classes";
const OWN: [&str; 4] = [
    "Zephyrnote.Document",
    r"Directory\shell\Zephyrnote",
    r"*\shellex\ContextMenuHandlers\Zephyrnote",
    r"CLSID\{5B0D8C52-6C1E-4E1B-9B5F-3C7A2F1E9D01}",
];
/// The first belongs to the neighbour; nothing says whose the second is.
const TRAPS: [&str; 2] = ["Zephyr.Document", "ZqMystery.Document"];

const CLEAN: &str = r"Code Cache\index";
const LINKED: &str = r"Cache\Cache_Data\f_000001";

fn env(n: &str) -> PathBuf {
    PathBuf::from(std::env::var(n).unwrap())
}

fn data() -> PathBuf {
    env("LOCALAPPDATA").join("Zephyrnote")
}

/// The person's own folder, that links in the app's data lead to.
fn personal() -> PathBuf {
    env("USERPROFILE").join(r"Documents\ZqFamily")
}

fn sh(cmd: &str, args: &[&str]) -> Output {
    Command::new(cmd).args(args).output().unwrap()
}

fn residue(args: &[&str]) -> String {
    let o = sh(env!("CARGO_BIN_EXE_residue"), args);
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    println!("> residue {args:?}\n{text}");
    assert!(o.status.success(), "{text}");
    text
}

fn entry(name: &str, dir: &str) {
    let (k, _) = RegKey::predef(HKEY_CURRENT_USER)
        .create_subkey(format!(r"{UNINSTALL}\{name}"))
        .unwrap();
    k.set_value("DisplayName", &name).unwrap();
    k.set_value("Publisher", &format!("{name} Works")).unwrap();
    k.set_value("InstallLocation", &dir).unwrap();
    k.set_value("UninstallString", &format!(r"{dir}\uninstall.exe"))
        .unwrap();
}

fn class(key: &str, sub: &str, value: &str) {
    let (k, _) = RegKey::predef(HKEY_LOCAL_MACHINE)
        .create_subkey_with_flags(
            format!(r"{CLASSES}\{key}\{sub}"),
            KEY_ALL_ACCESS | KEY_WOW64_64KEY,
        )
        .unwrap();
    k.set_value("", &value).unwrap();
}

fn link(at: &Path, to: &Path) {
    let args = [
        "/c",
        "mklink",
        "/J",
        at.to_str().unwrap(),
        to.to_str().unwrap(),
    ];
    assert!(sh("cmd", &args).status.success());
}

fn plant() {
    entry("Zephyrnote", HOME);
    entry("Zephyr", NEIGHBOUR);
    std::fs::create_dir_all(NEIGHBOUR).unwrap();
    std::fs::write(format!(r"{NEIGHBOUR}\zephyr.exe"), b"x").unwrap();
    std::fs::write(format!(r"{NEIGHBOUR}\uninstall.exe"), b"x").unwrap();
    let open = |dir: &str, exe: &str| format!(r#""{dir}\{exe}" "%1""#);
    let own = open(HOME, "zephyrnote.exe");
    class(OWN[0], r"shell\open\command", &own);
    class(OWN[1], "command", &own);
    let id = OWN[3].rsplit('\\').next().unwrap();
    class(OWN[2], "", id);
    class(OWN[3], "InprocServer32", &format!(r"{HOME}\preview.dll"));
    let theirs = open(NEIGHBOUR, "zephyr.exe");
    class(TRAPS[0], r"shell\open\command", &theirs);
    let lost = open(r"D:\ZqGone", "zephyrnote.exe");
    class(TRAPS[1], r"shell\open\command", &lost);

    std::fs::create_dir_all(personal()).unwrap();
    std::fs::write(personal().join("letter.txt"), b"Dear Ann").unwrap();
    let cache = data().join(r"Cache\Cache_Data");
    std::fs::create_dir_all(&cache).unwrap();
    std::fs::write(cache.join("f_000001"), vec![7u8; 400_000]).unwrap();
    // This one can be moved alone; the other one can't, because of the link in it.
    std::fs::create_dir_all(data().join("Code Cache")).unwrap();
    std::fs::write(data().join(CLEAN), vec![7u8; 300_000]).unwrap();
    std::fs::write(data().join("notes.db"), b"mine").unwrap();
    // A link next to its files, one in a cache, and one that is called like a cache.
    link(&data().join("exports"), &personal());
    link(&cache.join("shared"), &personal());
    link(&data().join("GPUCache"), &personal());
}

struct Cleanup;
impl Drop for Cleanup {
    fn drop(&mut self) {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        for n in ["Zephyrnote", "Zephyr"] {
            let _ = hkcu.delete_subkey_all(format!(r"{UNINSTALL}\{n}"));
        }
        for k in OWN.iter().chain(&TRAPS) {
            let key = format!(r"HKLM\{CLASSES}\{k}");
            sh("reg", &["delete", &key, "/f", "/reg:64"]);
        }
        for l in ["exports", r"Cache\Cache_Data\shared", "GPUCache"] {
            let _ = std::fs::remove_dir(data().join(l));
        }
        let _ = std::fs::remove_dir_all(data());
        let _ = std::fs::remove_dir_all(personal());
        let _ = std::fs::remove_dir_all(r"C:\ResidueLookalikes");
    }
}

fn scan() -> (String, Vec<Value>) {
    let out = std::env::temp_dir().join("residue-lookalikes.json");
    let out = out.to_str().unwrap().to_string();
    let start = std::time::Instant::now();
    residue(&["scan", "--out", &out]);
    println!("scan took {:?}", start.elapsed());
    let r: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    (out, r["findings"].as_array().unwrap().clone())
}

/// What is in one of the keys, to compare before and after.
fn content(key: &str) -> String {
    let key = format!(r"HKLM\{CLASSES}\{key}");
    let o = sh("reg", &["query", &key, "/s", "/reg:64"]);
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn letter_is_there() {
    let all: Vec<_> = std::fs::read_dir(personal()).unwrap().flatten().collect();
    assert_eq!(all.len(), 1);
    assert_eq!(std::fs::read(all[0].path()).unwrap(), b"Dear Ann");
}

fn group(text: &str) -> String {
    let found = text
        .lines()
        .find_map(|l| l.strip_prefix("In quarantine as "));
    found.unwrap().trim().to_string()
}

#[test]
fn a_removed_app_with_a_similar_neighbour() {
    if std::env::var("RESIDUE_PLANT_TESTS").as_deref() != Ok("1") {
        eprintln!("skipped: set RESIDUE_PLANT_TESTS=1 to run");
        return;
    }
    let _cleanup = Cleanup;
    plant();
    let before: Vec<String> = OWN.iter().map(|k| content(k)).collect();
    assert!(before
        .iter()
        .all(|b| b.contains(HOME) || b.contains("5B0D8C52")));

    for helper in ["", "--use-helper"] {
        let extra: Vec<&str> = Some(helper).filter(|h| !h.is_empty()).into_iter().collect();
        let (out, all) = scan();
        let key = |f: &Value| f["target"]["key"].as_str().unwrap_or_default().to_string();
        for t in TRAPS {
            let t = format!(r"{CLASSES}\{t}");
            assert!(
                !all.iter().any(|f| key(f).eq_ignore_ascii_case(&t)),
                "{t} is offered"
            );
        }
        let mut ids: Vec<&str> = Vec::new();
        for k in OWN {
            let k = format!(r"{CLASSES}\{k}");
            let f = all.iter().find(|f| key(f).eq_ignore_ascii_case(&k));
            let f = f.unwrap_or_else(|| panic!("{k} isn't found"));
            assert_eq!(f["class"], "strong", "{f:#}");
            assert_eq!(f["would_preselect"], false, "{f:#}");
            assert!(
                f["protected"].is_null() && f["view_only"].is_null(),
                "{f:#}"
            );
            ids.push(f["id"].as_str().unwrap());
        }
        let is_data =
            |f: &&Value| f["target"]["path"].as_str().map(Path::new) == Some(data().as_path());
        let folder = all.iter().find(is_data).expect("its data is found");
        println!("{folder:#}");
        assert_eq!(folder["would_preselect"], false);
        assert!(folder["protected"].is_null() && folder["view_only"].is_null());
        let evidence = folder["evidence"].as_array().unwrap();
        assert!(evidence.iter().any(|e| e["kind"] == "similar_name"));
        let data_id = folder["id"].as_str().unwrap();

        // Only the cache: the links stay, and so does what they lead to.
        let mut args = vec!["remove", &out, data_id, "--only-cache"];
        args.extend(&extra);
        let only_cache = group(&residue(&args));
        letter_is_there();
        assert!(!data().join(CLEAN).exists());
        assert!(data().join(LINKED).exists());
        assert!(data().join("GPUCache").join("letter.txt").exists());
        let mut args = vec!["restore", &only_cache];
        args.extend(&extra);
        residue(&args);
        letter_is_there();
        assert!(data().join(CLEAN).exists());

        // All of it, there and back, then for good.
        for last in [false, true] {
            let mut args = vec!["remove", &out, data_id];
            args.extend(&ids);
            args.extend(&extra);
            let g = group(&residue(&args));
            letter_is_there();
            assert!(!data().exists());
            assert!(OWN.iter().all(|k| content(k).is_empty()));
            let mut args = vec![if last { "delete" } else { "restore" }, &g];
            args.extend(&extra);
            residue(&args);
            letter_is_there();
            if last {
                assert!(!data().exists());
            } else {
                assert!(data().join("exports").join("letter.txt").exists());
                let now: Vec<String> = OWN.iter().map(|k| content(k)).collect();
                assert_eq!(now, before);
            }
        }
        plant();
    }
}
