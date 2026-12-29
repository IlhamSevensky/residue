//! The recording service end to end: the real program as a real service, installers that
//! nobody told it about, and records that Residue makes of what it wrote down. It changes
//! the machine it runs on, so it only runs where `RESIDUE_PLANT_TESTS=1` is set (CI).
#![cfg(windows)]

mod common;

use residue_winsys::Listed;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use common::*;
use residue_core::channel::Channel;
use residue_watch::note::{Kind, Note, Stage};
use residue_winops::recorder::{self, State};
use residue_winops::{machine, own};
use winreg::enums::*;
use winreg::RegKey;

fn powershell(script: &str) -> String {
    let said = run("pwsh", &["-NoProfile", "-Command", script]);
    println!("> {script}\n{said}");
    said
}

/// Builds the service's program and puts it where setup would.
fn put_in_place() -> PathBuf {
    let mut cargo = Command::new(env!("CARGO"));
    cargo.args(["build", "--locked", "-p", "residue-recorder"]);
    let target = Path::new(env!("CARGO_BIN_EXE_residue")).parent().unwrap();
    if target.ends_with("release") {
        cargo.arg("--release");
    }
    assert!(cargo.status().unwrap().success());
    let dir = PathBuf::from(own::usual_place());
    machine::lock_down(&dir).unwrap();
    let name = Channel::current().recorder_name();
    std::fs::copy(target.join("residue-recorder.exe"), dir.join(name)).unwrap();
    dir
}

/// The rights that Windows gives for its own reports, as it keeps them.
fn rights() -> Vec<Vec<u8>> {
    let key = r"SYSTEM\CurrentControlSet\Control\WMI\Security";
    let key = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(key).unwrap();
    [
        "22fb2cd6-0e7b-422b-a0c7-2fad1fd0e716",
        "edd08927-9cc4-4e65-b970-c2560fb5c289",
        "70eb4f03-c1de-4f73-a051-33d13d5413bd",
        "2e8b41f7-c6d9-4a35-b07e-91d35af2684c",
    ]
    .iter()
    .map(|name| {
        key.get_raw_value(name)
            .map(|v| v.bytes.to_vec())
            .unwrap_or_default()
    })
    .collect()
}

/// What Windows keeps for the service's account: two rules in its firewall, a folder, and a
/// line about that.
fn traces_of(name: &str) -> Vec<String> {
    let machine = RegKey::predef(HKEY_LOCAL_MACHINE);
    let rules = r"SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\RestrictedServices\Configurable\System";
    let rules = machine.open_subkey(rules).unwrap();
    let rules = rules.values().flatten().map(|(_, v)| v.to_string());
    let mut all: Vec<String> = rules
        .filter(|r| r.contains(&format!("Svc={name}|")))
        .collect();
    let folder = env("SystemRoot").join("ServiceProfiles").join(name);
    // Windows keeps the account's settings open until it restarts, and deletes them then.
    let session = machine
        .open_subkey(r"SYSTEM\CurrentControlSet\Control\Session Manager")
        .unwrap();
    let queue: Vec<String> = session
        .get_value("PendingFileRenameOperations")
        .unwrap_or_default();
    let at_restart = |p: &Path| {
        // Windows writes `*1\??\C:\...`.
        let name = format!(r"\??\{}", p.display()).to_lowercase();
        queue.iter().any(|q| q.to_lowercase().ends_with(&name))
    };
    let mut look = vec![folder];
    while let Some(p) = look.pop().filter(|p| p.exists()) {
        if !at_restart(&p) {
            all.push(p.display().to_string());
            break;
        }
        let is_dir = p.is_dir();
        println!("goes with the next start: {}", p.display());
        look.extend(
            is_dir
                .then(|| std::fs::read_dir(p).unwrap().flatten().map(|e| e.path()))
                .into_iter()
                .flatten(),
        );
    }
    let list = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList";
    let list = machine.open_subkey(list).unwrap();
    for sid in list.keys().flatten() {
        let of = list.open_subkey(&sid).unwrap();
        let path: String = of.get_value("ProfileImagePath").unwrap_or_default();
        all.extend(path.ends_with(name).then_some(sid));
    }
    println!("{name} has {all:#?}");
    all
}

/// How often the account of a service is named in there. Its number begins the same.
fn services_in(rights: &[u8]) -> usize {
    let begin = [1, 6, 0, 0, 0, 0, 0, 5, 80, 0, 0, 0];
    rights.windows(begin.len()).filter(|w| *w == begin).count()
}

fn notes() -> Vec<Note> {
    recorder::notes().unwrap().notes()
}

