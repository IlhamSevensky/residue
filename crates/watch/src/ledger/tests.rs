use super::*;
use residue_core::Hive;

#[test]
fn the_line_in_installed_apps() {
    let list = r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall";
    assert_eq!(entry_in(list), None);
    let line = format!(r"{list}\Orbit");
    assert_eq!(entry_in(&line), Some(line.as_str()));
    assert_eq!(entry_in(&format!(r"{line}\Info")), Some(line.as_str()));
    assert!(is_entry(&line) && !is_entry(&format!(r"{line}\Info")));
    assert_eq!(entry_in(r"Software\Uninstall\Orbit"), None);
    assert_eq!(entry_in(r"CurrentVersion\Run\Uninstall\x"), None);
}

fn ev(pid: u32, change: Change) -> Event {
    Event::new(pid, change)
}
fn started(pid: u32, parent: u32, image: &str) -> Event {
    ev(
        pid,
        Change::Started {
            parent,
            image: image.into(),
        },
    )
}
fn folder(pid: u32, path: &str) -> Event {
    ev(
        pid,
        Change::Created {
            path: path.into(),
            folder: true,
        },
    )
}
fn file(pid: u32, path: &str) -> Event {
    ev(
        pid,
        Change::Created {
            path: path.into(),
            folder: false,
        },
    )
}
fn renamed(pid: u32, from: Option<&str>, to: &str) -> Event {
    ev(
        pid,
        Change::Renamed {
            from: from.map(Into::into),
            to: to.into(),
        },
    )
}
fn key(path: &str) -> Key {
    Key {
        hive: Hive::LocalMachine,
        path: path.into(),
    }
}
fn run(events: Vec<Event>) -> Ledger {
    let mut l = Ledger::new(&[
        (4, 0, String::new()),
        (600, 4, r"C:\Windows\System32\services.exe".into()),
        (900, 4, r"C:\Windows\explorer.exe".into()),
        (950, 900, r"C:\Apps\Steam\steam.exe".into()),
    ]);
    events.into_iter().for_each(|e| l.take(e));
    l
}
fn ours(l: &Ledger, trail: &Trail) -> Vec<String> {
    let crew = l.crew(trail);
    l.paths()
        .filter(|m| crew.ours.contains(&m.by))
        .map(|m| m.path.clone())
        .collect()
}
fn setup(l: &Ledger, pid: u32) -> Trail {
    Trail {
        setup: l.find(pid),
        windows_dir: r"C:\Windows".into(),
        ..Default::default()
    }
}

#[test]
fn children_count_and_other_programs_do_not() {
    let l = run(vec![
        started(10, 900, r"C:\Users\Ann\Downloads\setup.exe"),
        started(11, 10, r"C:\Users\Ann\AppData\Local\Temp\is-1\setup.tmp"),
        started(20, 900, r"C:\Program Files\Browser\browser.exe"),
        folder(11, r"C:\Program Files\Harbor"),
        file(11, r"C:\Program Files\Harbor\harbor.exe"),
        folder(20, r"C:\Users\Ann\AppData\Local\Browser2"),
        started(12, 11, r"C:\Windows\System32\cmd.exe"),
        folder(12, r"C:\ProgramData\Sailor"),
    ]);
    assert_eq!(
        ours(&l, &setup(&l, 10)),
        [r"C:\Program Files\Harbor", r"C:\ProgramData\Sailor"]
    );
    assert_eq!(l.paths().count(), 3, "files go with their folder");
}

#[test]
fn a_process_number_used_again_is_someone_else() {
    let l = run(vec![
        started(10, 900, r"C:\setup.exe"),
        ev(10, Change::Ended),
        started(10, 900, r"C:\other.exe"),
        folder(10, r"C:\ProgramData\Other"),
    ]);
    let first = l.procs.iter().position(|p| p.image.ends_with("setup.exe"));
    let t = Trail {
        setup: first,
        ..Default::default()
    };
    assert!(ours(&l, &t).is_empty());
}

