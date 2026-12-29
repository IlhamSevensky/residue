//! From "what is new" and "who made it" to app records, and what a scan makes of
//! them, on a made-up PC. They run on any OS.

mod common;

use common::*;
use residue_core::app::*;
use residue_core::trace::Change;
use residue_core::*;
use residue_record::recording::Interruption;
use residue_scan::{recorded::still_there, scan, ScanConfig};

fn config(recordings: Vec<AppRecord>) -> ScanConfig {
    ScanConfig {
        windows_dir: Some(r"C:\Windows".into()),
        recordings,
        ..Default::default()
    }
}

#[test]
fn only_what_the_setup_made_is_the_apps() {
    let mut t = Tape::start(Pc::default());
    t.aurora("1.0")
        .dir(SETUP, &format!(r"{DATA}\Northlight"))
        .dir(OTHER, &format!(r"{DATA}\EditorCache"))
        .dir(SETUP, r"C:\Users\Ann\AppData\Local\Temp\is-123")
        .dir(SETUP, &format!(r"{LOCAL}\Residue Staging"))
        .key(SETUP, Hive::LocalMachine, r"Software\Northlight\Aurora")
        .key(
            SETUP,
            Hive::LocalMachine,
            r"Software\Microsoft\Tracing\Aurora",
        );
    let tray = format!(r"{PF}\Aurora\tray.exe");
    t.pc.starts("Tray", &tray)
        .starts("Editor", &format!(r"{PF}\Editor\editor.exe"));
    let out = t.end(true, None);
    assert_eq!(out.records.len(), 1);
    let r = &out.records[0];
    assert_eq!(r.app.id, "HKLM:64:Aurora");
    assert_eq!(r.origin, RecordOrigin::InstallRecording);
    assert!(r.installs[0].complete, "{:?}", r.not_read);
    let mut all = names(&r.items);
    all.sort();
    assert_eq!(all.len(), 5, "{all:#?}");
    assert_eq!(
        kinds(&r.items, "Northlight"),
        [EvidenceKind::CreatedDuringInstall]
    );
    assert!(kinds(&r.items, r"Uninstall\Aurora").contains(&EvidenceKind::UninstallEntry));
    assert!(r
        .items
        .iter()
        .any(|i| matches!(&i.target, Target::RegValue { name, .. } if name == "Tray")));
    assert!(r.unconfirmed.is_empty(), "{:?}", names(&r.unconfirmed));
    // The editor's cache and its startup entry.
    assert_eq!(out.left_out, 2);
    assert!(r.programs.iter().any(|p| p.ends_with("Aurora.exe")));
}

#[test]
fn without_permission_nothing_is_claimed_that_only_appeared() {
    let mut t = Tape::start(Pc::default());
    t.aurora("1.0")
        .dir(SETUP, &format!(r"{DATA}\Northlight"))
        .dir(OTHER, &format!(r"{DATA}\EditorCache"))
        .dir(SETUP, &format!(r"{ROAM}\Aurora"));
    let out = t.end(false, None);
    let r = &out.records[0];
    assert!(!r.installs[0].complete);
    assert_eq!(
        kinds(&r.items, r"Program Files\Aurora"),
        [EvidenceKind::InstallFolder]
    );
    // It appeared, and it has the app's name.
    assert_eq!(
        kinds(&r.items, r"Roaming\Aurora"),
        [
            EvidenceKind::AppearedDuringInstall,
            EvidenceKind::NamedAfterApp
        ]
    );
    for who in ["Northlight", "EditorCache"] {
        assert!(!has(&r.items, who));
        assert!(has(&r.unconfirmed, who));
    }
}

#[test]
fn a_restart_in_the_middle_keeps_what_was_seen_before_it() {
    let mut t = Tape::start(Pc::default());
    t.dir(SETUP, &format!(r"{DATA}\Northlight"));
    let ledger = t.ledger.clone();
    // After the restart nobody listens.
    t.aurora("1.0").dir(OTHER, &format!(r"{DATA}\EditorCache"));
    t.ledger = ledger;
    let out = t.end(true, Some(Interruption::Restart));
    let r = &out.records[0];
    assert_eq!(r.app.id, "HKLM:64:Aurora");
    assert!(r.not_read[0].contains("restarted"));
    assert!(has(&r.items, "Northlight"));
    assert!(has(&r.items, r"Program Files\Aurora"));
    assert!(has(&r.unconfirmed, "EditorCache"));
}