fn wait_until<T>(what: &str, seconds: u64, mut look: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(t) = look() {
            println!("{what} after {:.1} s", start.elapsed().as_secs_f32());
            return t;
        }
        assert!(
            start.elapsed() < Duration::from_secs(seconds),
            "{what} didn't come: {:#?}",
            notes()
        );
        std::thread::sleep(Duration::from_millis(250));
    }
}

fn finished(what: &str) -> Note {
    let done = || notes().into_iter().find(|n| n.stage == Stage::Done);
    let n = wait_until(what, 200, done);
    println!(
        "{:?} of {} by {:?}, heard after {} ms, {} programs, {} things, {} ends, lost {}, {:?}, {:?}",
        n.kind,
        n.setup,
        n.person,
        n.heard_from - n.started,
        n.ledger.procs.len(),
        n.ledger.count(),
        n.ledger.ends().count(),
        n.lost,
        n.gaps,
        n.entries,
    );
    for e in n.ledger.ends() {
        println!("only the end: {}", e.end);
    }
    n
}

#[test]
fn a_service_records_what_nobody_told_it_about() {
    let Some(dir) = installers() else { return };
    clean();
    let _ = recorder::turn_off(true);
    let before = rights();
    let place = put_in_place();
    let here = place.to_string_lossy().into_owned();
    let name = Channel::current().service_name();
    what_an_older_residue_left_goes(name, &here);
    let start = Instant::now();
    recorder::turn_on(&here).unwrap();
    println!("switched on in {:?}", start.elapsed());
    let folder = recorder::notes().unwrap();
    powershell(&format!(
        "sc.exe qc {name}; sc.exe qprivs {name}; sc.exe qsidtype {name}; sc.exe qfailure {name}; sc.exe qdescription {name}; icacls '{}'",
        folder.path().display()
    ));
    let uses = format!(
        "$p = Get-Process -Name (Get-Item '{}').BaseName; '{{0:n1}} MB private, {{1:n1}} MB in use, {{2:n2}} s CPU' -f ($p.PrivateMemorySize64/1MB), ($p.WorkingSet64/1MB), $p.CPU",
        recorder::program_in(&here).display()
    );
    powershell(&uses);
    // Switching it on once more changes nothing.
    let start = Instant::now();
    recorder::turn_on(&here).unwrap();
    println!("once more in {:?}", start.elapsed());
    let start = Instant::now();
    recorder::pause().unwrap();
    println!("stopped in {:?}", start.elapsed());
    recorder::start().unwrap();
    println!("and started in {:?}", start.elapsed());
    let given = rights();
    for (was, is) in before.iter().zip(&given) {
        assert_eq!(services_in(is), services_in(was) + 1);
    }

    // Two clicks in the Downloads folder.
    let downloads = env("USERPROFILE").join("Downloads");
    std::fs::create_dir_all(&downloads).unwrap();
    let setup = downloads.join("harbor-1.0.exe");
    std::fs::copy(dir.join(r"out\harbor-1.0.exe"), &setup).unwrap();
    let args = format!("{SILENT} /ALLUSERS");
    let args: Vec<&str> = args.split(' ').collect();
    run(&setup, &args);
    let app = env("ProgramFiles").join("Residue Test Harbor");
    wait_for(&app.join("unins000.exe"));
    let first_run = env("APPDATA").join("ZqFirstRun");
    let made = first_run.display().to_string();
    // Apps ask for a folder without a look whether it is there, and write over their files.
    let there = env("APPDATA").join("ZqWasThere");
    std::fs::create_dir_all(&there).unwrap();
    std::fs::write(there.join("a.txt"), b"older").unwrap();
    let (old, file) = (there.display(), there.join("a.txt"));
    let (old, file) = (old.to_string(), file.display().to_string());
    let line = [
        "/c", "mkdir", &made, "&", "mkdir", &old, "&", "echo", "x", ">", &file,
    ];
    run(app.join("harbor.exe"), &line);
    assert_ne!(std::fs::read(&file).unwrap(), b"older");
    let note = finished("the note about Harbor");
    assert_eq!(note.kind, Kind::Setup);
    assert!(note.person.is_some() && note.gaps.is_empty());
    powershell(&uses);
    let said = residue(&["recordings"]);
    assert!(said.contains("Residue Test Harbor"), "{said}");
    // Something else on this machine may be installing itself right now.
    let left = notes();
    println!(
        "left: {:?}",
        left.iter().map(|n| &n.setup).collect::<Vec<_>>()
    );
    assert!(!left.iter().any(|n| n.id == note.id), "picked up");
    residue(&["recordings"]);
    let rec = record_of("Residue Test Harbor").unwrap();
    assert_eq!(rec["installs"].as_array().unwrap().len(), 1, "only once");
    let rec = record_of("Residue Test Harbor").expect("no record");
    println!("{rec:#}");
    assert_eq!(rec["app"]["id"], "HKLM:64:ResidueTestHarbor_is1");
    assert_eq!(rec["installs"][0]["complete"], true, "{}", rec["not_read"]);
    assert_eq!(rec["installs"][0]["automatic"], true);
    assert_eq!(rec["installs"][0]["setup"], "harbor-1.0.exe");
    // The same as a recording by hand finds.
    for (what, kind) in [
        (
            r"Program Files\Residue Test Harbor",
            "created_during_install",
        ),
        ("ResidueTestSailor", "created_during_install"),
        ("ZqFirstRun", "created_during_install"),
        ("Residue Test Harbor Works", "created_during_install"),
        (
            r"WOW6432Node\Residue Test Harbor 32",
            "created_during_install",
        ),
        ("ResidueTest.Harbor", "created_during_install"),
        ("ResidueTestHarbor_is1", "created_during_install"),
        ("Residue Test Harbor.lnk", "created_during_install"),
        (r"CurrentVersion\Run", "linked_during_install"),
        ("ResidueTestHarborTask", "linked_during_install"),
    ] {
        let w = why(&rec, "items", what).unwrap_or_else(|| panic!("{what} is missing"));
        assert!(w.contains(&kind.to_string()), "{what}: {w:?}");
    }

    assert!(!rec.to_string().contains("ZqWasThere"), "{rec:#}");
    std::fs::remove_dir_all(&there).unwrap();

    a_crash_in_the_middle(dir, &uses);

    // Uninstalling isn't recorded.
    uninstall_harbor(&app);
    run("msiexec", &["/x", &at(dir, "vale.msi"), "/qn"]);
    std::thread::sleep(Duration::from_secs(40));
    let ours = |n: &Note| n.stage == Stage::Done && n.setup.contains("Residue Test");
    assert!(!notes().iter().any(ours), "{:#?}", notes());

    recorder::turn_off(true).unwrap();
    assert_eq!(recorder::state(), State::Off);
    assert!(!folder.path().exists());
    assert_eq!(traces_of(name), [""; 0]);
    for (was, is) in before.iter().zip(rights()) {
        assert_eq!(services_in(&is), services_in(was));
    }
    let session = run("logman", &["query", "-ets"]);
    assert!(!session.contains("recorder"), "{session}");
    let _ = std::fs::remove_file(setup);
    std::fs::remove_dir_all(place).unwrap();
}