#[test]
fn the_first_run_of_the_new_app_counts() {
    let l = run(vec![
        started(10, 900, r"C:\setup.exe"),
        folder(10, r"C:\Games\Breeze"),
        ev(10, Change::Ended),
        // Opened from the Start menu by the user.
        started(30, 900, r"C:\Games\Breeze\bin\wind.exe"),
        folder(30, r"C:\Users\Ann\AppData\Local\breeze-cache"),
    ]);
    assert_eq!(
        ours(&l, &setup(&l, 10)),
        [
            r"C:\Games\Breeze",
            r"C:\Users\Ann\AppData\Local\breeze-cache"
        ]
    );
}

/// Setups that add something to the desktop end it and start it again.
#[test]
fn what_is_done_on_the_desktop_afterwards_is_the_persons() {
    let l = run(vec![
        started(10, 900, r"C:\setup.exe"),
        folder(10, r"C:\Apps\Zephyr"),
        started(50, 10, r"C:\Windows\explorer.exe"),
        folder(50, r"D:\Photos\Trip"),
        started(51, 50, r"D:\Tools\paint.exe"),
        folder(51, r"D:\Work\Novel"),
        // The new app, opened from there.
        started(52, 50, r"C:\Apps\Zephyr\zephyr.exe"),
        folder(52, r"C:\ProgramData\Zephyr"),
    ]);
    let mut all = ours(&l, &setup(&l, 10));
    all.sort();
    assert_eq!(all, [r"C:\Apps\Zephyr", r"C:\ProgramData\Zephyr"]);
}

#[test]
fn a_browser_the_setup_opens_is_left_out() {
    let l = run(vec![
        started(10, 900, r"C:\setup.exe"),
        started(40, 10, r"C:\Program Files\Browser\browser.exe"),
        folder(40, r"C:\Users\Ann\AppData\Local\Browser\Profile 2"),
    ]);
    let mut t = setup(&l, 10);
    assert_eq!(ours(&l, &t).len(), 1);
    t.other_apps = vec![r"C:\Program Files\Browser".into()];
    assert!(ours(&l, &t).is_empty());
}

#[test]
fn windows_installer_counts_unless_someone_else_uses_it_too() {
    let msi = r"C:\Windows\System32\msiexec.exe";
    let mut events = vec![
        started(10, 900, r"C:\setup.exe"),
        started(11, 10, msi),
        started(700, 600, msi),
        started(701, 700, r"C:\Windows\SysWOW64\msiexec.exe"),
        folder(700, r"C:\Program Files\Vale"),
        folder(701, r"C:\ProgramData\Vale"),
    ];
    let l = run(events.clone());
    let c = l.crew(&setup(&l, 10));
    assert!(c.shared.is_empty());
    assert_eq!(ours(&l, &setup(&l, 10)).len(), 2);

    events.insert(0, started(50, 900, msi));
    let l = run(events);
    let c = l.crew(&setup(&l, 10));
    assert_eq!(c.shared.len(), 2);
    assert!(ours(&l, &setup(&l, 10)).is_empty());
}

/// Windows Installer runs a custom action that carries a setup's name during the install. It
/// belongs to that install, not to a competing setup, so the installer's work still counts as
/// the setup's own.
#[test]
fn a_custom_action_of_the_installer_does_not_make_its_work_unsure() {
    let msi = r"C:\Windows\System32\msiexec.exe";
    let l = run(vec![
        started(10, 900, r"C:\setup.exe"),
        started(11, 10, msi),
        started(700, 600, msi),
        started(800, 700, r"C:\Program Files\Vale\CptInstall.exe"),
        folder(700, r"C:\Program Files\Vale"),
        folder(800, r"C:\ProgramData\Vale"),
    ]);
    let c = l.crew(&setup(&l, 10));
    assert!(c.shared.is_empty(), "{c:?}");
    let mine = ours(&l, &setup(&l, 10));
    assert!(
        mine.contains(&r"C:\Program Files\Vale".to_string()),
        "{mine:?}"
    );
    assert!(
        mine.contains(&r"C:\ProgramData\Vale".to_string()),
        "{mine:?}"
    );
}

