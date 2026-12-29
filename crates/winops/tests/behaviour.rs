//! What Windows really does, checked on made-up items only. These tests change
//! the machine, so they run only where `RESIDUE_PLANT_TESTS=1` is set (CI).
#![cfg(windows)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

use residue_core::system::SystemView;
use residue_core::{EvidenceClass, Hive, RegView, Target};
use residue_quarantine::{
    Hooks, KeySnapshot, Listed, NoSeal, OpError, Ops, Picked, Saved, Scope, Seal, State, Store,
    ValueSnapshot,
};
use residue_winops::{fsops, inuse, machine, own, WindowsOps};

fn allowed() -> bool {
    std::env::var("RESIDUE_PLANT_TESTS").is_ok_and(|v| v == "1")
}

/// A folder of its own under the user's local app data, removed at the end.
struct Room(PathBuf);

impl Room {
    fn new(name: &str) -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let base = std::env::var("LOCALAPPDATA").unwrap();
        let dir = Path::new(&base).join(format!("ResidueTest-{name}-{}-{n}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Room(dir)
    }

    /// A folder with a few files, and an empty slot to move it to.
    fn folder(&self) -> (PathBuf, PathBuf) {
        let f = self.0.join("OldApp");
        fs::create_dir_all(f.join("sub").join("deep")).unwrap();
        fs::write(f.join("a.txt"), b"alpha").unwrap();
        fs::write(f.join("sub").join("deep").join("b.bin"), vec![7u8; 9000]).unwrap();
        let slot = self.0.join("slot");
        fs::create_dir_all(&slot).unwrap();
        (f, slot)
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run(cmd: &str, args: &[&str]) -> String {
    let out = Command::new(cmd).args(args).output().unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "{cmd} {args:?}: {text}");
    text
}

fn powershell(script: &str) {
    let out = Command::new("powershell")
        .args(["-NoProfile", "-Command", script])
        // Set by PowerShell 7, whose modules Windows PowerShell can't load.
        .env_remove("PSModulePath")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success() && said.is_empty(), "{said}");
}

fn junction(link: &Path, to: &Path) {
    run(
        "cmd",
        &[
            "/c",
            "mklink",
            "/J",
            link.to_str().unwrap(),
            to.to_str().unwrap(),
        ],
    );
}

fn folder_target(p: &Path) -> Target {
    Target::Folder {
        path: p.to_str().unwrap().to_string(),
    }
}

fn there_and_whole(f: &Path) {
    assert_eq!(fs::read(f.join("a.txt")).unwrap(), b"alpha");
    let b = fs::read(f.join("sub").join("deep").join("b.bin")).unwrap();
    assert_eq!(b, vec![7u8; 9000]);
}

#[test]
fn a_folder_moves_and_comes_back_the_same() {
    if !allowed() {
        return;
    }
    let room = Room::new("move");
    let (f, slot) = room.folder();
    let outside = room.0.join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("keep.txt"), b"keep").unwrap();
    junction(&f.join("link"), &outside);
    let mut ro = fs::metadata(f.join("a.txt")).unwrap().permissions();
    ro.set_readonly(true);
    fs::set_permissions(f.join("a.txt"), ro).unwrap();
    // Permissions of its own, not only inherited ones.
    run(
        "icacls",
        &[f.to_str().unwrap(), "/grant", "*S-1-5-32-546:(OI)(CI)R"],
    );
    let sddl = machine::path_sddl(&f).unwrap();
    let inner = machine::path_sddl(&f.join("sub").join("deep")).unwrap();
    let time = fs::metadata(f.join("a.txt")).unwrap().modified().unwrap();

    let ops = WindowsOps;
    let t = folder_target(&f);
    let saved = ops.capture(&t).unwrap();
    ops.take(&t, &saved, &slot).unwrap();
    assert!(!ops.present(&t).unwrap());
    there_and_whole(&slot.join("OldApp"));
    ops.put_back(&t, &saved, &slot, false).unwrap();
    there_and_whole(&f);
    assert_eq!(machine::path_sddl(&f).unwrap(), sddl);
    assert_eq!(
        machine::path_sddl(&f.join("sub").join("deep")).unwrap(),
        inner
    );
    assert_eq!(
        fs::metadata(f.join("a.txt")).unwrap().modified().unwrap(),
        time
    );
    assert!(fs::symlink_metadata(f.join("link")).unwrap().is_symlink());

    // Permanent deletion: read-only files go, links are not followed.
    ops.take(&t, &saved, &slot).unwrap();
    ops.delete_tree(&slot).unwrap();
    assert!(fs::symlink_metadata(&slot).is_err());
    assert_eq!(fs::read(outside.join("keep.txt")).unwrap(), b"keep");
}

