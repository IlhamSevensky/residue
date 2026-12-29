//! From what the service wrote down to app records, on a made-up PC where nobody looked
//! before the installation.

mod common;

use std::collections::BTreeSet;

use common::*;
use residue_core::app::*;
use residue_core::trace::{Change, Key, KeyChange};
use residue_core::*;
use residue_record::auto::build;
use residue_record::baseline;
use residue_record::recording::Output;
use residue_watch::ledger::entry_in;
use residue_watch::note::{Entry, Gap, Kind, Note, Stage, NOTE_VERSION};

/// 2026-12-27, 10:00:00 UTC.
const START: u64 = 1_798_365_600_000;
const LINE: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Aurora";

fn hklm(path: &str) -> Key {
    Key {
        hive: Hive::LocalMachine,
        path: path.into(),
    }
}

fn line(was_there: bool) -> Vec<Entry> {
    vec![Entry {
        key: Some(hklm(LINE)),
        path: LINE.into(),
        was_there,
    }]
}

fn note(t: &Tape, entries: Vec<Entry>) -> Note {
    let setup = t.ledger.last_new(SETUP).unwrap();
    Note {
        version: NOTE_VERSION,
        id: "0123456789abcdef".into(),
        kind: Kind::Setup,
        stage: Stage::Done,
        person: None,
        started: START,
        finished: START + 60_000,
        heard_from: START + 200,
        setup: r"C:\Users\Ann\Downloads\aurora-setup.exe".into(),
        setup_process: setup,
        ledger: t.ledger.clone(),
        entries,
        lost: 0,
        gaps: BTreeSet::new(),
        booted_at: String::new(),
        up_seconds: None,
    }
}

fn picked_up(t: &Tape, n: &Note, known: &[AppRecord]) -> Output {
    let own = vec![format!(r"{LOCAL}\Residue Staging")];
    build(&t.pc, n, &baseline::take(&t.pc), known, own)
}

/// A PC that is in use, and Aurora is installed on it.
fn installed() -> Tape {
    let mut pc = Pc::default();
    let editor = format!(r"{PF}\Editor");
    pc.app("Editor", "3.0", &editor)
        .starts("Editor", &format!(r"{editor}\Editor.exe"))
        .key(Hive::CurrentUser, r"Software\Editor")
        .file(&format!(r"{ROAM}\Editor\a.dat"));
    let mut t = Tape::start(pc);
    t.aurora("1.0")
        .dir(SETUP, &format!(r"{DATA}\Northlight"))
        .dir(OTHER, &format!(r"{DATA}\EditorCache"))
        .key(SETUP, Hive::CurrentUser, r"Software\Aurora");
    t.pc.starts("Tray", &format!(r"{PF}\Aurora\tray.exe"));
    t
}

#[test]
fn it_finds_the_same_as_a_recording_by_hand() {
    let t = installed();
    let auto = picked_up(&t, &note(&t, line(false)), &[]);
    let hand = t.end(true, None);
    let sorted = |o: &Output| {
        let mut all = names(&o.records[0].items);
        all.sort();
        all
    };
    assert_eq!(auto.records.len(), 1);
    assert_eq!(sorted(&auto), sorted(&hand));
    assert_eq!(sorted(&auto).len(), 5);
    let r = &auto.records[0];
    assert_eq!(r.app.id, "HKLM:64:Aurora");
    assert!(r.unseen && r.unconfirmed.is_empty());
    let i = &r.installs[0];
    assert!(i.automatic && i.complete, "{:?}", r.not_read);
    assert_eq!(i.started_at, "2026-12-27T10:00:00Z");
    assert_eq!(i.setup.as_deref(), Some("aurora-setup.exe"));
}

#[test]
fn settings_of_which_only_the_end_is_known_are_looked_up() {
    let mut t = installed();
    let made = |end: &str| Change::KeyEnd {
        what: KeyChange::Created,
        end: end.into(),
    };
    t.says(SETUP, made(r"Software\Northlight"));
    t.says(SETUP, made(r"Classes\Aurora.File"));
    t.says(SETUP, made(r"Software\Both"));
    t.says(SETUP, made(r"Software\Gone again"));
    t.says(OTHER, made(r"Software\Editor2"));
    t.pc.key(Hive::CurrentUser, r"Software\Northlight")
        .key(Hive::LocalMachine, r"Software\Classes\Aurora.File")
        .key(Hive::CurrentUser, r"Software\Both")
        .key(Hive::LocalMachine, r"Software\Both")
        .key(Hive::LocalMachine, r"Software\Editor2");
    let out = picked_up(&t, &note(&t, line(false)), &[]);
    let r = &out.records[0];
    assert!(
        has(&r.items, r"HKCU\Software\Northlight"),
        "{:?}",
        names(&r.items)
    );
    assert!(has(&r.items, r"Software\Classes\Aurora.File"));
    // Nobody can say which of the two it was.
    assert_eq!(r.unconfirmed.len(), 2, "{:?}", names(&r.unconfirmed));
    assert!(!has(&r.items, "Both") && !has(&r.items, "Editor2"));
}