/// The report of a start can come from any program. Windows starts what an administrator typed
/// a password for, and that goes on in the administrator's account.
#[test]
fn another_persons_program_is_not_started_by_the_setup() {
    let of = |person: Option<&str>, e: Event| Event {
        person: person.map(Into::into),
        ..e
    };
    let (ann, bob) = ("S-1-5-21-1-2-3-1001", "S-1-5-21-1-2-3-1002");
    let setup_and = |first: Option<&str>| {
        run(vec![
            of(Some(ann), started(10, 900, r"C:\setup.exe")),
            of(first, started(11, 10, r"C:\Temp\inner.exe")),
            of(Some(bob), started(12, 11, r"C:\Temp\deeper.exe")),
            folder(12, r"C:\ProgramData\Harbor"),
        ])
    };
    let said = setup_and(Some(bob));
    assert!(ours(&said, &setup(&said, 10)).is_empty());
    let by_windows = setup_and(None);
    assert_eq!(
        ours(&by_windows, &setup(&by_windows, 10)),
        [r"C:\ProgramData\Harbor"]
    );
}

#[test]
fn without_a_setup_program_the_new_entry_leads_to_it() {
    let entry = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Harbor";
    let made = |pid| ev(pid, Change::KeyCreated { key: key(entry) });
    let l = run(vec![
        started(10, 900, r"C:\Downloads\Harbor.exe"),
        started(11, 10, r"C:\Temp\inner.exe"),
        folder(10, r"C:\ProgramData\Harbor"),
        made(11),
    ]);
    let t = Trail {
        entries: vec![key(entry)],
        windows_dir: r"C:\Windows".into(),
        ..Default::default()
    };
    assert_eq!(ours(&l, &t), [r"C:\ProgramData\Harbor"]);
    // A launcher that ran before does other things as well.
    let l = run(vec![folder(950, r"C:\ProgramData\Harbor"), made(950)]);
    assert!(ours(&l, &t).is_empty());
}

#[test]
fn renames_and_deletions() {
    let l = run(vec![
        started(10, 900, r"C:\setup.exe"),
        folder(10, r"C:\Temp\x"),
        file(10, r"C:\Temp\x\a.lnk"),
        renamed(10, Some(r"C:\Temp\x\a.lnk"), r"C:\Desk\a.lnk"),
        folder(10, r"C:\Stage"),
        renamed(10, Some(r"C:\Stage"), r"C:\Apps\Final"),
        ev(
            10,
            Change::Deleted {
                path: r"C:\Temp\x".into(),
            },
        ),
        // An older folder that the setup only renamed.
        renamed(10, Some(r"C:\Apps\Old"), r"C:\Apps\Old.bak"),
        // A new file inside an older folder moves along.
        file(10, r"C:\Data\Keep\new.ini"),
        renamed(10, Some(r"C:\Data\Keep"), r"C:\Data\Kept"),
    ]);
    let all: Vec<_> = l.paths().map(|m| (m.path.as_str(), m.moved)).collect();
    assert_eq!(
        all,
        [
            (r"C:\Apps\Final", false),
            (r"C:\Apps\Old.bak", true),
            (r"C:\Data\Kept", true),
            (r"C:\Data\Kept\new.ini", false),
            (r"C:\Desk\a.lnk", false),
        ]
    );
}

#[test]
fn keys_keep_only_the_outermost() {
    let made = |k: &str| ev(10, Change::KeyCreated { key: key(k) });
    let l = run(vec![
        started(10, 900, r"C:\setup.exe"),
        made(r"SOFTWARE\Vendor"),
        made(r"SOFTWARE\Vendor\App"),
        made(r"SOFTWARE\Gone\Sub"),
        ev(
            10,
            Change::KeyDeleted {
                key: key(r"SOFTWARE\Gone"),
            },
        ),
    ]);
    let all: Vec<_> = l.keys().map(|k| k.key.path.as_str()).collect();
    assert_eq!(all, [r"SOFTWARE\Vendor"]);
    assert!(l.key_maker(&key(r"Software\vendor\App\Deep")).is_some());
}

