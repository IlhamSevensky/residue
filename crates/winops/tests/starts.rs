//! Who decides what an item starts, asked from Windows itself. These tests change the
//! machine, so they run only where `RESIDUE_PLANT_TESTS=1` is set (CI).
#![cfg(windows)]

use std::fs;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use residue_core::Target;
use residue_quarantine::{OpError, Ops, Saved, Starts, ValueSnapshot};
use residue_winops::WindowsOps;
use windows::core::HSTRING;
use windows::Win32::Storage::FileSystem::DELETE;
use windows::Win32::System::Services::*;

fn allowed() -> bool {
    std::env::var("RESIDUE_PLANT_TESTS").is_ok_and(|v| v == "1")
}

/// One test at a time plants something for the whole PC: what one keeps closed, the others
/// can't read.
fn alone() -> std::sync::MutexGuard<'static, ()> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Each time as in a removal of its own.
fn still_needed(folder: &str) -> Result<(), OpError> {
    let said = WindowsOps.still_needed(folder);
    WindowsOps.done();
    said
}

/// A folder of its own in one of Windows' folders, removed at the end.
struct Room(PathBuf);

impl Room {
    fn new(variable: &str, name: &str) -> Self {
        let base = std::env::var(variable).unwrap();
        let dir = Path::new(&base).join(format!("ResidueTest-{name}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        Room(dir)
    }
    fn text(&self) -> &str {
        self.0.to_str().unwrap()
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// What a setting for everyone with this text starts.
fn starts(command: &str) -> Starts {
    let value = ValueSnapshot {
        name: "Orbit".into(),
        vtype: 1,
        data: command.encode_utf16().flat_map(u16::to_le_bytes).collect(),
    };
    worst(WindowsOps.starts(&Saved::RegValue { value }, None, false))
}

fn worst(all: Vec<(String, Starts)>) -> Starts {
    let order = [Starts::SomethingOpen, Starts::Unknown, Starts::NothingYet];
    let is = |s: &Starts| all.iter().any(|(_, now)| now == s);
    order.into_iter().find(is).unwrap_or(Starts::Safely)
}

fn run(cmd: &str, args: &[&str]) {
    let out = Command::new(cmd).args(args).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{cmd} {args:?}: {text}");
}

/// Any program can open a folder and share it with nobody. That says nothing about who may
/// change it.
#[test]
fn a_folder_that_is_held_closed_is_told_as_it_is() {
    if !allowed() {
        return;
    }
    for (place, there, gone) in [
        ("ProgramFiles", Starts::Safely, Starts::Safely),
        ("ProgramData", Starts::Safely, Starts::NothingYet),
        ("LOCALAPPDATA", Starts::SomethingOpen, Starts::NothingYet),
    ] {
        let room = Room::new(place, "held");
        let program = room.0.join("orbit.exe");
        fs::write(&program, b"x").unwrap();
        if place == "ProgramData" {
            // As a careful setup leaves it.
            let only = ["*S-1-5-32-544:(OI)(CI)F", "*S-1-5-18:(OI)(CI)F"];
            let mut args = vec![room.text(), "/inheritance:r", "/grant:r"];
            args.extend(only);
            run("icacls", &args);
            run("icacls", &[room.text(), "/setowner", "*S-1-5-32-544", "/T"]);
        }
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .custom_flags(0x0200_0000) // FILE_FLAG_BACKUP_SEMANTICS, for a folder
            .open(&room.0)
            .unwrap();
        let line = format!("\"{}\" -k", program.display());
        assert_eq!(starts(&line), there, "{place}");
        drop(held);
        let line = line.replace("ResidueTest-held", "ResidueTest-gone");
        assert_eq!(starts(&line), gone, "{place}, gone");
    }
}

#[test]
fn a_path_is_read_as_windows_reads_it() {
    if !allowed() {
        return;
    }
    let files = std::env::var("ProgramFiles").unwrap();
    for (path, said) in [
        (
            r"\ResidueGone\..\..\ProgramData\ResidueGone\orbit.exe",
            Starts::NothingYet,
        ),
        (r"\\ResidueGone\\orbit.exe", Starts::Safely),
        (r"\.\ResidueGone\orbit.exe", Starts::Safely),
    ] {
        assert_eq!(starts(&format!("\"{files}{path}\"")), said, "{path}");
    }
    // Any program of the person could have set it, for this person.
    std::env::set_var("RESIDUE_TEST_HOME", r"C:\Windows");
    assert_eq!(
        starts(r"%RESIDUE_TEST_HOME%\System32\cmd.exe"),
        Starts::Safely
    );
}

#[test]
fn a_shortcut_is_also_what_it_gives_its_program() {
    if !allowed() {
        return;
    }
    let room = Room::new("LOCALAPPDATA", "link");
    let link = room.0.join("Orbit.lnk");
    let shared = std::env::var("ProgramData").unwrap();
    for (given, dir, said) in [
        ("/c echo".to_string(), "", Starts::Safely),
        (
            format!(r"/c {shared}\ResidueGone\go.bat"),
            "",
            Starts::NothingYet,
        ),
        ("/c go.bat".into(), room.text(), Starts::SomethingOpen),
    ] {
        let script = format!(
            "$l=(New-Object -ComObject WScript.Shell).CreateShortcut('{}'); $l.TargetPath='C:\\Windows\\System32\\cmd.exe'; $l.Arguments='{given}'; $l.WorkingDirectory='{dir}'; $l.Save()",
            link.display()
        );
        run("powershell", &["-NoProfile", "-Command", &script]);
        let name = "Orbit.lnk".to_string();
        let now = worst(WindowsOps.starts(&Saved::Path { name }, Some(&link), false));
        assert_eq!(now, said, "{given} in {dir:?}");
    }
}

/// A task can name a COM class instead of a program.
#[test]
fn a_task_that_names_a_class_starts_its_program() {
    if !allowed() {
        return;
    }
    let shared = std::env::var("ProgramData").unwrap();
    let class = "{5E51D0E0-1111-4222-8333-444455556666}";
    let key = format!(r"HKLM\SOFTWARE\Classes\CLSID\{class}");
    let server = format!(r"{shared}\ResidueGone\orbit.dll");
    let inner = format!(r"{key}\InprocServer32");
    run(
        "reg",
        &["add", &inner, "/ve", "/d", &server, "/f", "/reg:64"],
    );
    let xml = format!("<Actions><ComHandler><ClassId>{class}</ClassId></ComHandler></Actions>");
    let said = worst(WindowsOps.starts(&Saved::Task { xml, sddl: None }, None, false));
    run("reg", &["delete", &key, "/f", "/reg:64"]);
    assert_eq!(said, Starts::NothingYet);
}

/// Once a folder is gone, anyone could make one with its name. Windows would go on starting
/// what is in it.
#[test]
fn a_folder_stays_while_something_for_everyone_starts_in_it() {
    if !allowed() {
        return;
    }
    let _alone = alone();
    let (open, closed) = (
        Room::new("ProgramData", "needed"),
        Room::new("ProgramFiles", "needed"),
    );
    let id = std::process::id();
    let task = format!("ResidueTest-needed-{id}");
    for room in [&open, &closed] {
        assert_eq!(still_needed(room.text()), Ok(()));
        let line = format!(r"rundll32.exe {}\orbit.dll,Go", room.text());
        let make = [
            "/create", "/f", "/tn", &task, "/sc", "onstart", "/ru", "SYSTEM", "/tr", &line,
        ];
        run("schtasks", &make);
        let said = still_needed(room.text());
        run("schtasks", &["/delete", "/f", "/tn", &task]);
        // Nobody else can make a folder in Program Files.
        let is_open = room.text() == open.text();
        assert_eq!(said.is_err(), is_open, "{said:?}");
        assert_eq!(still_needed(room.text()), Ok(()));
    }
    let run_key = r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Run";
    let program = format!(r"{}\orbit.exe", open.text());
    run(
        "reg",
        &["add", run_key, "/v", &task, "/d", &program, "/f", "/reg:64"],
    );
    let said = still_needed(open.text());
    run("reg", &["delete", run_key, "/v", &task, "/f", "/reg:64"]);
    assert!(said.is_err(), "{said:?}");
    run(
        "sc",
        &["create", &task, "binPath=", &program, "start=", "demand"],
    );
    let said = still_needed(open.text());
    run("sc", &["delete", &task]);
    assert!(said.is_err(), "{said:?}");
    assert_eq!(still_needed(open.text()), Ok(()));
    // A program that runs others as a service keeps what it runs in its settings.
    let other = r"C:\Gone App\wrapper.exe";
    run(
        "sc",
        &["create", &task, "binPath=", other, "start=", "demand"],
    );
    let settings = format!(r"HKLM\SYSTEM\CurrentControlSet\Services\{task}\Parameters");
    run(
        "reg",
        &["add", &settings, "/v", "Application", "/d", &program, "/f"],
    );
    let said = still_needed(open.text());
    run("sc", &["delete", &task]);
    assert!(said.is_err(), "{said:?}");
    // A shortcut for everyone waits for a click. It can name the folder in three ways, and
    // anyone may keep it closed.
    let menu = r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs";
    let desk = std::env::var("PUBLIC").unwrap() + r"\Desktop";
    let cmd = r"C:\Windows\System32\cmd.exe";
    let script = format!(r"/c {}\go.bat", open.text());
    for (at, target, given, dir) in [
        (menu, program.as_str(), "", ""),
        (&*desk, cmd, script.as_str(), ""),
        (menu, cmd, "/c go.bat", open.text()),
    ] {
        let at = Path::new(at).join(format!("{task}.lnk"));
        let make = format!(
            "$l=(New-Object -ComObject WScript.Shell).CreateShortcut('{}'); $l.TargetPath='{target}'; $l.Arguments='{given}'; $l.WorkingDirectory='{dir}'; $l.Save()",
            at.display()
        );
        run("powershell", &["-NoProfile", "-Command", &make]);
        let said = still_needed(open.text());
        let held = fs::OpenOptions::new().read(true).share_mode(0).open(&at);
        let closed = still_needed(open.text());
        drop(held.unwrap());
        fs::remove_file(&at).unwrap();
        assert!(
            said.is_err() && closed.is_err(),
            "{given} {dir}: {said:?} {closed:?}"
        );
    }
    assert_eq!(still_needed(open.text()), Ok(()));
    // Windows Installer changes and starts what it put there, for the setup of an app.
    let person =
        r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Installer\UserData\S-1-5-21-1-2-3-4";
    let product = "0E44A1B6D1E6C0D4B9E6B6C0D0E05AFF";
    let part = format!(r"{person}\Components\1E44A1B6D1E6C0D4B9E6B6C0D0E05AFF");
    // A part that other apps also use is written like this.
    let file = format!(r"{}\bin\orbit.exe", open.text()).replacen(':', "?", 1);
    run(
        "reg",
        &["add", &part, "/v", product, "/d", &file, "/f", "/reg:64"],
    );
    // Nothing is left of the app itself.
    let without = still_needed(open.text());
    let known = format!(r"{person}\Products\{product}");
    run("reg", &["add", &known, "/f", "/reg:64"]);
    let said = still_needed(open.text());
    run("reg", &["delete", person, "/f", "/reg:64"]);
    assert_eq!(without, Ok(()));
    assert!(said.is_err(), "{said:?}");
    // Programs of anyone load a component.
    let class = r"HKLM\SOFTWARE\Classes\CLSID\{5E51D0E0-1111-4222-8333-444455557777}";
    let server = format!(r"{class}\InprocServer32");
    let library = format!(r"{}\orbit.dll", open.text());
    run(
        "reg",
        &["add", &server, "/ve", "/d", &library, "/f", "/reg:64"],
    );
    let said = still_needed(open.text());
    run("reg", &["delete", class, "/f", "/reg:64"]);
    assert!(said.is_err(), "{said:?}");
    // Windows starts this when a program breaks, also one of its own.
    let debug = r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\AeDebug";
    run(
        "reg",
        &["add", debug, "/v", &task, "/d", &program, "/f", "/reg:64"],
    );
    let said = still_needed(open.text());
    run("reg", &["delete", debug, "/v", &task, "/f", "/reg:64"]);
    assert!(said.is_err(), "{said:?}");
    // Not every key with the services is one: whoever reads counters loads this library.
    let counters = format!(r"HKLM\SYSTEM\CurrentControlSet\Services\{task}\Performance");
    run(
        "reg",
        &["add", &counters, "/v", "Library", "/d", &library, "/f"],
    );
    let said = still_needed(open.text());
    let whole = counters.trim_end_matches(r"\Performance");
    run("reg", &["delete", whole, "/f"]);
    assert!(said.is_err(), "{said:?}");
    // A link in Program Files that an app made leads there.
    let link = format!(r"{}\plugins", closed.text());
    run("cmd", &["/c", "mklink", "/J", &link, open.text()]);
    let there = format!(r"{link}\orbit.exe");
    run(
        "reg",
        &["add", run_key, "/v", &task, "/d", &there, "/f", "/reg:64"],
    );
    let said = still_needed(open.text());
    run("reg", &["delete", run_key, "/v", &task, "/f", "/reg:64"]);
    fs::remove_dir(&link).unwrap();
    assert!(said.is_err(), "{said:?}");
    // Graphics drivers look for layers under the names of values.
    let layers = r"HKLM\SOFTWARE\Khronos\Vulkan\ImplicitLayers";
    let layer = format!(r"{}\layer.json", open.text());
    let add = [
        "add",
        layers,
        "/v",
        &layer,
        "/t",
        "REG_DWORD",
        "/d",
        "0",
        "/f",
        "/reg:64",
    ];
    run("reg", &add);
    let said = still_needed(open.text());
    run("reg", &["delete", layers, "/v", &layer, "/f", "/reg:64"]);
    assert!(said.is_err(), "{said:?}");
    // Windows' old name for the same folder.
    let old = open.text().to_lowercase();
    let old = old.replace(r"c:\programdata", r"C:\Users\All Users") + r"\orbit.exe";
    run(
        "reg",
        &["add", run_key, "/v", &task, "/d", &old, "/f", "/reg:64"],
    );
    let said = still_needed(open.text());
    run("reg", &["delete", run_key, "/v", &task, "/f", "/reg:64"]);
    assert!(said.is_err(), "{old}: {said:?}");
    // Many programs take the other mark as well, and it needs no drive.
    let turned = program.replace('\\', "/");
    let on_drive = turned.split_once(':').unwrap().1;
    for line in [turned.clone(), format!("java.exe -jar {on_drive}")] {
        run(
            "reg",
            &["add", run_key, "/v", &task, "/d", &line, "/f", "/reg:64"],
        );
        let said = still_needed(open.text());
        run("reg", &["delete", run_key, "/v", &task, "/f", "/reg:64"]);
        assert!(said.is_err(), "{line}: {said:?}");
    }
    // What is given to a program needs no ending that is known.
    let line = format!(r"node.exe {}\server --port 80", open.text());
    run(
        "reg",
        &["add", run_key, "/v", &task, "/d", &line, "/f", "/reg:64"],
    );
    let said = still_needed(open.text());
    run("reg", &["delete", run_key, "/v", &task, "/f", "/reg:64"]);
    assert!(said.is_err(), "{said:?}");
    let link = PathBuf::from(std::env::var("ProgramData").unwrap())
        .join(r"Microsoft\Windows\Start Menu\Programs\StartUp")
        .join(format!("{task}.lnk"));
    let script = format!(
        "$l=(New-Object -ComObject WScript.Shell).CreateShortcut('{}'); $l.TargetPath='{program}'; $l.Save()",
        link.display()
    );
    run("powershell", &["-NoProfile", "-Command", &script]);
    let said = still_needed(open.text());
    // Whoever may read a shortcut there can also keep it closed.
    let held = fs::OpenOptions::new().read(true).share_mode(0).open(&link);
    let closed = still_needed(open.text());
    drop(held.unwrap());
    // It can also lock only what is in it.
    let held = fs::File::open(&link).unwrap();
    held.lock().unwrap();
    let locked = still_needed(open.text());
    drop(held);
    fs::remove_file(&link).unwrap();
    assert!(said.is_err(), "{said:?}");
    assert!(closed.is_err(), "{closed:?}");
    assert!(locked.is_err(), "{locked:?}");
    // Windows runs any file in there.
    let script = link.with_extension("cmd");
    fs::write(&script, format!("@\"{program}\" -k\r\n")).unwrap();
    let said = still_needed(open.text());
    fs::remove_file(&script).unwrap();
    assert!(said.is_err(), "{said:?}");
    assert_eq!(still_needed(open.text()), Ok(()));
}

/// An item can name the folder through a link in a place that others can't change.
#[test]
fn a_link_to_a_folder_that_is_gone_still_names_it() {
    if !allowed() {
        return;
    }
    let (closed, open) = (
        Room::new("ProgramFiles", "link"),
        Room::new("ProgramData", "led-to"),
    );
    let link = format!(r"{}\plugins", closed.text());
    run("cmd", &["/c", "mklink", "/J", &link, open.text()]);
    let text = format!(r"{link}\orbit.exe");
    let data = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let value = ValueSnapshot {
        name: "Orbit".into(),
        vtype: 1,
        data,
    };
    let saved = Saved::RegValue { value };
    let names = |folder: &str| WindowsOps.names(&saved, None, folder);
    assert_eq!(names(open.text()), Ok(true));
    fs::remove_dir(&open.0).unwrap();
    assert_eq!(names(open.text()), Ok(true));
    assert_eq!(names(r"C:\ProgramData\ResidueTest-other"), Ok(false));
    let links = WindowsOps.links_in(&closed.0, closed.text()).unwrap();
    assert_eq!(links, [open.text()]);
    fs::remove_dir(&link).unwrap();
}

/// A deleted service looks like any other as long as a program has it open.
#[test]
fn a_service_that_only_waits_to_go_is_gone() {
    if !allowed() {
        return;
    }
    let name = format!("ResidueTest-going-{}", std::process::id());
    run(
        "sc",
        &[
            "create",
            &name,
            "binPath=",
            r"C:\Gone App\old.exe",
            "start=",
            "demand",
        ],
    );
    let t = Target::Service { name: name.clone() };
    assert_eq!(WindowsOps.present(&t), Ok(true));
    let saved = WindowsOps.capture(&t).unwrap();
    // SAFETY: plain calls with live strings; both handles are closed below.
    let (list, held) = unsafe {
        let list = OpenSCManagerW(None, None, SC_MANAGER_CONNECT).unwrap();
        let rights = SERVICE_QUERY_CONFIG | DELETE.0;
        (
            list,
            OpenServiceW(list, &HSTRING::from(&name), rights).unwrap(),
        )
    };
    WindowsOps.take(&t, &saved, Path::new("unused")).unwrap();
    let there = WindowsOps.present(&t);
    // SAFETY: our own handles, closed once.
    unsafe {
        CloseServiceHandle(held).unwrap();
        CloseServiceHandle(list).unwrap();
    }
    assert_eq!(there, Ok(false));
    WindowsOps
        .put_back(&t, &saved, Path::new("unused"), false)
        .unwrap();
    // Windows writes its permissions into its key now.
    let saved = WindowsOps.capture(&t).unwrap();
    WindowsOps.take(&t, &saved, Path::new("unused")).unwrap();
}

/// Others can have a right to change what is in a kept folder.
#[test]
fn a_kept_file_is_never_read_through_a_link() {
    if !allowed() {
        return;
    }
    let room = Room::new("LOCALAPPDATA", "kept");
    let (real, link) = (room.0.join("real"), room.0.join("link"));
    fs::create_dir(&real).unwrap();
    fs::write(real.join("a.txt"), b"alpha").unwrap();
    let (l, r) = (link.to_str().unwrap(), real.to_str().unwrap());
    run("cmd", &["/c", "mklink", "/J", l, r]);
    let read = |p: PathBuf, folder| WindowsOps.open_kept(&p, folder);
    let mut text = String::new();
    std::io::Read::read_to_string(&mut read(real.join("a.txt"), false).unwrap(), &mut text)
        .unwrap();
    assert_eq!(text, "alpha");
    assert!(read(real.clone(), true).is_ok());
    assert!(read(link.clone(), true).is_err());
    assert!(read(link.join("a.txt"), false).is_err());
}

/// A wrapper such as nssm keeps the folder it works in in its settings.
#[test]
fn a_service_is_also_the_folder_that_its_wrapper_works_in() {
    if !allowed() {
        return;
    }
    let shared = std::env::var("ProgramData").unwrap();
    let name = format!("ResidueTest-wrapped-{}", std::process::id());
    let cmd = r"C:\Windows\System32\cmd.exe";
    run(
        "sc",
        &["create", &name, "binPath=", cmd, "start=", "demand"],
    );
    let settings = format!(r"HKLM\SYSTEM\CurrentControlSet\Services\{name}\Parameters");
    let mut said = Vec::new();
    for (value, text) in [
        ("AppDirectory", format!(r"{shared}\ResidueGone")),
        (
            "AppParameters",
            format!(r"-c {shared}\ResidueGone\orbit.conf"),
        ),
        ("ServiceDll", format!(r"{shared}\ResidueGone\orbit")),
    ] {
        run("reg", &["add", &settings, "/v", value, "/d", &text, "/f"]);
        let saved = WindowsOps.capture(&Target::Service { name: name.clone() });
        said.push((
            value,
            saved.map(|s| worst(WindowsOps.starts(&s, None, false))),
        ));
        run("reg", &["delete", &settings, "/v", value, "/f"]);
    }
    run("sc", &["delete", &name]);
    for (value, s) in said {
        assert_eq!(s, Ok(Starts::NothingYet), "{value}");
    }
}

/// A protected script in a folder where anyone may add files, as folders in
/// ProgramData are by default, isn't one that others could replace.
#[test]
fn a_script_named_without_its_folder_is_not_open_before_it_goes() {
    if !allowed() {
        return;
    }
    let room = Room::new("ProgramData", "script");
    fs::write(room.0.join("server.js"), b"x").unwrap();
    let xml = format!(
        "<Exec><Command>C:\\Windows\\System32\\cmd.exe</Command><Arguments>server.js</Arguments><WorkingDirectory>{}</WorkingDirectory></Exec>",
        room.text()
    );
    let saved = Saved::Task { xml, sddl: None };
    let before = WindowsOps.starts(&saved, None, false);
    fs::remove_dir_all(&room.0).unwrap();
    let after = WindowsOps.starts(&saved, None, false);
    // What Store::starts_as_before asks: something is open now that was not before.
    let new = after
        .iter()
        .any(|(p, _)| !before.iter().any(|(b, _)| b == p));
    assert!(new, "{before:?} {after:?}");
}

/// Settings that can't be read whole still say what they say.
#[test]
fn a_service_key_with_an_odd_value_still_needs_its_folder() {
    if !allowed() {
        return;
    }
    let _alone = alone();
    let room = Room::new("ProgramData", "odd");
    let name = format!("ResidueTest-odd-{}", std::process::id());
    run(
        "sc",
        &[
            "create",
            &name,
            "binPath=",
            r"C:\Windows\System32\cmd.exe",
            "start=",
            "demand",
        ],
    );
    let script = format!(
        r#"$k='SYSTEM\CurrentControlSet\Services\{name}\Parameters'; $r=[Microsoft.Win32.Registry]::LocalMachine.CreateSubKey($k); $r.SetValue('AppDirectory','{}'); $r.Close();
Add-Type -Namespace W -Name R -MemberDefinition '[DllImport("advapi32",CharSet=CharSet.Unicode)] public static extern int RegSetKeyValueW(IntPtr h,string k,string v,int t,byte[] d,int n);';
exit [W.R]::RegSetKeyValueW([IntPtr]::new(-2147483646),$k,'Odd',1,[byte[]](65,0,66),3)"#,
        room.text()
    );
    run("powershell", &["-NoProfile", "-Command", &script]);
    let said = still_needed(room.text());
    run("sc", &["delete", &name]);
    assert!(said.is_err(), "{said:?}");
}

/// Windows looks for programs in more places than where it keeps commands.
#[test]
fn a_folder_that_windows_searches_for_programs_is_needed() {
    if !allowed() {
        return;
    }
    let _alone = alone();
    let room = Room::new("ProgramData", "search");
    let name = format!("ResidueTest-{}.exe", std::process::id());
    let current = r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion";
    let places = [
        (
            r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Environment".to_string(),
            "ResidueTest",
        ),
        (format!(r"{current}\App Paths\{name}"), "Path"),
        (format!(r"{current}\Uninstall\{name}"), "UninstallString"),
        (
            r"HKLM\SOFTWARE\Classes\ResidueTest.Doc\shell\open".to_string(),
            "Icon",
        ),
        // Snap-ins of an administrator's console, and the shell for who signs in from afar.
        (
            r"HKLM\SOFTWARE\Microsoft\MMC\SnapIns\FX:{ResidueTest}".to_string(),
            "ApplicationBase",
        ),
        (
            r"HKLM\SOFTWARE\WOW6432Node\Microsoft\ResidueTest".to_string(),
            "Library",
        ),
        (r"HKLM\SOFTWARE\OpenSSH\ResidueTest".to_string(), "Shell"),
        // What one person, or Windows' own account, starts.
        (
            r"HKCU\Software\Classes\ResidueTest.Doc\shell\open\command".to_string(),
            "Orbit",
        ),
        (r"HKU\.DEFAULT\Environment".to_string(), "ResidueTest"),
        // Setups of 32-bit programs write there.
        (
            r"HKLM\SOFTWARE\WOW6432Node\Chromium\NativeMessagingHosts\ResidueTest".to_string(),
            "Host",
        ),
    ];
    let began = std::time::Instant::now();
    assert_eq!(still_needed(room.text()), Ok(()));
    println!("looked everywhere in {:?}", began.elapsed());
    // The next folder of the same removal costs next to nothing.
    assert_eq!(WindowsOps.still_needed(room.text()), Ok(()));
    let began = std::time::Instant::now();
    assert_eq!(WindowsOps.still_needed(room.text()), Ok(()));
    println!("and once more in {:?}", began.elapsed());
    WindowsOps.done();
    for (key, value) in places {
        let text = format!(r"{}\bin", room.text());
        run("reg", &["add", &key, "/v", value, "/d", &text, "/f"]);
        let said = still_needed(room.text());
        run("reg", &["delete", &key, "/v", value, "/f"]);
        if key.contains("ResidueTest") {
            run("reg", &["delete", &key, "/f"]);
        }
        assert!(said.is_err(), "{key}: {said:?}");
    }
    let variable = "ProgramData";
    let name = room.0.file_name().unwrap().to_str().unwrap();
    // What starts with the person, a script and an address too.
    let own = PathBuf::from(std::env::var("APPDATA").unwrap())
        .join(r"Microsoft\Windows\Start Menu\Programs\Startup");
    fs::create_dir_all(&own).unwrap();
    let address = room.text().replace('\\', "/").replace('-', "%2D");
    for (name, text) in [
        (
            "ResidueTest.cmd",
            format!(r"@start {}\orbit.exe", room.text()),
        ),
        (
            "ResidueTest.url",
            format!("[InternetShortcut]\r\nURL=file:///{address}/run.bat\r\n"),
        ),
        (
            "ResidueTest.vbs",
            format!("s.Run s.ExpandEnvironmentStrings(\"%{variable}%\") & \"\\{name}\\run.exe\""),
        ),
    ] {
        fs::write(own.join(name), text).unwrap();
        let said = still_needed(room.text());
        fs::remove_file(own.join(name)).unwrap();
        assert!(said.is_err(), "{name}: {said:?}");
    }
    // A task that names it in the way of PowerShell, with the program from another place.
    let given = format!(r"-Command & $env:{variable}\{name}\run.ps1");
    let task = [
        "/create", "/f", "/sc", "once", "/st", "23:59", "/ru", "SYSTEM", "/tn",
    ];
    let command = format!("powershell.exe {given}");
    run(
        "schtasks",
        &[&task[..], &["ResidueTest-shell", "/tr", &command]].concat(),
    );
    let said = still_needed(room.text());
    run("schtasks", &["/delete", "/f", "/tn", "ResidueTest-shell"]);
    assert!(said.unwrap_err().to_string().contains("ResidueTest-shell"));
    // What Windows still does at the next restart, whoever's file is there by then.
    let file = room.0.join("orbit.dll");
    fs::write(&file, b"x").unwrap();
    let script = format!(
        r#"Add-Type -Namespace W -Name F -MemberDefinition '[DllImport("kernel32",CharSet=CharSet.Unicode)] public static extern bool MoveFileExW(string a,string b,int f);'; exit [int](-not [W.F]::MoveFileExW('{}',[NullString]::Value,4))"#,
        file.display()
    );
    run("powershell", &["-NoProfile", "-Command", &script]);
    let said = still_needed(room.text());
    let sessions = r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager";
    run(
        "reg",
        &[
            "delete",
            sessions,
            "/v",
            "PendingFileRenameOperations",
            "/f",
        ],
    );
    assert!(said.unwrap_err().to_string().contains("restart"));
    assert_eq!(still_needed(room.text()), Ok(()));
}

/// The same item, for the person alone: their own programs may change what is theirs, and
/// others may not put a program where nothing is.
#[test]
fn an_entry_of_one_person_is_theirs_to_change() {
    if !allowed() {
        return;
    }
    let shared = std::env::var("ProgramData").unwrap();
    let own = Room::new("LOCALAPPDATA", "theirs");
    let program = own.0.join("orbit.exe");
    fs::write(&program, b"x").unwrap();
    let ask = |command: String| {
        let value = ValueSnapshot {
            name: "Orbit".into(),
            vtype: 1,
            data: command.encode_utf16().flat_map(u16::to_le_bytes).collect(),
        };
        worst(WindowsOps.starts(&Saved::RegValue { value }, None, true))
    };
    assert_eq!(ask(format!("\"{}\"", program.display())), Starts::Safely);
    let gone = format!(r"{shared}\ResidueGone\orbit.exe");
    assert_eq!(ask(gone), Starts::NothingYet);
}

/// Only who can put another folder in its place matters, not who can add to it.
#[test]
fn a_folder_counts_by_who_can_take_its_place() {
    if !allowed() {
        return;
    }
    let room = Room::new("ProgramData", "place");
    assert_eq!(WindowsOps.others_decide(room.text()), Starts::Safely);
    let file = room.0.join("new.exe");
    assert_eq!(starts(file.to_str().unwrap()), Starts::NothingYet);
    let gone = format!("{}-gone", room.text());
    assert_eq!(WindowsOps.others_decide(&gone), Starts::NothingYet);
    let mine = Room::new("LOCALAPPDATA", "place");
    assert_eq!(WindowsOps.others_decide(mine.text()), Starts::SomethingOpen);
}

/// A link that only administrators can change is no reason to excuse what it leads to later.
#[test]
fn what_starts_through_a_link_is_judged_where_it_really_is() {
    if !allowed() {
        return;
    }
    let closed = Room::new("ProgramFiles", "versions");
    let first = closed.0.join("v1");
    fs::create_dir(&first).unwrap();
    fs::write(first.join("orbit.exe"), b"x").unwrap();
    let link = format!(r"{}\current", closed.text());
    run(
        "cmd",
        &["/c", "mklink", "/J", &link, &first.to_string_lossy()],
    );
    let through = |link: &str| starts(&format!(r"{link}\orbit.exe"));
    assert_eq!(through(&link), Starts::Safely);
    // The same link, and it leads to a place where anyone can put a program.
    fs::remove_dir(&link).unwrap();
    let open = Room::new("ProgramData", "versions");
    run("cmd", &["/c", "mklink", "/J", &link, open.text()]);
    let now = through(&link);
    assert_eq!(now, Starts::NothingYet);
    let program = open.0.join("orbit.exe");
    fs::write(&program, b"x").unwrap();
    // An administrator's, which nobody else can change, though it is in an open folder.
    let now = through(&link);
    assert_eq!(now, Starts::Safely);
    run(
        "icacls",
        &[&program.to_string_lossy(), "/grant", "*S-1-5-32-545:M"],
    );
    let now = through(&link);
    assert_eq!(now, Starts::SomethingOpen);
    fs::remove_dir(&link).unwrap();
    // One that others can lead elsewhere.
    let theirs = format!(r"{}\current", open.text());
    run(
        "cmd",
        &["/c", "mklink", "/J", &theirs, &first.to_string_lossy()],
    );
    let now = through(&theirs);
    fs::remove_dir(&theirs).unwrap();
    assert_eq!(now, Starts::SomethingOpen);
}