#[test]
fn the_apps_line_is_found_by_its_end_too() {
    let mut t = Tape::start(Pc::default());
    let dir = format!(r"{PF}\Aurora");
    t.pc.app("Aurora", "1.0", &dir);
    t.dir(SETUP, &dir);
    let end = r"Microsoft\Windows\CurrentVersion\Uninstall\Aurora";
    assert_eq!(entry_in(end), Some(end));
    let entries = vec![Entry {
        key: None,
        path: end.into(),
        was_there: false,
    }];
    let out = picked_up(&t, &note(&t, entries), &[]);
    assert_eq!(out.records[0].app.name, "Aurora");
}

#[test]
fn a_folder_made_before_anyone_listened_counts() {
    let mut t = installed();
    let early = format!(r"{LOCAL}\Aurora");
    let old = format!(r"{LOCAL}\Shared Things");
    for (dir, at) in [(&early, START + 90), (&old, START - 9_000_000)] {
        t.pc.file(&format!(r"{dir}\log.txt"));
        t.pc.made.push((dir.clone(), at));
        let path = format!(r"{dir}\log.txt");
        t.says(
            SETUP,
            Change::Created {
                path,
                folder: false,
            },
        );
    }
    let out = picked_up(&t, &note(&t, line(false)), &[]);
    let items = &out.records[0].items;
    assert!(has(items, r"Local\Aurora"), "{:?}", names(items));
    assert!(has(items, r"Shared Things\log.txt"), "only the file");
}

#[test]
fn an_update_adds_to_what_is_known_and_makes_nothing_new() {
    let t = installed();
    let first = picked_up(&t, &note(&t, line(false)), &[]).records.remove(0);

    let mut t = Tape::start(t.pc);
    t.pc.app("Aurora", "2.0", &format!(r"{PF}\Aurora"));
    t.dir(SETUP, &format!(r"{ROAM}\Aurora 2"));
    let mut n = note(&t, line(true));
    n.started += 3_600_000;
    n.finished += 3_600_000;
    assert!(picked_up(&t, &n, &[]).records.is_empty(), "never recorded");
    let out = picked_up(&t, &n, std::slice::from_ref(&first));
    let mut r = out.records.into_iter().next().unwrap();
    assert!(!r.unseen && has(&r.items, "Aurora 2"));
    r.take_over(first);
    assert_eq!(r.installs.len(), 2);
    assert!(r.unseen, "nobody has looked at it yet");
}

#[test]
fn the_first_opening_goes_with_the_recording() {
    let t = installed();
    let first = picked_up(&t, &note(&t, line(false)), &[]).records.remove(0);
    let mut t = Tape::start(t.pc);
    t.dir(SETUP, &format!(r"{ROAM}\Aurora"));
    let mut n = note(&t, line(false));
    n.kind = Kind::Opening;
    n.setup = format!(r"{PF}\Aurora\Aurora.exe");
    n.started += 86_400_000;
    n.finished += 86_400_000;
    assert!(picked_up(&t, &n, &[]).records.is_empty());
    let out = picked_up(&t, &n, &[first]);
    let r = &out.records[0];
    assert!(r.installs.is_empty() && !r.unseen);
    let own = r
        .items
        .iter()
        .find(|i| i.target.display().ends_with(r"Roaming\Aurora"));
    let why = &own.unwrap().evidence[0].detail;
    assert!(why.contains("when the app was opened"), "{why}");
}

#[test]
fn nothing_is_said_about_apps_that_are_gone_or_recorded_by_hand() {
    let mut t = installed();
    let n = note(&t, line(false));
    // Someone recorded the same installation.
    let mut by_hand = t.end(true, None).records;
    let i = &mut by_hand[0].installs[0];
    i.started_at = "2026-12-27T09:59:50Z".into();
    i.finished_at = "2026-12-27T10:02:00Z".into();
    assert!(picked_up(&t, &n, &by_hand).records.is_empty());
    // A recording from last month is another one.
    by_hand[0].installs[0].started_at = "2026-11-27T09:59:50Z".into();
    by_hand[0].installs[0].finished_at = "2026-11-27T10:02:00Z".into();
    assert_eq!(picked_up(&t, &n, &by_hand).records.len(), 1);
    // Tried for a minute and uninstalled.
    t.pc.drop_app("Aurora");
    assert!(picked_up(&t, &n, &[]).records.is_empty());
}