/// Some letters take more or less room in small than in capital, such as `İ` and the sign
/// for kelvin.
#[test]
fn a_renamed_folder_with_letters_that_change_their_length() {
    for letter in ["\u{212a}", "\u{130}"] {
        for many in 1..6 {
            let old = format!(r"C:\{}", letter.repeat(many));
            let l = run(vec![
                started(10, 900, r"C:\Downloads\Setup.exe"),
                file(10, &format!("{old}\\\u{130}\u{130}\\a.txt")),
                renamed(10, Some(&old), r"C:\Orbit"),
            ]);
            let paths: Vec<_> = l.paths().map(|m| m.path.as_str()).collect();
            assert!(
                paths.contains(&"C:\\Orbit\\\u{130}\u{130}\\a.txt"),
                "{paths:?}"
            );
        }
    }
}

/// A setup puts the person's older folder into its own new one, gives that another name and
/// takes the older one out again.
#[test]
fn what_is_older_stays_older_under_another_name() {
    let l = run(vec![
        started(10, 900, r"C:\Downloads\Setup.exe"),
        folder(10, r"C:\Orbit.new"),
        renamed(10, Some(r"C:\Orbit\data"), r"C:\Orbit.new\data"),
        renamed(10, Some(r"C:\Orbit.new"), r"C:\Orbit"),
        renamed(10, Some(r"C:\Orbit\data"), r"C:\Zephyr\data"),
    ]);
    let data = l.paths().find(|m| m.path == r"C:\Zephyr\data").unwrap();
    assert!(data.moved, "{data:?}");
}

/// A program that starts others without end must not use up the memory, and asking whose
/// work it is stays quick.
#[test]
fn more_programs_than_any_setup_starts() {
    let setup_of = |n: u32| {
        let mut all = vec![started(10, 900, r"C:\Downloads\Setup.exe")];
        for pid in 1000..1000 + n {
            all.push(started(pid, 10, r"C:\Downloads\part.exe"));
            let key = key(&format!(
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{pid}"
            ));
            all.push(ev(pid, Change::KeyReopened { key }));
        }
        run(all)
    };
    let l = setup_of(400);
    assert!(!l.overflow);
    let l = setup_of(30_000);
    assert!(l.overflow);
    assert!(l.procs.len() <= MAX_PROCS && l.reopened.len() <= MAX_REOPENED);
    // What came later than that is nobody's.
    assert_eq!(l.find(30_500), None);
    assert!(l.crew(&setup(&l, 10)).ours.len() > MAX_PROCS / 2);
}

/// Every second it is asked again, so it must not take longer than that, whatever a
/// program does to the list.
#[test]
fn thousands_of_programs_are_told_apart_quickly() {
    let shapes: [fn(u32) -> (u32, String); 3] = [
        // The same part again and again.
        |_| (10, r"C:\Downloads\part.exe".into()),
        // One starts the next, last ones first in the list of the setup's own.
        |n| (999 + n, format!(r"C:\Downloads\part{n}.exe")),
        // Each made by the one before it, and started by something else.
        |n| (900, format!(r"C:\Apps\{n}\part.exe")),
    ];
    for shape in shapes {
        let mut all = vec![started(10, 900, r"C:\Downloads\Setup.exe")];
        all.push(file(10, r"C:\Apps\0\part.exe"));
        for n in 0..9_000 {
            let (parent, image) = shape(n);
            let parent = if n == 0 { 10 } else { parent };
            all.push(started(1000 + n, parent, &image));
            all.push(file(1000 + n, &format!(r"C:\Apps\{}\part.exe", n + 1)));
        }
        let l = run(all);
        let before = std::time::Instant::now();
        assert!(l.crew(&setup(&l, 10)).ours.len() > 9_000);
        assert!(before.elapsed().as_millis() < 1_000);
    }
}