#[test]
fn an_open_file_inside_blocks_the_whole_move() {
    if !allowed() {
        return;
    }
    use std::os::windows::fs::OpenOptionsExt;
    let room = Room::new("open");
    let (f, slot) = room.folder();
    let inner = f.join("sub").join("deep").join("b.bin");
    // Shared for everything (7), and not shared at all (0).
    for share in [7u32, 0] {
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(share)
            .open(&inner)
            .unwrap();
        match fsops::take(&f, &slot.join("OldApp"), true) {
            Err(OpError::InUse(names)) => {
                println!("share {share}: in use by {names:?}");
                assert!(!names.is_empty(), "Windows named nobody");
            }
            other => panic!("share {share}: {other:?}"),
        }
        assert!(fs::symlink_metadata(slot.join("OldApp")).is_err());
        drop(held);
        there_and_whole(&f);
    }
    fsops::take(&f, &slot.join("OldApp"), true).unwrap();
}

fn start_inside(f: &Path) -> Child {
    let exe = f.join("sub").join("oldtool.exe");
    let windir = std::env::var("SystemRoot").unwrap();
    fs::copy(Path::new(&windir).join(r"System32\ping.exe"), &exe).unwrap();
    Command::new(&exe)
        .args(["-n", "60", "127.0.0.1"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
}

#[test]
fn a_running_program_inside_is_seen() {
    if !allowed() {
        return;
    }
    let room = Room::new("run");
    let (f, slot) = room.folder();
    let mut child = start_inside(&f);
    std::thread::sleep(std::time::Duration::from_millis(500));
    let inside = inuse::running_inside(f.to_str().unwrap());
    let moved = fsops::take(&f, &slot.join("OldApp"), true);
    println!("running inside: {inside:?}; move while running: {moved:?}");
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(inside.len(), 1, "{inside:?}");
    assert!(inside[0].ends_with("oldtool.exe"));
    assert_eq!(moved, Err(OpError::InUse(vec!["oldtool.exe".into()])));
    there_and_whole(&f);
}

#[test]
fn links_are_never_moved_or_followed() {
    if !allowed() {
        return;
    }
    let room = Room::new("link");
    let (f, slot) = room.folder();
    let link = room.0.join("Linked");
    junction(&link, &f);
    let refused =
        |r: Result<Saved, OpError>| assert!(matches!(r, Err(OpError::Refused(_))), "{r:?}");
    refused(fsops::capture(&link, true));
    refused(fsops::capture(&link.join("sub"), true));
    assert!(fsops::take(&link, &slot.join("Linked"), true).is_err());
    assert!(fsops::take(&link.join("sub"), &slot.join("sub"), true).is_err());
    there_and_whole(&f);
    // Restoring to a place that became a link is refused too.
    fsops::take(&f, &slot.join("OldApp"), true).unwrap();
    let elsewhere = room.0.join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    fs::remove_dir(&link).unwrap();
    junction(&link, &elsewhere);
    let r = fsops::put_back(&slot.join("OldApp"), &link.join("OldApp"), true);
    assert!(matches!(r, Err(OpError::Refused(_))), "{r:?}");
    assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
    there_and_whole(&slot.join("OldApp"));
}

#[test]
fn putting_back_never_overwrites() {
    if !allowed() {
        return;
    }
    let room = Room::new("exists");
    let (f, slot) = room.folder();
    fsops::take(&f, &slot.join("OldApp"), true).unwrap();
    fs::create_dir(&f).unwrap();
    assert_eq!(
        fsops::put_back(&slot.join("OldApp"), &f, true),
        Err(OpError::Exists)
    );
    // The rename itself refuses as well, even onto an empty folder.
    let r = fsops::take(&slot.join("OldApp"), &f, true);
    assert_eq!(r, Err(OpError::Exists));
    there_and_whole(&slot.join("OldApp"));
}

#[test]
fn long_paths_work() {
    if !allowed() {
        return;
    }
    let room = Room::new("long");
    let (f, slot) = room.folder();
    let mut deep = PathBuf::from(format!(r"\\?\{}", f.display()));
    for _ in 0..8 {
        deep.push("x".repeat(60));
        fs::create_dir(&deep).unwrap();
    }
    fs::write(deep.join("end.txt"), b"end").unwrap();
    fsops::take(&f, &slot.join("OldApp"), true).unwrap();
    fsops::put_back(&slot.join("OldApp"), &f, true).unwrap();
    assert_eq!(fs::read(deep.join("end.txt")).unwrap(), b"end");
    fsops::take(&f, &slot.join("OldApp"), true).unwrap();
    fsops::delete_tree(&slot).unwrap();
}

#[test]
fn a_store_app_data_folder_can_be_moved() {
    if !allowed() {
        return;
    }
    let room = Room::new("pkg");
    let slot = room.0.join("slot");
    fs::create_dir_all(&slot).unwrap();
    let base = std::env::var("LOCALAPPDATA").unwrap();
    let name = format!("ResidueTest.Gone_{}", std::process::id());
    let f = Path::new(&base).join("Packages").join(&name);
    fs::create_dir_all(f.join("LocalState")).unwrap();
    fs::write(f.join("LocalState").join("x.dat"), b"x").unwrap();
    let r = fsops::take(&f, &slot.join(&name), true)
        .and_then(|()| fsops::put_back(&slot.join(&name), &f, true).map(drop));
    let back = fs::read(f.join("LocalState").join("x.dat"));
    let _ = fs::remove_dir_all(&f);
    r.unwrap();
    assert_eq!(back.unwrap(), b"x");
}

// Registry

fn reg(args: &[&str]) -> String {
    run("reg", args)
}

struct TestKey(Hive, RegView, String);

impl TestKey {
    fn new(hive: Hive, view: RegView, name: &str) -> Self {
        TestKey(
            hive,
            view,
            format!(
                r"Software\Microsoft\Windows\CurrentVersion\Uninstall\ResidueTest-{name}-{}",
                std::process::id()
            ),
        )
    }
    fn full(&self) -> String {
        format!(r"{}\{}", self.0.short(), self.2)
    }
    fn target(&self) -> Target {
        Target::RegKey {
            hive: self.0,
            view: self.1,
            key: self.2.clone(),
        }
    }
    fn flag(&self) -> &'static str {
        match self.1 {
            RegView::Native64 => "/reg:64",
            RegView::Wow32 => "/reg:32",
        }
    }
}

impl Drop for TestKey {
    fn drop(&mut self) {
        let _ = Command::new("reg")
            .args(["delete", &self.full(), "/f", self.flag()])
            .output();
    }
}

fn odd_key() -> KeySnapshot {
    let v = |name: &str, vtype: u32, data: &[u8]| ValueSnapshot {
        name: name.into(),
        vtype,
        data: data.to_vec(),
    };
    KeySnapshot {
        name: "x".into(),
        class: None,
        sddl: None,
        values: vec![
            v("", 1, &[0x41, 0, 0, 0]),
            v("no end", 1, &[0x41, 0]),
            v("none", 0, &[]),
            v("own type", 0x2_0001, &[1, 2, 3]),
            v(r"back\slash", 4, &[1, 0, 0, 0]),
            v("short dword", 4, &[1]),
            v("many", 7, &[0x41, 0, 0, 0, 0x42, 0, 0, 0, 0, 0]),
            v("ünïcödé 名前", 3, &[0xFF; 3000]),
        ],
        keys: vec![KeySnapshot {
            name: "Sub".into(),
            class: Some("OldClass".into()),
            values: vec![v("in", 11, &[9; 8])],
            keys: vec![KeySnapshot {
                name: "Deeper".into(),
                ..Default::default()
            }],
            ..Default::default()
        }],
    }
}

#[test]
fn a_registry_key_comes_back_exactly() {
    if !allowed() {
        return;
    }
    let ops = WindowsOps;
    for (hive, view) in [
        (Hive::CurrentUser, RegView::Native64),
        (Hive::LocalMachine, RegView::Native64),
        (Hive::LocalMachine, RegView::Wow32),
    ] {
        let k = TestKey::new(hive, view, "odd");
        let (t, slot) = (k.target(), Path::new("unused"));
        let made = Saved::RegKey { key: odd_key() };
        ops.put_back(&t, &made, slot, false).unwrap();
        // reg.exe sees it in the view we meant.
        assert!(reg(&["query", &k.full(), k.flag()]).contains("own type"));
        let saved = ops.capture(&t).unwrap();
        let Saved::RegKey { key: before } = &saved else {
            panic!()
        };
        assert!(before.same_content(&odd_key()), "{before:#?}");
        assert_eq!(before.keys[0].class.as_deref(), Some("OldClass"));
        ops.take(&t, &saved, slot).unwrap();
        assert!(!ops.present(&t).unwrap());
        ops.put_back(&t, &saved, slot, false).unwrap();
        let again = ops.capture(&t).unwrap();
        println!("{hive:?} {view:?}: {:?}", before.sddl);
        assert_eq!(again, saved, "content or permissions differ");
        // Never over something that is there.
        assert_eq!(ops.put_back(&t, &saved, slot, false), Err(OpError::Exists));
    }
}

#[test]
fn a_persons_key_stays_theirs() {
    if !allowed() {
        return;
    }
    let ops = WindowsOps;
    let k = TestKey::new(Hive::CurrentUser, RegView::Native64, "own");
    let (t, slot) = (k.target(), Path::new("unused"));
    ops.put_back(&t, &Saved::RegKey { key: odd_key() }, slot, false)
        .unwrap();
    // As an administrator the test makes keys that belong to the administrators.
    let script = format!(
        "$p='HKCU:\\{}'; $a=Get-Acl $p; $a.SetOwner([System.Security.Principal.WindowsIdentity]::GetCurrent().User); Set-Acl $p $a",
        k.2
    );
    let out = Command::new("powershell")
        .args(["-NoProfile", "-Command", &script])
        .env_remove("PSModulePath")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let saved = ops.capture(&t).unwrap();
    let Saved::RegKey { key } = &saved else {
        panic!()
    };
    let owner = key.sddl.clone().unwrap();
    assert!(!owner.starts_with("O:BA"), "{owner}");
    ops.take(&t, &saved, slot).unwrap();
    ops.put_back(&t, &saved, slot, false).unwrap();
    assert_eq!(ops.capture(&t).unwrap(), saved);
}

/// Keys that Windows Installer made belong to Windows' own account, at any depth.
#[test]
fn a_key_of_windows_own_account_goes_back_to_it() {
    if !allowed() {
        return;
    }
    let ops = WindowsOps;
    let k = TestKey::new(Hive::CurrentUser, RegView::Native64, "system");
    let (t, slot) = (k.target(), Path::new("unused"));
    ops.put_back(&t, &Saved::RegKey { key: odd_key() }, slot, false)
        .unwrap();
    let Saved::RegKey { mut key } = ops.capture(&t).unwrap() else {
        panic!()
    };
    ops.take(&t, &Saved::RegKey { key: key.clone() }, slot)
        .unwrap();
    // The top key stays the administrators', the one inside is Windows'.
    let inner = key.keys[0].sddl.take().unwrap();
    let (_, rest) = inner.split_once("G:").unwrap();
    key.keys[0].sddl = Some(format!("O:SYG:{rest}"));
    let saved = Saved::RegKey { key };
    ops.put_back(&t, &saved, slot, false).unwrap();
    assert_eq!(ops.capture(&t).unwrap(), saved);
    // The right to do that was only borrowed.
    let k = TestKey::new(Hive::CurrentUser, RegView::Native64, "after");
    ops.put_back(&k.target(), &Saved::RegKey { key: odd_key() }, slot, false)
        .unwrap();
}

#[test]
fn registry_permissions_and_half_removed_keys_come_back() {
    if !allowed() {
        return;
    }
    let ops = WindowsOps;
    let k = TestKey::new(Hive::CurrentUser, RegView::Native64, "acl");
    let (t, slot) = (k.target(), Path::new("unused"));
    ops.put_back(&t, &Saved::RegKey { key: odd_key() }, slot, false)
        .unwrap();
    // Guests may read the subkey: an entry nothing is inherited from.
    let script = format!(
        "$p='HKCU:\\{}\\Sub'; $a=Get-Acl $p; $s=New-Object System.Security.Principal.SecurityIdentifier 'S-1-5-32-546'; $a.AddAccessRule((New-Object System.Security.AccessControl.RegistryAccessRule($s,'ReadKey','Allow'))); Set-Acl $p $a",
        k.2
    );
    powershell(&script);
    let saved = ops.capture(&t).unwrap();
    ops.take(&t, &saved, slot).unwrap();
    ops.put_back(&t, &saved, slot, false).unwrap();
    let again = ops.capture(&t).unwrap();
    println!("before {saved:?}\nafter  {again:?}");
    assert_eq!(again, saved);
    let Saved::RegKey { key } = &saved else {
        panic!()
    };
    assert!(key.keys[0].sddl.as_ref().unwrap().contains(";BG)"));

    // Half of it is gone, as after a power cut: the rest is filled in.
    reg(&["delete", &format!(r"{}\Sub", k.full()), "/f"]);
    reg(&["delete", &k.full(), "/v", "none", "/f"]);
    assert_eq!(ops.put_back(&t, &saved, slot, false), Err(OpError::Exists));
    ops.put_back(&t, &saved, slot, true).unwrap();
    let Saved::RegKey { key: now } = ops.capture(&t).unwrap() else {
        panic!()
    };
    assert!(now.same_content(key));

    // Changed since it was saved: not removed.
    reg(&["add", &k.full(), "/v", "new", "/d", "1", "/f"]);
    assert!(matches!(
        ops.take(&t, &saved, slot),
        Err(OpError::Refused(_))
    ));
    assert!(ops.present(&t).unwrap());
}

#[test]
fn a_registry_value_comes_back_exactly() {
    if !allowed() {
        return;
    }
    let ops = WindowsOps;
    let k = TestKey::new(Hive::CurrentUser, RegView::Native64, "value");
    reg(&[
        "add",
        &k.full(),
        "/v",
        "Tool",
        "/t",
        "REG_EXPAND_SZ",
        "/d",
        r"%X%\a.exe",
        "/f",
    ]);
    reg(&["add", &k.full(), "/v", "Other", "/d", "stays", "/f"]);
    let t = Target::RegValue {
        hive: k.0,
        view: k.1,
        key: k.2.clone(),
        name: "Tool".into(),
    };
    let slot = Path::new("unused");
    let saved = ops.capture(&t).unwrap();
    ops.take(&t, &saved, slot).unwrap();
    assert!(!ops.present(&t).unwrap());
    assert!(reg(&["query", &k.full()]).contains("stays"));
    ops.put_back(&t, &saved, slot, false).unwrap();
    assert_eq!(ops.capture(&t).unwrap(), saved);
    assert_eq!(ops.put_back(&t, &saved, slot, false), Err(OpError::Exists));
    reg(&["add", &k.full(), "/v", "Tool", "/d", "new", "/f"]);
    assert!(matches!(
        ops.take(&t, &saved, slot),
        Err(OpError::Refused(_))
    ));
}

// Tasks

#[test]
fn a_task_comes_back_exactly() {
    if !allowed() {
        return;
    }
    let ops = WindowsOps;
    let slot = Path::new("unused");
    let id = std::process::id();
    for (name, extra) in [
        ("user", &["/sc", "daily", "/st", "09:00"][..]),
        (
            "system",
            &["/sc", "onstart", "/ru", "SYSTEM", "/rl", "HIGHEST"][..],
        ),
        ("logon", &["/sc", "onlogon", "/it"][..]),
    ] {
        let path = format!(r"\ResidueTest-{id}\{name}");
        let mut args = vec![
            "/create",
            "/f",
            "/tn",
            &path,
            "/tr",
            r"C:\Gone App\old.exe /x",
        ];
        args.extend(extra);
        run("schtasks", &args);
        if name == "system" {
            run("schtasks", &["/change", "/tn", &path, "/disable"]);
        }
        let read = residue_winsys::WindowsView::new().tasks().unwrap();
        let seen = read.items.iter().find(|t| t.path == path).unwrap();
        assert_eq!(seen.mine, name != "system", "{name}");
        let t = Target::Task { path: path.clone() };
        let saved = ops.capture(&t).unwrap();
        ops.take(&t, &saved, slot).unwrap();
        assert!(!ops.present(&t).unwrap());
        // Its folder can be gone too by the time it is restored.
        let _ = Command::new("schtasks")
            .args(["/delete", "/f", "/tn", &format!(r"\ResidueTest-{id}")])
            .output();
        ops.put_back(&t, &saved, slot, false).unwrap();
        let again = ops.capture(&t).unwrap();
        println!("{name}: {saved:#?}\nafter {again:#?}");
        assert_eq!(ops.put_back(&t, &saved, slot, false), Err(OpError::Exists));
        run("schtasks", &["/delete", "/f", "/tn", &path]);
        assert_eq!(comparable(&again), comparable(&saved));
    }
}

/// Some updaters give their task to Windows itself. An administrator can delete
/// such a task but not make it again with that owner, so it has to stay.
#[test]
fn a_task_that_could_not_come_back_stays() {
    if !allowed() {
        return;
    }
    let room = Room::new("owner");
    let id = std::process::id();
    let path = format!(r"\ResidueOwner-{id}");
    let make = |name: &str, tr: &str| {
        let args = ["/create", "/f", "/tn", name, "/tr", tr, "/ru", "SYSTEM"];
        run("schtasks", &[&args[..], &["/sc", "onstart"]].concat());
    };
    make(&path, r"C:\Gone App\old.exe");
    // Only Windows' own account can make itself the owner.
    let script = room.0.join("own.ps1");
    let sddl = "O:SYG:SYD:(A;;FA;;;BA)(A;;FA;;;SY)";
    fs::write(
        &script,
        format!(
            "$s = New-Object -ComObject Schedule.Service; $s.Connect(); $s.GetFolder('\\').GetTask('{path}').SetSecurityDescriptor('{sddl}', 0)"
        ),
    )
    .unwrap();
    let helper = format!("{path}-helper");
    make(
        &helper,
        &format!(
            "powershell -NoProfile -ExecutionPolicy Bypass -File {}",
            script.display()
        ),
    );
    run("schtasks", &["/run", "/tn", &helper]);
    let ops = WindowsOps;
    let t = Target::Task { path: path.clone() };
    let mut said = ops.capture(&t).map(|_| ());
    for _ in 0..60 {
        if said.is_err() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
        said = ops.capture(&t).map(|_| ());
    }
    let there = ops.present(&t).unwrap();
    let known = residue_winops::never_moves(&t);
    // An ordinary task of an administrator can go and come back.
    let ordinary = Target::Task {
        path: helper.clone(),
    };
    let fine = residue_winops::never_moves(&ordinary);
    run("schtasks", &["/delete", "/f", "/tn", &helper]);
    let xml = run("schtasks", &["/query", "/tn", &path, "/xml"]);
    run("schtasks", &["/delete", "/f", "/tn", &path]);
    assert!(there);
    let why = said.expect_err("its owner can't be set again").to_string();
    assert!(why.contains("belongs to another account"), "{why}");
    // Known before anything is moved, so that it is never selected.
    assert_eq!((known, fine), (Some(why), None));

    // One that an older Residue did move still comes back.
    let saved = Saved::Task {
        xml: xml.replace("\r\r\n", "\r\n").trim().to_string(),
        sddl: Some(sddl.into()),
    };
    ops.put_back(&t, &saved, Path::new("unused"), false)
        .unwrap();
    assert!(ops.present(&t).unwrap());
    run("schtasks", &["/delete", "/f", "/tn", &path]);
}

/// A task's XML without the copy of its permissions that some tools leave in it
/// (Windows drops it when the task is registered), and its real permissions.
fn comparable(s: &Saved) -> (String, String) {
    let Saved::Task { xml, sddl } = s else {
        panic!()
    };
    let xml = xml
        .lines()
        .filter(|l| !l.trim_start().starts_with("<SecurityDescriptor>"))
        .collect::<Vec<_>>()
        .join("\n");
    // Task Scheduler lists the same entries in changing order.
    let sddl = sddl.clone().unwrap().replace("D:AI(", "D:(");
    let mut parts: Vec<&str> = sddl.split(['(', ')']).filter(|p| !p.is_empty()).collect();
    parts.sort();
    (xml, parts.join(" "))
}

// Services

struct TestService(String);
impl Drop for TestService {
    fn drop(&mut self) {
        let _ = Command::new("sc").args(["delete", &self.0]).output();
    }
}

#[test]
fn a_service_comes_back_exactly() {
    if !allowed() {
        return;
    }
    let ops = WindowsOps;
    let slot = Path::new("unused");
    let id = std::process::id();
    for (name, kind, account) in [
        ("svc", "own", r"NT AUTHORITY\LocalService"),
        ("sys", "own", "LocalSystem"),
        ("drv", "kernel", ""),
    ] {
        let s = TestService(format!("ResidueTest-{name}-{id}"));
        let n = s.0.as_str();
        let shown = format!("Residue Test {name} {id}");
        let mut args = vec![
            "create",
            n,
            "type=",
            kind,
            "start=",
            "demand",
            "error=",
            "normal",
            "binPath=",
            r#""C:\Gone App\old.exe" -k x"#,
            "DisplayName=",
            &shown,
        ];
        if kind == "own" {
            args.extend(["obj=", account, "depend=", "RpcSs/EventLog"]);
        }
        run("sc", &args);
        run("sc", &["description", n, "Made up for a test"]);
        if kind == "own" {
            run("sc", &["config", n, "start=", "delayed-auto"]);
            run(
                "sc",
                &[
                    "failure",
                    n,
                    "reset=",
                    "60",
                    "actions=",
                    "restart/1000/none/0",
                ],
            );
            run("sc", &["sidtype", n, "unrestricted"]);
            run("sc", &["triggerinfo", n, "start/networkon"]);
        }
        run(
            "sc",
            &[
                "sdset",
                n,
                "D:(A;;CCLCSWRPWPDTLOCRRC;;;SY)(A;;CCDCLCSWRPWPDTLOCRSDRCWDWO;;;BA)(A;;LC;;;BG)",
            ],
        );
        let key = format!(r"HKLM\SYSTEM\CurrentControlSet\Services\{n}\Parameters");
        reg(&[
            "add",
            &key,
            "/v",
            "Mode",
            "/t",
            "REG_DWORD",
            "/d",
            "3",
            "/f",
        ]);
        // Some services keep their key from everyone but Windows and administrators.
        powershell(&format!(
            "$p='HKLM:\\SYSTEM\\CurrentControlSet\\Services\\{n}'; $a=Get-Acl $p; $a.SetSecurityDescriptorSddlForm('O:BAG:SYD:P(A;CI;KA;;;SY)(A;CI;KA;;;BA)'); Set-Acl $p $a"
        ));
        let t = Target::Service { name: n.into() };
        let saved = ops.capture(&t).unwrap();
        ops.take(&t, &saved, slot).unwrap();
        assert!(!ops.present(&t).unwrap());
        ops.put_back(&t, &saved, slot, false).unwrap();
        let again = ops.capture(&t).unwrap();
        println!("{name}: {saved:#?}\nafter {again:#?}");
        assert_eq!(ops.put_back(&t, &saved, slot, false), Err(OpError::Exists));
        let (Saved::Service { service: a }, Saved::Service { service: b }) = (&saved, &again)
        else {
            panic!()
        };
        assert!(a.key.same_content(&b.key));
        assert!(a.key.sddl.as_deref().is_some_and(|s| s.contains("D:P")));
        assert_eq!(a.key.sddl, b.key.sddl);
        assert_eq!(
            (&a.sddl, &a.image_path, &a.account),
            (&b.sddl, &b.image_path, &b.account)
        );
        assert_eq!(a.dependencies, b.dependencies);
        assert_eq!(a.description, b.description);
        assert_eq!(
            (a.start_type, a.delayed_auto_start),
            (b.start_type, b.delayed_auto_start)
        );
    }
}

#[test]
fn a_running_service_is_refused() {
    if !allowed() {
        return;
    }
    let r = WindowsOps.capture(&Target::Service {
        name: "EventLog".into(),
    });
    assert!(matches!(r, Err(OpError::Refused(_))), "{r:?}");
}

// The two stores, end to end

fn picked(target: Target) -> Picked {
    Picked {
        contents: None,
        part_of: None,
        target,
        app: "Old App".into(),
        class: EvidenceClass::Weak,
        size_bytes: Some(1),
    }
}

#[test]
fn the_users_store_removes_and_restores() {
    if !allowed() {
        return;
    }
    let room = Room::new("store");
    let (f, _) = room.folder();
    let k = TestKey::new(Hive::CurrentUser, RegView::Native64, "store");
    reg(&["add", &k.full(), "/v", "DisplayName", "/d", "Old App", "/f"]);
    let store = Store {
        root: room.0.join("quarantine"),
        scope: Scope::User,
        ops: &WindowsOps,
        seal: &NoSeal,
        guard: &|_| Ok(()),
    };
    let m = store
        .remove(
            "g",
            &[picked(folder_target(&f)), picked(k.target())],
            &Hooks::none(),
        )
        .unwrap();
    assert!(m.items.iter().all(|i| i.state == State::Moved), "{m:#?}");
    assert!(!f.exists());
    // The rescue file alone is enough for Windows' own tool.
    let rescue = store.root.join(&m.batch).join(r"items\2\key.reg");
    reg(&["import", rescue.to_str().unwrap()]);
    assert!(reg(&["query", &k.full()]).contains("Old App"));
    reg(&["delete", &k.full(), "/f"]);
    let (m, problems) = store.restore(&m.batch, None, &Hooks::none()).unwrap();
    assert!(problems.is_empty(), "{problems:?}");
    assert!(m.items.iter().all(|i| i.state == State::Restored));
    there_and_whole(&f);
    assert!(reg(&["query", &k.full()]).contains("Old App"));
    assert!(store.list().unwrap().is_empty());
}

#[test]
fn the_machine_store_is_locked_and_sealed() {
    if !allowed() {
        return;
    }
    let id = std::process::id();
    let base = Path::new(&std::env::var("ProgramData").unwrap()).join(format!("ResidueTest-{id}"));
    // Planted by someone else first: refused.
    fs::create_dir(&base).unwrap();
    assert!(machine::lock_down(&base).is_err());
    fs::remove_dir(&base).unwrap();
    // One of an administrator's, moved there and closed just like Residue's own: refused too.
    let elsewhere = base.with_extension("elsewhere");
    machine::lock_down(&elsewhere).unwrap();
    fs::rename(&elsewhere, &base).unwrap();
    assert!(machine::is_locked_folder(&base));
    assert!(machine::lock_down(&base).is_err());
    assert!(!machine::is_known(&base));
    fs::remove_dir(&base).unwrap();
    machine::lock_down(&base).unwrap();
    machine::lock_down(&base).unwrap();
    assert!(machine::is_known(&base));
    println!("{}", machine::path_sddl(&base).unwrap());

    let seal = machine::RegistrySeal {
        key: format!(r"SOFTWARE\ResidueTest-{id}\Seals"),
    };
    // The folders that are deleted for good are remembered next to the seals.
    assert!(seal.lost().unwrap().is_empty());
    let lost = r"C:\ProgramData\Orbit".to_string();
    seal.lose(&lost, "20261227-101500").unwrap();
    seal.lose(&lost, "20261228-101500").unwrap();
    assert_eq!(seal.lost().unwrap(), [(lost, "20261228-101500".into())]);
    let store = Store {
        root: base.join("quarantine"),
        scope: Scope::Machine,
        ops: &WindowsOps,
        seal: &seal,
        guard: &|_| Ok(()),
    };
    let k = TestKey::new(Hive::LocalMachine, RegView::Native64, "sealed");
    reg(&["add", &k.full(), "/v", "DisplayName", "/d", "Old App", "/f"]);
    let m = store
        .remove("g", &[picked(k.target())], &Hooks::none())
        .unwrap();
    assert_eq!(m.items[0].state, State::Moved, "{m:#?}");
    let record = store.root.join(&m.batch).join("manifest.json");
    println!("{}", machine::path_sddl(&record).unwrap());
    // Settings of an app can hold what only administrators may read.
    let items = machine::path_sddl(&store.root.join(&m.batch).join("items")).unwrap();
    assert!(
        !items.contains(";BU)") && !items.contains(";WD)"),
        "{items}"
    );

    // A record that was changed is shown as damaged and never restored.
    let good = fs::read_to_string(&record).unwrap();
    fs::write(&record, good.replace("Old App", "New App")).unwrap();
    assert!(matches!(
        store.list().unwrap()[..],
        [Listed::Damaged { .. }]
    ));
    assert!(store.restore(&m.batch, None, &Hooks::none()).is_err());
    fs::write(&record, good).unwrap();
    let (_, problems) = store.restore(&m.batch, None, &Hooks::none()).unwrap();
    assert!(problems.is_empty(), "{problems:?}");
    assert!(reg(&["query", &k.full()]).contains("Old App"));
    assert!(store.list().unwrap().is_empty());
    let _ = Command::new("reg")
        .args(["delete", &format!(r"HKLM\SOFTWARE\ResidueTest-{id}"), "/f"])
        .output();
    fs::remove_dir_all(&base).unwrap();
    forget_folders(&[&base, &elsewhere]);
}

/// Whoever may change the folder that a person chose can move away what was just made in it, and
/// put a link there.
#[test]
fn a_copy_goes_nowhere_else() {
    if !allowed() {
        return;
    }
    let room = Room::new("copy");
    let (f, _) = room.folder();
    let store = Store {
        root: room.0.join("quarantine"),
        scope: Scope::User,
        ops: &WindowsOps,
        seal: &NoSeal,
        guard: &|_| Ok(()),
    };
    let m = store
        .remove("g", &[picked(folder_target(&f))], &Hooks::none())
        .unwrap();
    let (to, away) = (room.0.join("shared"), room.0.join("away"));
    fs::create_dir(&to).unwrap();
    fs::create_dir(&away).unwrap();
    let made = to.join(format!("Residue {}", m.batch)).join("OldApp");
    let write = |f: &mut dyn FnMut() -> std::io::Result<()>| {
        let done = f();
        if made.is_dir() && fs::rename(&made, to.join("moved")).is_ok() {
            junction(&made, &away);
        }
        done
    };
    let (n, left) = store.copy_out(&m.batch, Some(&[1]), &to, &write).unwrap();
    assert_eq!((n, left.len()), (2, 0));
    assert_eq!(fs::read_dir(&away).unwrap().count(), 0);
    there_and_whole(&made);
}

/// Takes out what `lock_down` remembers.
fn forget_folders(all: &[&Path]) {
    let own = residue_core::channel::Channel::current().data_dir_name();
    for folder in all {
        let name = residue_core::paths::normalize(&folder.to_string_lossy());
        let key = format!(r"HKLM\SOFTWARE\{own}\Folders");
        reg(&["delete", &key, "/v", &name, "/f"]);
    }
}

/// A folder in ProgramData that only administrators can change doesn't say who made it: any
/// program can have moved one of theirs there.
#[test]
fn a_closed_folder_in_an_open_place_is_told_from_another_one() {
    if !allowed() {
        return;
    }
    let base = Path::new(&std::env::var("ProgramData").unwrap())
        .join(format!("ResidueTest-home-{}", std::process::id()));
    let [first, second] = ["first", "second"].map(|n| base.with_extension(n));
    machine::lock_down(&first).unwrap();
    machine::lock_down(&second).unwrap();
    fs::rename(&first, &base).unwrap();
    let program = base.join("orbit.exe");
    fs::write(&program, b"x").unwrap();
    let home = || WindowsOps.home_of(&program.to_string_lossy()).unwrap();
    let was = home().unwrap();
    let by_admins = own::is_filled_by_admins_only(&base).unwrap();
    // The same thing by the same name, and yet another folder.
    fs::remove_dir_all(&base).unwrap();
    fs::rename(&second, &base).unwrap();
    fs::write(&program, b"x").unwrap();
    let now = home().unwrap();
    fs::remove_dir_all(&base).unwrap();
    forget_folders(&[&first, &second]);
    assert_eq!(was.path, base.to_string_lossy().to_lowercase());
    assert_eq!(was.path, now.path);
    assert_ne!(was.id, now.id);
    assert!(!by_admins);
    let theirs = own::is_filled_by_admins_only(Path::new(r"C:\Program Files")).unwrap();
    assert!(theirs);
    let cmd = r"C:\Windows\System32\cmd.exe";
    assert_eq!(WindowsOps.home_of(cmd).unwrap(), None);
}