#[test]
fn residue_does_not_record_itself_and_says_what_was_missed() {
    let mut t = Tape::start(Pc::default());
    let dir = format!(r"{PF}\Residue");
    t.pc.app("Residue", "1.0", &dir);
    t.dir(SETUP, &dir);
    let path = LINE.replace("Aurora", "Residue");
    let own = vec![Entry {
        key: Some(hklm(&path)),
        path,
        was_there: false,
    }];
    assert!(picked_up(&t, &note(&t, own), &[]).records.is_empty());

    let t = installed();
    let mut n = note(&t, line(false));
    n.gaps = [Gap::Restart, Gap::Stopped, Gap::TooLong].into();
    let r = &picked_up(&t, &n, &[]).records[0];
    assert!(!r.installs[0].complete);
    assert_eq!(r.not_read.len(), 3, "{:?}", r.not_read);
}

/// Any program can close a line of its person's Installed apps to everyone.
#[test]
fn a_line_that_cannot_be_read_hides_no_other_app() {
    let mut t = installed();
    t.pc.a_locked_line = true;
    let after = baseline::take(&t.pc);
    assert!(after.misses_apps());
    let n = note(&t, line(false));
    assert_eq!(build(&t.pc, &n, &after, &[], vec![]).records.len(), 1);
}

/// Files in folders that were there before each count for themselves.
#[test]
fn many_separate_files_take_no_time() {
    let mut t = installed();
    for n in 0..30_000 {
        let path = format!(r"{PF}\Editor\plugins\file{n:06}.dll");
        t.pc.file(&path);
        let folder = false;
        t.says(SETUP, Change::Created { path, folder });
    }
    let n = note(&t, line(false));
    let after = baseline::take(&t.pc);
    let begun = std::time::Instant::now();
    let mut r = build(&t.pc, &n, &after, &[], vec![]).records.remove(0);
    assert!(r.items.len() >= 20_000 && !r.installs[0].complete);
    r.take_over(r.clone());
    // Compared one by one it takes minutes.
    assert!(begun.elapsed().as_secs() < 30, "{:?}", begun.elapsed());
}

/// What a 32-bit setup made has the same end as an old key of something else.
#[test]
fn an_old_key_with_the_same_end_is_not_the_setups() {
    for (old, new) in [(Some(5), None), (None, Some(1)), (Some(5), Some(1))] {
        let mut t = installed();
        let made = Change::KeyEnd {
            what: KeyChange::Created,
            end: "Northlight".into(),
        };
        t.says(SETUP, made);
        let started = note(&t, line(false)).started;
        let ago = |n: u64| started - n * 86_400_000;
        if let Some(days) = old {
            let key = r"Software\Northlight";
            t.pc.key(Hive::CurrentUser, key);
            t.pc.written_keys.push((key.into(), ago(days)));
        }
        let of_32_bit = r"Software\WOW6432Node\Northlight";
        if new.is_some() {
            t.pc.key(Hive::LocalMachine, of_32_bit);
            t.pc.written_keys.push((of_32_bit.into(), started + 5000));
        }
        let r = &picked_up(&t, &note(&t, line(false)), &[]).records[0];
        assert!(!has(&r.items, r"HKCU\Software\Northlight"), "{r:#?}");
        let is_sure = old.is_none();
        assert_eq!(has(&r.items, of_32_bit), is_sure, "{r:#?}");
        let unsure = match is_sure {
            true => 0,
            false => 1 + usize::from(new.is_some()),
        };
        assert_eq!(r.unconfirmed.len(), unsure);
    }
}

/// The setup was the first to make `D:\Games`, and the person looks at the recording later.
#[test]
fn programs_that_came_to_the_same_folder_later_are_not_the_apps() {
    let programs = |home: &str| {
        let mut t = Tape::start(Pc::default());
        t.pc.app("Aurora", "1.0", home);
        t.dir(SETUP, r"D:\Games").dir(SETUP, r"D:\Games\Aurora");
        t.reg(SETUP, Hive::LocalMachine, LINE);
        let own = r"D:\Games\Aurora\aurora.exe";
        let n = note(&t, line(false));
        t.pc.file(own).file(r"D:\Games\Breeze\breeze.exe");
        t.pc.made = vec![
            (own.into(), START + 5000),
            (r"D:\Games\Breeze\breeze.exe".into(), START + 5 * 86_400_000),
        ];
        let r = picked_up(&t, &n, &[]).records.remove(0);
        r.programs
    };
    // An app doesn't always say where it is.
    for home in [r"D:\Games\Aurora", ""] {
        let all = programs(home);
        assert!(all.iter().any(|p| p.ends_with("aurora.exe")), "{all:?}");
        assert!(!all.iter().any(|p| p.contains("breeze")), "{all:?}");
    }
}
