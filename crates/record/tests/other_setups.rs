//! Windows Installer works for every setup at once, and doesn't say for which one.

mod common;

use common::*;
use residue_core::app::AppRecord;
use residue_core::trace::*;
use residue_core::*;
use residue_watch::watcher::*;

const ANN: &str = "S-1-5-21-1-2-3-1001";
const BOB: &str = "S-1-5-21-1-2-3-1002";
const MSI: &str = r"C:\Windows\System32\msiexec.exe";
const STORE: &str = r"C:\ProgramData\Paper Store";

/// What the service writes down about Aurora's setup. Quill's starts in the second `at`.
fn recorded(at: Option<u64>, quill: &str, person: &str) -> AppRecord {
    let start = 1_798_365_600_000;
    let now = |s: u64| Now {
        wall: start + s * 1000,
        awake: s * 1000,
    };
    let running = [
        (4, 0, r"C:\Windows\explorer.exe".into()),
        (600, 2, r"C:\Windows\System32\services.exe".into()),
    ];
    let own = r"C:\Program Files\Residue";
    let mut w = Watcher::new(r"C:\Windows", own, &running, Boot::default());
    let mut starts = |s: u64, pid, parent, image: &str, person: &str| {
        let image = image.into();
        let mut e = Event::new(pid, Change::Started { parent, image });
        (e.person, e.at) = (Some(person.into()), now(s).wall);
        w.take(now(s), e);
        w.listens(now(s).wall);
    };
    let aurora = r"C:\Users\Ann\Downloads\aurora-setup.exe";
    let mut all = vec![(1, 10, 4, aurora, ANN), (3, 30, 600, MSI, "S-1-5-18")];
    all.extend(at.map(|s| (s, 40, 4, quill, person)));
    all.sort();
    for (s, pid, parent, image, person) in all {
        starts(s, pid, parent, image, person);
    }
    let key = Key {
        hive: Hive::LocalMachine,
        path: format!(r"{UNINSTALL}\Aurora"),
    };
    let made = |path: &str| Change::Created {
        path: path.into(),
        folder: true,
    };
    for (pid, change) in [
        (30, made(STORE)),
        (10, made(&format!(r"{PF}\Aurora"))),
        (10, Change::KeyCreated { key }),
        (10, Change::Ended),
        (30, Change::Ended),
        (40, Change::Ended),
    ] {
        w.take(now(5), Event::new(pid, change));
    }
    let done = (6..3000).flat_map(|s| w.tick(now(s)));
    let mut notes = done.filter_map(|d| match d {
        Do::Write(n) => Some(*n),
        _ => None,
    });
    let note = notes.find(|n| n.setup == aurora).unwrap();
    let note = residue_watch::note::Note::parse(&serde_json::to_vec(&note).unwrap()).unwrap();
    let mut pc = Pc::default();
    pc.app("Aurora", "1", &format!(r"{PF}\Aurora"));
    pc.file(&format!(r"{STORE}\a.dat"));
    let after = residue_record::baseline::take(&pc);
    let mut out = residue_record::auto::build(&pc, &note, &after, &[], vec![]);
    assert_eq!(out.records.len(), 1);
    out.records.remove(0)
}

fn is_sure(r: &AppRecord) -> bool {
    let has = |all: Vec<String>| all.iter().any(|t| t == STORE);
    let sure = has(names(&r.items));
    assert_ne!(sure, has(names(&r.unconfirmed)));
    assert_eq!(r.installs[0].complete, sure);
    sure
}

/// Quill's setup asks Windows Installer without its program. It isn't in the note of Aurora's,
/// which holds only what Aurora's setup did.
#[test]
fn another_setup_makes_windows_installers_work_unsure() {
    let quill = r"C:\Users\Ann\Downloads\quill-setup.exe";
    let plain = r"C:\Users\Ann\Downloads\quill-5.1-x64.exe";
    let bobs = r"C:\Users\Bob\Downloads\quill-setup.exe";
    assert!(is_sure(&recorded(None, "", "")));
    for before_or_after in [0, 2] {
        for (image, person) in [(quill, ANN), (plain, ANN), (bobs, BOB)] {
            let r = recorded(Some(before_or_after), image, person);
            assert!(!is_sure(&r), "{image} at {before_or_after}");
            assert!(!serde_json::to_string(&r).unwrap().contains("quill"));
        }
    }
    // Something else that runs is no setup.
    let editor = r"C:\Program Files\Office\WINWORD.EXE";
    assert!(is_sure(&recorded(Some(2), editor, ANN)));
}

#[test]
fn the_same_when_the_person_records() {
    let mut sure = Vec::new();
    for case in ["ran before", "later", "someone else's", "a helper", "none"] {
        let mut t = Tape::start(Pc::default());
        let quill = r"C:\Users\Ann\Downloads\quill-setup.exe".to_string();
        let mut running = vec![
            (1, 0, r"C:\Windows\explorer.exe".to_string()),
            (600, 4, r"C:\Windows\System32\services.exe".to_string()),
        ];
        if case == "ran before" {
            running.push((40, 1, quill.clone()));
        }
        if case == "a helper" {
            // It runs all day for a program that isn't a setup.
            let helper = r"C:\Users\Ann\AppData\Local\Temp\orbitd.exe";
            running.push((40, 1, helper.into()));
        }
        t.ledger = residue_record::ledger::Ledger::new(&running);
        // All that is told of what other people do.
        t.ledger.others_install = case == "someone else's";
        let starts = |parent, image: &str| Change::Started {
            parent,
            image: image.into(),
        };
        let aurora = r"C:\Users\Ann\Downloads\aurora-setup.exe";
        t.says(SETUP, starts(1, aurora));
        if case == "later" {
            t.says(40, starts(1, &quill));
        }
        t.aurora("1.0");
        t.says(30, starts(600, MSI));
        t.dir(30, STORE);
        let r = &t.end(true, None).records[0];
        sure.extend(is_sure(r).then_some(case));
    }
    assert_eq!(sure, ["a helper", "none"]);
}