#[test]
fn an_update_and_the_same_version_again_belong_to_the_same_app() {
    let mut pc = Pc::default();
    pc.app("Aurora", "1.0", &format!(r"{PF}\Aurora"));
    for version in ["1.0", "2.0"] {
        let mut t = Tape::start(pc.clone());
        t.pc.app("Aurora", version, &format!(r"{PF}\Aurora"));
        t.reg(SETUP, Hive::LocalMachine, &format!(r"{UNINSTALL}\Aurora"))
            .dir(SETUP, &format!(r"{PF}\Aurora\plugins"))
            .dir(SETUP, &format!(r"{DATA}\Northlight"));
        let out = t.end(true, None);
        assert_eq!(out.records.len(), 1);
        let r = &out.records[0];
        assert_eq!(r.app.id, "HKLM:64:Aurora");
        assert_eq!(r.installs[0].version, version);
        assert!(has(&r.items, "Northlight"));
        // The folder was there before, so only its new part is recorded.
        assert!(has(&r.items, r"Aurora\plugins"));
        assert!(!has(&r.items, r"Program Files\Aurora"));
    }
}

#[test]
fn a_folder_for_many_apps_is_never_one_apps_own() {
    let mut t = Tape::start(Pc::default());
    let dir = format!(r"{LOCAL}\Programs\Aurora");
    t.pc.app("Aurora", "1.0", &dir);
    t.dir(SETUP, &format!(r"{LOCAL}\Programs"));
    t.dir(SETUP, &dir);
    // The person put this there before Residue made a record.
    t.pc.file(&format!(r"{LOCAL}\Programs\Tide\tide.exe"));
    t.reg(SETUP, Hive::LocalMachine, &format!(r"{UNINSTALL}\Aurora"));
    for heard in [true, false] {
        let r = &t.end(heard, None).records[0];
        assert!(has(&r.items, r"Programs\Aurora"));
        assert!(!has(&r.items, r"Local\Programs"), "{:?}", names(&r.items));
        assert!(!has(&r.unconfirmed, r"Local\Programs"));
        assert!(!has(&r.items, r"Programs\Tide") && !r.programs.iter().any(|p| p.contains("tide")));
        assert_eq!(r.installs[0].complete, heard, "{:?}", r.not_read);
    }
}

#[test]
fn two_apps_from_one_setup_get_a_record_each() {
    let mut t = Tape::start(Pc::default());
    let helper = format!(r"{PF}\Relay");
    t.pc.app("Relay Service", "3.1", &helper);
    t.dir(SETUP, &helper)
        .reg(
            SETUP,
            Hive::LocalMachine,
            &format!(r"{UNINSTALL}\Relay Service"),
        )
        .aurora("1.0")
        .dir(SETUP, &format!(r"{DATA}\Northlight"));
    let out = t.end(true, None);
    assert_eq!(out.records.len(), 2);
    // The one the setup is named after comes first.
    assert_eq!(out.records[0].app.name, "Aurora");
    assert!(has(&out.records[1].items, r"Program Files\Relay"));
    assert!(!has(&out.records[0].items, r"Program Files\Relay"));
    let shared = out.records[0]
        .items
        .iter()
        .find(|i| i.target.display().ends_with("Northlight"))
        .unwrap();
    assert_eq!(shared.used_by, ["Relay Service"]);
}

#[test]
fn an_app_without_a_line_in_installed_apps_is_known_by_its_programs() {
    let mut t = Tape::start(Pc::default());
    let dir = format!(r"{PF}\Pocketknife");
    t.pc.file(&format!(r"{dir}\knife.exe"));
    t.dir(SETUP, &dir);
    let out = t.end(true, None);
    let r = out.records[0].clone();
    assert_eq!(r.app.id, "RECORDED:Pocketknife");
    let there = |pc: &Pc| still_there(pc, &config(vec![]), std::slice::from_ref(&r))[0];
    assert_eq!(there(&t.pc), Some(true));
    t.pc.drop_dir(&dir);
    assert_eq!(there(&t.pc), Some(false));
    // No program was seen, so its absence says nothing.
    let blank = AppRecord {
        programs: vec![],
        ..r
    };
    assert_eq!(still_there(&t.pc, &config(vec![]), &[blank]), [None]);
}