/// It took off the service and its rights alone. The next one cleans up after it.
fn what_an_older_residue_left_goes(name: &str, here: &str) {
    recorder::turn_on(here).unwrap();
    assert_eq!(traces_of(name).len(), 4, "two rules, a folder and its line");
    recorder::sweep(here);
    assert_eq!(traces_of(name).len(), 4, "the service is still there");
    recorder::pause().unwrap();
    run("sc.exe", &["delete", name]);
    assert_eq!(recorder::state(), State::Off);
    recorder::sweep(here);
    assert_eq!(traces_of(name), [""; 0]);
}

fn at(dir: &Path, file: &str) -> String {
    dir.join(file).display().to_string()
}

/// Someone ends the service by force while Windows Installer works. It comes back by
/// itself, goes on, and says that something may be missing.
fn a_crash_in_the_middle(dir: &Path, uses: &str) {
    let listens = || recorder::health().and_then(|h| h.listens_since);
    let first = listens().unwrap();
    run("msiexec", &["/i", &at(dir, "vale.msi"), "/qn"]);
    // It writes down what it has every ten seconds.
    // Windows can be updating something of its own at the same time.
    let vale = |n: &Note| n.setup.to_lowercase().ends_with("msiexec.exe");
    let first_note = || notes().into_iter().find(vale);
    wait_until("a first note about Vale", 30, first_note);
    let program = Channel::current().recorder_name();
    run("taskkill", &["/f", "/im", program]);
    wait_until("the service", 60, || listens().filter(|l| *l > first));
    let app = env("ProgramFiles").join(r"Residue Test Vale\vale.exe");
    run(app, &["/c", "exit"]);
    let n = finished("the note about Vale");
    assert_eq!(n.gaps.len(), 1);
    powershell(uses);
    residue(&["recordings"]);
    let rec = record_of("Residue Test Vale").expect("no record");
    println!("{rec:#}");
    assert_eq!(rec["installs"][0]["complete"], false);
    for what in [r"Program Files\Residue Test Vale", "ResidueTestValeSvc"] {
        assert!(why(&rec, "items", what).is_some(), "{what} is missing");
    }
}