/// Any program can delete, rename and make without end.
#[test]
fn thousands_of_changes_to_a_long_list_are_quick() {
    let mut l = run(vec![started(10, 900, r"C:\Downloads\Setup.exe")]);
    let place = |n: u32| key(&format!(r"SOFTWARE\Classes\Interface\{n}"));
    for n in 0..50_000 {
        l.take(ev(10, Change::KeyCreated { key: place(n) }));
        l.take(file(10, &format!(r"C:\Orbit\{n}.txt")));
    }
    let before = std::time::Instant::now();
    for n in 100_000..102_000 {
        l.take(ev(10, Change::KeyDeleted { key: place(n) }));
    }
    assert!(before.elapsed().as_millis() < 1_000);
    assert_eq!(l.keys().count(), 50_000);
    let all = key(r"software\classes\INTERFACE");
    l.take(ev(10, Change::KeyDeleted { key: all }));
    assert_eq!(l.keys().count(), 0);

    let before = std::time::Instant::now();
    for n in 0..200 {
        let from = if n == 0 { "Orbit" } else { &n.to_string() };
        let to = format!(r"C:\{}\x", n + 1);
        l.take(renamed(10, Some(&format!(r"C:\{from}")), &to));
    }
    assert!(before.elapsed().as_secs() < 10);
    assert!(l.overflow);
}

#[test]
fn names_do_not_grow_by_being_moved() {
    let long = "x".repeat(900);
    let mut l = run(vec![file(10, r"C:\Orbit\a.txt")]);
    for n in 0..20 {
        let (from, to) = (format!(r"C:\{n}"), format!(r"C:\{}\{long}", n + 1));
        let from = if n == 0 { r"C:\Orbit" } else { &from };
        l.take(renamed(10, Some(from), &to));
    }
    assert!(l.paths().all(|m| m.path.len() <= MAX_NAME));

    // Nor do those of older things that were moved along.
    let mut l = run(vec![folder(10, r"C:\x")]);
    for n in 0..100 {
        let to = format!(r"C:\x\{n}");
        l.take(renamed(10, Some(&format!(r"C:\old{n}")), &to));
    }
    assert_eq!(l.older.len(), 100);
    for _ in 0..20 {
        l.take(renamed(10, Some(r"C:\x"), &format!(r"C:\x\{long}")));
    }
    assert!(l.older.iter().all(|o| o.len() <= MAX_NAME));
    assert!(l.overflow);
}

#[test]
fn a_program_that_nobody_started_is_not_believed() {
    let mut l = Ledger::new(&[(4, 0, "System".into()), (8, 4, "smss.exe".into())]);
    assert!(l.holds_together());
    l.procs[1].parent = Some(7);
    assert!(!l.holds_together());
}

#[test]
fn the_number_of_the_setup_was_another_programs_a_moment_before() {
    let mut l = Ledger::new(&[]);
    l.take(started(10, 1, r"C:\Tools\short.exe"));
    l.take(ev(10, Change::Ended));
    l.take(started(10, 1, r"C:\Users\Ann\Downloads\orbit-setup.exe"));
    let i = l.last_new(10).unwrap();
    assert!(l.procs[i].image.ends_with("orbit-setup.exe"));
    l.resume(&[]);
    assert_eq!(l.find(u32::MAX), None, "no program has this number");
}

/// Any program can say that it has just made one.
#[test]
fn a_folder_of_many_is_nobodys() {
    for path in [
        r"C:\",
        r"C:\Users",
        r"C:\Users\Ann",
        r"C:\Users\Ann\AppData",
        r"D:\Program Files (x86)",
        r"C:\ProgramData",
        r"C:\Program Files\Common Files",
    ] {
        let mut l = Ledger::new(&[]);
        l.take(started(10, 1, r"C:\Users\Ann\Downloads\orbit-setup.exe"));
        l.take(folder(10, path));
        assert_eq!(l.paths().count(), 0, "{path}");
        l.take(folder(10, &format!(r"{path}\Orbit\bin")));
        assert_eq!(l.paths().count(), 1, "{path}");
    }
}

/// Whatever a report calls it, and whenever it was made.
#[test]
fn a_folder_for_many_apps_is_never_one_things() {
    let programs = r"C:\Users\Ann\AppData\Local\Programs";
    let mut l = run(vec![
        started(10, 900, r"C:\Users\Ann\Downloads\setup.exe"),
        folder(10, &format!(r"{programs}\Harbor")),
        file(10, r"C:\Program Files"),
    ]);
    let by = l.find(10).unwrap();
    l.add_folder(programs.into(), by);
    assert_eq!(ours(&l, &setup(&l, 10)), [format!(r"{programs}\Harbor")]);
}