#[test]
fn a_list_that_cannot_be_read_does_not_make_everything_new() {
    let mut pc = Pc::default();
    pc.starts("Editor", &format!(r"{PF}\Editor\editor.exe"));
    pc.no_startup_list = true;
    let mut t = Tape::start(pc);
    t.pc.no_startup_list = false;
    t.aurora("1.0");
    let out = t.end(true, None);
    assert_eq!(out.left_out, 0);
    assert!(!out.records[0].installs[0].complete);
}

#[test]
fn nothing_new_makes_no_record() {
    let mut t = Tape::start(Pc::default());
    t.dir(OTHER, &format!(r"{DATA}\EditorCache"));
    assert!(t.end(true, None).records.is_empty());
}

#[test]
fn a_scan_knows_the_owner_and_never_offers_a_recording_as_proof() {
    let mut t = Tape::start(Pc::default());
    t.aurora("1.0").dir(SETUP, &format!(r"{DATA}\Zq81")).key(
        SETUP,
        Hive::CurrentUser,
        r"Software\Zq82",
    );
    let recordings = vec![t.end(true, None).records[0].clone()];
    let about = |pc: &Pc, recs: &[AppRecord], what: &str| {
        scan(pc, &config(recs.to_vec()))
            .findings
            .into_iter()
            .find(|f| f.target.display().ends_with(what))
    };
    // Without the recording these look abandoned.
    for what in ["Zq81", "Zq82"] {
        let f = about(&t.pc, &[], what).expect(what);
        assert_eq!(f.class, EvidenceClass::Weak);
        assert!(about(&t.pc, &recordings, what).is_none(), "{what}");
    }
    // The app goes and leaves everything behind, even its folder.
    t.pc.drop_app("Aurora");
    let report = scan(&t.pc, &config(recordings.clone()));
    // Nothing in those two names says that they are only Aurora's.
    let (unsure, sure) = (EvidenceClass::Weak, EvidenceClass::Strong);
    for (what, class) in [
        ("Zq81", unsure),
        ("Zq82", unsure),
        (r"Program Files\Aurora", sure),
    ] {
        let found: Vec<&Finding> = report
            .findings
            .iter()
            .filter(|f| f.target.display().ends_with(what))
            .collect();
        assert_eq!(found.len(), 1, "{what}");
        assert_eq!(found[0].class, class, "{what}");
        assert!(!found[0].would_preselect);
        assert_eq!(found[0].app_guess, "Aurora");
    }
    // Another app that was recorded uses one of them.
    let mut other = recordings[0].clone();
    other.app.id = "HKLM:64:Borealis".into();
    other.app.name = "Borealis".into();
    t.pc.app("Borealis", "1", &format!(r"{PF}\Borealis"));
    let both = [recordings[0].clone(), other];
    assert!(about(&t.pc, &both, "Zq81").is_none());
}

#[test]
fn the_review_after_an_uninstall_does_not_trust_a_recording_alone() {
    let mut t = Tape::start(Pc::default());
    t.aurora("1.0").dir(SETUP, &format!(r"{DATA}\Zq81")).key(
        SETUP,
        Hive::LocalMachine,
        r"Software\Zq83",
    );
    t.pc.starts("Tray", &format!(r"{PF}\Aurora\tray.exe"));
    let mut r = t.end(true, None).records[0].clone();
    r.state = RecordState::Gone {
        without_uninstaller: false,
    };
    let left = |pc: &Pc| residue_scan::review::leftovers(pc, &config(vec![]), &r);
    assert!(left(&t.pc).is_empty(), "it is still installed");
    t.pc.drop_app("Aurora");
    let found = left(&t.pc);
    assert_eq!(found.len(), 4, "{found:#?}");
    for f in &found {
        let own = f.target.display().ends_with(r"Program Files\Aurora");
        // Its own line in Installed apps named that folder.
        let named = f
            .evidence
            .iter()
            .any(|e| e.kind == EvidenceKind::InstallFolder);
        assert!(own || !named);
        assert_eq!(f.class == EvidenceClass::Proof, named, "{f:#?}");
    }
}

