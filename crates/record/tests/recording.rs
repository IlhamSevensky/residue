//! From "what is new" and "who made it" to app records, and what a scan makes of
//! them, on a made-up PC. They run on any OS.

mod common;

use common::*;
use residue_core::app::*;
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
    t.reg(SETUP, Hive::LocalMachine, &format!(r"{UNINSTALL}\Aurora"));
    for heard in [true, false] {
        let r = &t.end(heard, None).records[0];
        assert!(has(&r.items, r"Programs\Aurora"));
        assert!(!has(&r.items, r"Local\Programs"), "{:?}", names(&r.items));
        assert!(!has(&r.unconfirmed, r"Local\Programs"));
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