/// A setup can put an older folder into a new one for a while, as a backup.
#[test]
fn an_older_folder_that_comes_back_is_not_made_by_the_setup() {
    let mut pc = Pc::default();
    pc.file(r"C:\ProgramData\Harbor\old.dat");
    let mut t = Tape::start(pc);
    t.aurora("1.0");
    let (backup, old) = (r"C:\ProgramData\Aurora-backup", r"C:\ProgramData\Harbor");
    let inside = format!(r"{backup}\Harbor");
    let moved = |from: &str, to: &str| Change::Renamed {
        from: Some(from.into()),
        to: to.into(),
    };
    let folder = Change::Created {
        path: backup.into(),
        folder: true,
    };
    let gone = Change::Deleted {
        path: backup.into(),
    };
    for c in [folder, moved(old, &inside), moved(&inside, old), gone] {
        t.says(SETUP, c);
    }
    let o = t.end(true, None);
    let has = |all: &[RecordItem]| all.iter().any(|i| i.target.display().contains("Harbor"));
    let r = &o.records[0];
    assert!(!has(&r.items) && has(&r.unconfirmed), "{r:#?}");
}

/// Residue asks about it again until it knows how the uninstall ended.
#[test]
fn a_new_recording_does_not_end_the_wait_for_an_uninstall() {
    let mut t = Tape::start(Pc::default());
    t.aurora("1.0");
    let new = t.end(true, None).records[0].clone();
    let dir = std::env::temp_dir().join(format!("residue-waits-{}", std::process::id()));
    let files = residue_record::store::Files::new(&dir);
    for state in [
        RecordState::Uninstalling,
        RecordState::Gone {
            without_uninstaller: false,
        },
    ] {
        let mut old = new.clone();
        old.state = state.clone();
        std::fs::create_dir_all(dir.join("apps")).unwrap();
        for f in std::fs::read_dir(dir.join("apps")).unwrap() {
            std::fs::remove_file(f.unwrap().path()).unwrap();
        }
        files.save(old).unwrap();
        files.save(new.clone()).unwrap();
        let waits = state == RecordState::Uninstalling;
        let now = &files.records()[0].state;
        assert_eq!(*now == RecordState::Uninstalling, waits, "{now:?}");
        // Then the recording alone says what was the app's.
        let mut rec = files.records()[0].clone();
        rec.is_gone_now();
        let mut pc = t.pc.clone();
        pc.drop_app("Aurora");
        let all = residue_scan::review::leftovers(&pc, &config(Vec::new()), &rec);
        assert!(!all.is_empty());
        assert!(all.iter().all(|f| !f.would_preselect), "{all:#?}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A setup can be the first to make a folder that the person puts other things into later.
#[test]
fn a_folder_around_the_apps_own_is_not_the_apps() {
    use residue_scan::{apps, review};
    let (games, dir) = (r"C:\Program Files\Games", r"C:\Program Files\Games\Aurora");
    let mut t = Tape::start(Pc::default());
    t.pc.app("Aurora", "1.0", dir);
    t.dir(SETUP, games);
    t.reg(SETUP, Hive::LocalMachine, &format!(r"{UNINSTALL}\Aurora"));
    let old = t.end(true, None).records[0].clone();
    assert!(has(&old.items, "Games"));
    let mut pc = t.pc.clone();
    pc.file(r"C:\Program Files\Games\Tideline\tide.exe");
    let c = config(vec![old.clone()]);
    let list = apps::installed_apps(&pc, &c).apps;
    let app = list.iter().find(|a| a.identity.name == "Aurora").unwrap();
    let mut rec = apps::record_app(&pc, &c, app);
    rec.take_over(old);
    pc.drop_app("Aurora");
    rec.state = RecordState::Gone {
        without_uninstaller: false,
    };
    for own_is_gone in [false, true] {
        if own_is_gone {
            pc.drop_dir(dir);
        }
        let all = review::leftovers(&pc, &c, &rec);
        let found = all.into_iter().chain(scan(&pc, &c).findings);
        let around: Vec<_> = found.filter(|f| f.target.display() == games).collect();
        for f in around {
            let at_most_possible = f.class == EvidenceClass::Weak || f.protected.is_some();
            assert!(at_most_possible, "{own_is_gone}: {f:#?}");
        }
    }
}

/// One setup installs two apps, and one of them goes.
#[test]
fn what_the_other_app_of_a_setup_may_need_is_not_offered() {
    let (dir, data) = (r"C:\Program Files\Palisade Shield", r"C:\ProgramData\PLSD");
    let mut t = Tape::start(Pc::default());
    t.aurora("1.0");
    t.pc.app("Palisade Shield", "1", dir);
    t.dir(SETUP, dir);
    t.reg(
        SETUP,
        Hive::LocalMachine,
        &format!(r"{UNINSTALL}\Palisade Shield"),
    );
    t.pc.file(&format!(r"{data}\guard.exe"));
    t.dir(SETUP, data);
    t.pc.services.push(residue_core::system::ServiceEntry {
        name: "PlsdGuard".into(),
        display_name: "Guard".into(),
        image_path: format!(r"{data}\guard.exe"),
        ..Default::default()
    });
    t.key(SETUP, Hive::CurrentUser, r"Software\PLSD");
    let out = t.end(true, None);
    let mut pc = t.pc.clone();
    pc.drop_app("Aurora").drop_dir(r"C:\Program Files\Aurora");
    for shield_goes in [false, true] {
        if shield_goes {
            pc.drop_app("Palisade Shield").drop_dir(dir);
        }
        let c = config(out.records.clone());
        let all = scan(&pc, &c).findings;
        let mut gone = out.records[0].clone();
        gone.state = RecordState::Gone {
            without_uninstaller: false,
        };
        let after = residue_scan::review::leftovers(&pc, &c, &gone);
        for what in ["PlsdGuard", data, r"Software\PLSD"] {
            let offered = |f: &&Finding| f.protected.is_none() && f.target.display().contains(what);
            assert_eq!(all.iter().find(offered).is_some(), shield_goes, "{what}");
            assert_eq!(after.iter().find(offered).is_some(), shield_goes, "{what}");
        }
    }
}

/// A setup can use Windows Installer without its program.
#[test]
fn two_setups_at_once_share_windows_installer() {
    let msi = r"C:\Windows\System32\msiexec.exe";
    for other in [false, true] {
        let mut t = Tape::start(Pc::default());
        let starts = |t: &mut Tape, pid, parent, image: &str| {
            let image = image.into();
            t.says(pid, Change::Started { parent, image });
        };
        starts(&mut t, 600, 4, r"C:\Windows\System32\services.exe");
        t.aurora("1.0");
        if other {
            starts(&mut t, 40, 1, r"C:\Users\Ann\Downloads\quill-setup.exe");
        }
        starts(&mut t, 30, 600, msi);
        t.pc.file(r"C:\ProgramData\Paper Store\a.dat");
        t.dir(30, r"C:\ProgramData\Paper Store");
        let r = &t.end(true, None).records[0];
        assert_eq!(has(&r.unconfirmed, "Paper Store"), other, "{r:#?}");
        assert_eq!(has(&r.items, "Paper Store"), !other);
    }
}

/// Windows Installer gives each version a line of its own, and the name can hold the version.
#[test]
fn an_updated_app_is_not_gone() {
    let maker = r"C:\Program Files\Northlight Works";
    let codes = [
        "{11111111-1111-1111-1111-111111111111}",
        "{22222222-1111-1111-1111-111111111111}",
    ];
    for dir in [String::new(), format!(r"{maker}\Aurora")] {
        let line = |code: &str, name: &str| residue_core::system::UninstallEntry {
            hive: Some(Hive::LocalMachine),
            view: Some(RegView::Native64),
            key: format!(r"{UNINSTALL}\{code}"),
            key_name: code.into(),
            display_name: name.into(),
            publisher: "Northlight Works".into(),
            windows_installer: true,
            uninstall_string: format!("MsiExec.exe /X{code}"),
            install_location: dir.clone(),
            ..Default::default()
        };
        let mut t = Tape::start(Pc::default());
        t.pc.file(&format!(r"{maker}\Aurora\aurora.exe"));
        t.dir(SETUP, maker);
        t.dir(SETUP, r"C:\ProgramData\Northlight Works Library");
        t.key(
            SETUP,
            Hive::CurrentUser,
            r"Software\Northlight Works Shared",
        );
        let key = format!(r"{UNINSTALL}\{}", codes[0]);
        t.reg(SETUP, Hive::LocalMachine, &key);
        t.pc.uninstall.push(line(codes[0], "Aurora 5.1 (x64)"));
        let r = t.end(true, None).records;
        t.pc.uninstall = vec![line(codes[1], "Aurora 5.2 (x64)")];
        let c = config(r.clone());
        assert_ne!(still_there(&t.pc, &c, &r), [Some(false)], "{dir}");
        let mut found = scan(&t.pc, &c).findings;
        found.retain(|f| f.target.display().contains("Northlight"));
        assert!(found.iter().all(|f| f.protected.is_some()), "{found:#?}");
    }
}

/// The list of who used a folder has the app without its version, a record has it with that.
#[test]
fn a_later_write_is_seen_whatever_the_app_is_called() {
    for name in ["Aurora", "Aurora 5.1 (x64)"] {
        let mut t = Tape::start(Pc::default());
        t.pc.written = Some("2026-12-01T10:00:00Z".into());
        t.aurora("5.1");
        t.dir(SETUP, &format!(r"{ROAM}\Aurora"));
        t.pc.uninstall.last_mut().unwrap().display_name = name.into();
        let r = t.end(true, None).records;
        let (_, history) = residue_scan::scan_with_history(&t.pc, &config(r.clone()));
        t.pc.drop_app("Aurora").drop_dir(r"C:\Program Files\Aurora");
        t.pc.written = Some("2031-01-01T10:00:00Z".into());
        let c = ScanConfig {
            history,
            ..config(r)
        };
        let all = scan(&t.pc, &c).findings;
        let is_data = |f: &&Finding| f.target.display() == format!(r"{ROAM}\Aurora");
        let f = all
            .iter()
            .find(is_data)
            .unwrap_or_else(|| panic!("{all:#?}"));
        assert_eq!(f.class, EvidenceClass::Weak, "{name}: {f:#?}");
    }
}

/// A program of the person's can write the history file. It must not be able to forge when the
/// app was last here so that a write the person made afterwards looks like the app's own.
#[test]
fn a_forged_history_cannot_hide_a_later_write() {
    let mut t = Tape::start(Pc::default());
    t.pc.written = Some("2026-12-01T10:00:00Z".into());
    t.aurora("5.1");
    t.dir(SETUP, &format!(r"{ROAM}\Aurora"));
    let r = t.end(true, None).records;
    t.pc.drop_app("Aurora").drop_dir(r"C:\Program Files\Aurora");
    // The person writes to the folder long after the app was recorded.
    t.pc.written = Some("2031-01-01T10:00:00Z".into());
    // The forged history claims the app was here even later, to hide that write. It is unsealed.
    let mut forged = residue_core::history::OwnerHistory::new();
    forged.record(
        &format!(r"{ROAM}\Aurora"),
        "Aurora",
        "2031-12-01T00:00:00Z",
        false,
    );
    assert!(!forged.trusted);
    let c = ScanConfig {
        history: forged,
        ..config(r)
    };
    let all = scan(&t.pc, &c).findings;
    let f = all
        .iter()
        .find(|f| f.target.display() == format!(r"{ROAM}\Aurora"))
        .unwrap_or_else(|| panic!("{all:#?}"));
    // The later write is still seen, so the folder is only a possible leftover.
    assert_eq!(f.class, EvidenceClass::Weak, "{f:#?}");
}
