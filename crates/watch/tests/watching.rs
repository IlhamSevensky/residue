//! Made-up days at a PC, and what the service writes down about them.

use residue_core::trace::{Change, Event, Key, KeyChange};
use residue_core::Hive;
use residue_watch::note::{Gap, Kind, Note, Stage};
use residue_watch::watcher::{Boot, Do, Now, Watcher};

const ANN: &str = "S-1-5-21-1-2-3-1001";
const BO: &str = "S-1-5-21-1-2-3-1002";
const SERVICES: u32 = 600;
const DESKTOP: u32 = 900;
const SETUP: &str = r"C:\Users\Ann\Downloads\Orbit Setup.exe";
const APP: &str = r"C:\Program Files\Orbit\orbit.exe";
const LINE: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Orbit";

fn running() -> Vec<(u32, u32, String)> {
    vec![
        (4, 0, String::new()),
        (SERVICES, 4, r"C:\Windows\System32\services.exe".into()),
        (DESKTOP, 4, r"C:\Windows\explorer.exe".into()),
    ]
}

/// A PC with a clock that the test turns.
struct Pc {
    w: Watcher,
    /// Seconds.
    time: u64,
    notes: Vec<Note>,
    dropped: usize,
}

impl Pc {
    fn new() -> Self {
        Pc {
            w: Watcher::new(
                r"C:\Windows",
                r"C:\Program Files\Residue",
                &running(),
                Boot::default(),
            ),
            time: 0,
            notes: Vec::new(),
            dropped: 0,
        }
    }

    fn now(&self) -> Now {
        Now {
            wall: 1_000_000 + self.time * 1000,
            awake: self.time * 1000,
        }
    }

    fn wait(&mut self, seconds: u64) {
        for _ in 0..seconds {
            self.time += 1;
            for d in self.w.tick(self.now()) {
                match d {
                    Do::Write(n) => self.notes.push(*n),
                    Do::Drop(_) => self.dropped += 1,
                }
            }
        }
    }

    fn event(&mut self, pid: u32, change: Change, person: Option<&str>, session: Option<u32>) {
        let e = Event {
            at: self.now().wall,
            person: person.map(Into::into),
            session,
            ..Event::new(pid, change)
        };
        self.w.take(self.now(), e);
    }

    fn does(&mut self, pid: u32, change: Change) {
        self.event(pid, change, None, None);
    }

    fn starts_as(&mut self, who: &str, session: u32, pid: u32, parent: u32, image: &str) {
        let image = image.to_string();
        let c = Change::Started { parent, image };
        self.event(pid, c, Some(who), Some(session));
    }

    fn starts(&mut self, pid: u32, parent: u32, image: &str) {
        self.starts_as(ANN, 1, pid, parent, image);
    }

    fn ends(&mut self, pid: u32) {
        self.does(pid, Change::Ended);
    }

    fn folder(&mut self, pid: u32, path: &str) {
        let path = path.to_string();
        self.does(pid, Change::Created { path, folder: true });
    }

    fn file(&mut self, pid: u32, path: &str) {
        let (path, folder) = (path.to_string(), false);
        self.does(pid, Change::Created { path, folder });
    }

    fn key(&mut self, pid: u32, path: &str) {
        self.does(pid, Change::KeyCreated { key: pc_key(path) });
    }

    /// Downloads folder, two clicks, done.
    fn installs_orbit(&mut self) {
        self.starts(10, DESKTOP, SETUP);
        self.wait(5);
        self.folder(10, r"C:\Program Files\Orbit");
        // As setups do it, so that a half copied file never has the name.
        self.file(10, r"C:\Program Files\Orbit\is-1.tmp");
        self.does(
            10,
            Change::Renamed {
                from: Some(r"C:\Program Files\Orbit\is-1.tmp".into()),
                to: APP.into(),
            },
        );
        self.key(10, LINE);
        self.wait(5);
        self.ends(10);
    }
}

fn pc_key(path: &str) -> Key {
    Key {
        hive: Hive::LocalMachine,
        path: path.into(),
    }
}

fn own_key(path: &str) -> Key {
    Key {
        hive: Hive::CurrentUser,
        path: path.into(),
    }
}

fn paths(n: &Note) -> Vec<&str> {
    n.ledger.paths().map(|m| m.path.as_str()).collect()
}

#[test]
fn an_installation_and_the_first_opening_are_one_note() {
    let mut pc = Pc::new();
    pc.wait(10);
    assert!(!pc.w.wants_all(), "only the start of programs until now");
    pc.installs_orbit();
    assert!(pc.w.wants_all());
    pc.wait(100);
    pc.starts(30, DESKTOP, APP);
    pc.folder(30, r"C:\Users\Ann\AppData\Roaming\Orbit");
    // Somebody else's business in the meantime.
    pc.starts(40, DESKTOP, r"C:\Program Files\Editor\editor.exe");
    pc.folder(40, r"C:\Users\Ann\Documents\Secret plans");
    pc.wait(59);
    assert!(pc.notes.is_empty(), "the app was opened a moment ago");
    pc.wait(3);
    let [n] = &pc.notes[..] else {
        panic!("{:?}", pc.notes)
    };
    assert_eq!((n.kind, n.stage), (Kind::Setup, Stage::Done));
    assert_eq!(n.setup, SETUP);
    assert_eq!(n.person.as_deref(), Some(ANN));
    assert_eq!(n.entries.len(), 1);
    assert!(!n.entries[0].was_there);
    assert_eq!(
        paths(n),
        [
            r"C:\Program Files\Orbit",
            r"C:\Users\Ann\AppData\Roaming\Orbit"
        ]
    );
    assert!(n.ledger.holds_together());
    assert!(!pc.w.wants_all(), "back to the light watch");
    pc.wait(60);
    assert_eq!(pc.notes.len(), 1);
}

#[test]
fn nothing_installed_means_nothing_written() {
    let mut pc = Pc::new();
    // A portable program in Downloads, a setup that was cancelled, an updater that found
    // nothing new.
    for (pid, image) in [
        (10, r"C:\Users\Ann\Downloads\tide-viewer.exe"),
        (11, SETUP),
        (12, r"C:\Users\Ann\AppData\Local\Harbor\Update.exe"),
    ] {
        pc.starts(pid, DESKTOP, image);
        pc.folder(pid, r"C:\Users\Ann\AppData\Local\Temp\x1");
        pc.wait(20);
        pc.ends(pid);
        pc.wait(40);
        assert!(!pc.w.wants_all(), "{image}");
    }
    assert!(pc.notes.is_empty());
    assert_eq!(pc.dropped, 3);
    // Everyday programs aren't even listened to.
    pc.starts(20, DESKTOP, r"C:\Program Files\Editor\editor.exe");
    pc.starts(21, DESKTOP, r"C:\Program Files\Residue\residue-setup.exe");
    assert!(!pc.w.wants_all());
}

#[test]
fn programs_that_stay_open_dont_keep_it_listening() {
    let mut pc = Pc::new();
    pc.starts(10, DESKTOP, r"C:\Users\Ann\Downloads\tide-viewer.exe");
    pc.wait(29 * 60);
    assert!(pc.w.wants_all());
    pc.wait(2 * 60);
    assert!(!pc.w.wants_all(), "an app from the Downloads folder");
    pc.starts(11, DESKTOP, r"C:\Users\Ann\AppData\Local\Harbor\Update.exe");
    pc.wait(3 * 60);
    assert!(!pc.w.wants_all(), "an updater that waits in the background");
    // The setup's last page is left open, and the new app too.
    pc.starts(12, DESKTOP, SETUP);
    pc.folder(12, r"C:\Program Files\Orbit");
    pc.key(12, LINE);
    pc.starts(13, 12, APP);
    pc.wait(9 * 60);
    assert!(pc.notes.is_empty());
    pc.wait(3 * 60);
    assert_eq!(pc.notes.len(), 1);
    assert!(!pc.w.wants_all());
}

#[test]
fn a_setup_waits_for_as_long_as_the_person_does() {
    let mut pc = Pc::new();
    pc.starts(10, DESKTOP, SETUP);
    pc.wait(90 * 60);
    pc.folder(10, r"C:\Program Files\Orbit");
    pc.key(10, LINE);
    pc.ends(10);
    pc.wait(11 * 60);
    assert_eq!(pc.notes.len(), 1);
    // But not forever.
    pc.starts(10, DESKTOP, SETUP);
    pc.wait(4 * 3600 + 1);
    assert!(!pc.w.wants_all());
}

#[test]
fn an_app_that_is_opened_much_later_is_listened_to_once() {
    let mut pc = Pc::new();
    pc.installs_orbit();
    pc.wait(11 * 60);
    assert_eq!(pc.notes.len(), 1);
    let left = pc.w.unopened().expect("waits for its first opening");
    assert_eq!(left[0].programs, [r"c:\program files\orbit\orbit.exe"]);
    assert!(pc.w.unopened().is_none(), "nothing new since");

    pc.wait(3600);
    // One that came into the same folder later is another app's.
    pc.starts(29, DESKTOP, r"C:\Program Files\Orbit\Tide\tide.exe");
    assert!(!pc.w.wants_all());
    pc.starts(50, DESKTOP, r"C:\Program Files\Orbit\unins000.exe");
    assert!(pc.w.unopened().is_none(), "removing isn't opening");
    pc.wait(60);
    let before = pc.notes.len();
    pc.starts(30, DESKTOP, APP);
    assert!(pc.w.wants_all());
    pc.folder(30, r"C:\Users\Ann\AppData\Roaming\Orbit");
    pc.wait(61);
    let n = &pc.notes[before];
    assert_eq!(n.kind, Kind::Opening);
    assert_eq!(n.entries[0].path, LINE);
    assert_eq!(paths(n), [r"C:\Users\Ann\AppData\Roaming\Orbit"]);
    assert!(pc.w.unopened().is_some_and(|u| u.is_empty()));
    pc.starts(31, DESKTOP, APP);
    assert!(!pc.w.wants_all(), "only the first time");
}

#[test]
fn an_update_is_told_from_an_installation() {
    let mut pc = Pc::new();
    let updater = r"C:\Users\Ann\AppData\Local\Orbit\Update.exe";
    pc.starts(10, DESKTOP, updater);
    let again = Change::KeyReopened { key: pc_key(LINE) };
    pc.does(10, again);
    pc.folder(10, r"C:\Users\Ann\AppData\Local\Orbit\app-3.2");
    pc.wait(5);
    pc.ends(10);
    pc.wait(35);
    let n = &pc.notes[0];
    assert!(n.entries[0].was_there);
    assert!(!pc.w.wants_all(), "nobody waits for a first opening");
    assert!(pc.w.unopened().is_none());
}

#[test]
fn a_line_of_which_only_the_end_is_known_counts() {
    let mut pc = Pc::new();
    pc.starts(10, DESKTOP, SETUP);
    let end = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Orbit";
    let made = Change::KeyEnd {
        what: KeyChange::Created,
        end: end.into(),
    };
    pc.does(10, made);
    pc.ends(10);
    pc.wait(11 * 60);
    let e = &pc.notes[0].entries[0];
    assert_eq!((e.key.as_ref(), e.path.as_str()), (None, end));
}

#[test]
fn a_new_app_that_goes_again_at_once_is_not_written() {
    let mut pc = Pc::new();
    pc.starts(10, DESKTOP, SETUP);
    pc.key(10, LINE);
    pc.does(10, Change::KeyDeleted { key: pc_key(LINE) });
    pc.ends(10);
    pc.wait(40);
    assert!(pc.notes.is_empty() && !pc.w.wants_all());
}

#[test]
fn windows_installer_in_the_background_belongs_to_the_setup() {
    let msi = r"C:\Windows\System32\msiexec.exe";
    let mut pc = Pc::new();
    pc.starts(10, DESKTOP, msi);
    pc.starts_as("S-1-5-18", 0, 20, SERVICES, msi);
    pc.starts_as("S-1-5-18", 0, 21, 20, msi);
    pc.folder(20, r"C:\Program Files\Orbit");
    pc.key(21, LINE);
    pc.wait(5);
    pc.ends(21);
    pc.ends(10);
    pc.starts(30, DESKTOP, APP);
    // The service itself stays for another ten minutes.
    pc.wait(70);
    assert_eq!(pc.notes.len(), 1);
    assert_eq!(pc.notes[0].person.as_deref(), Some(ANN));
    assert_eq!(paths(&pc.notes[0]), [r"C:\Program Files\Orbit"]);
}

#[test]
fn an_installer_without_a_setup_program_is_followed_too() {
    // A store or a shop app asks Windows Installer directly.
    let msi = r"C:\Windows\System32\msiexec.exe";
    let mut pc = Pc::new();
    pc.starts_as("S-1-5-18", 0, 20, SERVICES, msi);
    pc.folder(20, r"C:\Program Files\Orbit");
    let theirs = Change::KeyCreated {
        key: own_key(r"Software\Orbit"),
    };
    pc.event(20, theirs, Some(ANN), None);
    pc.key(20, LINE);
    pc.wait(11 * 60);
    assert_eq!(pc.notes.len(), 1);
    assert_eq!(
        pc.notes[0].person.as_deref(),
        Some(ANN),
        "whose settings it touched"
    );
}

#[test]
fn two_people_at_the_same_time_stay_apart() {
    let mut pc = Pc::new();
    pc.starts_as(ANN, 1, 10, DESKTOP, SETUP);
    pc.starts_as(
        BO,
        2,
        11,
        DESKTOP,
        r"C:\Users\Bo\Downloads\Harbor Setup.exe",
    );
    let line = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\";
    for (pid, who, app) in [(10, ANN, "Orbit"), (11, BO, "Harbor")] {
        let key = own_key(&format!("{line}{app}"));
        pc.event(pid, Change::KeyCreated { key }, Some(who), None);
        pc.ends(pid);
    }
    pc.wait(11 * 60);
    let mut got: Vec<_> = pc
        .notes
        .iter()
        .map(|n| {
            (
                n.person.clone().unwrap(),
                n.entries[0].path.replace(line, ""),
            )
        })
        .collect();
    got.sort();
    assert_eq!(
        got,
        [(ANN.into(), "Orbit".into()), (BO.into(), "Harbor".into())]
    );
    for n in &pc.notes {
        assert_eq!(n.ledger.keys().count(), 1, "nothing of the other one");
    }
}

#[test]
fn a_restart_in_the_middle_is_marked() {
    let mut pc = Pc::new();
    pc.starts(10, DESKTOP, SETUP);
    pc.folder(10, r"C:\Program Files\Orbit");
    pc.wait(20);
    let notes = pc.w.so_far();
    assert_eq!(notes[0].stage, Stage::Installing);

    let mut pc = Pc::new();
    pc.w.resume(pc.now(), notes.clone(), Vec::new(), true);
    assert!(pc.w.wants_all());
    pc.wait(60);
    // The setup goes on by itself after the restart.
    pc.starts(77, DESKTOP, SETUP);
    pc.key(77, LINE);
    pc.ends(77);
    pc.wait(11 * 60);
    assert_eq!(pc.notes.len(), 1);
    assert!(pc.notes[0].gaps.contains(&Gap::Restart));
    assert_eq!(paths(&pc.notes[0]), [r"C:\Program Files\Orbit"]);
    assert_eq!(pc.notes[0].id, notes[0].id, "the same note goes on");

    // Nothing goes on, and no app is there: it is dropped after a while.
    let mut pc = Pc::new();
    pc.w.resume(pc.now(), notes, Vec::new(), true);
    pc.wait(9 * 60);
    assert!(pc.w.wants_all());
    pc.wait(2 * 60);
    assert!(!pc.w.wants_all() && pc.notes.is_empty());
}

#[test]
fn dropped_reports_are_counted_for_who_was_followed() {
    let mut pc = Pc::new();
    pc.w.lost(5);
    pc.starts(10, DESKTOP, SETUP);
    pc.key(10, LINE);
    pc.w.lost(12);
    pc.ends(10);
    pc.wait(11 * 60);
    assert_eq!(pc.notes[0].lost, 7);
}

#[test]
fn not_more_at_once_than_makes_sense() {
    let mut pc = Pc::new();
    for i in 0..50 {
        let image = format!(r"C:\Users\Ann\Downloads\{i}\setup-{i}.exe");
        pc.starts(100 + i, DESKTOP, &image);
    }
    assert_eq!(pc.w.so_far().len(), 8);
}

/// A program can start and make things without end. The service follows only so many of
/// them, says so, and is as small as before when the installation is over.
#[test]
fn a_program_that_never_stops_making_things() {
    let mut pc = Pc::new();
    pc.starts(10, DESKTOP, SETUP);
    pc.key(10, LINE);
    for i in 0..200_000 {
        pc.folder(10, &format!(r"D:\Files\{i}"));
        pc.file(10, &format!(r"D:\Files\{i}\a.exe"));
    }
    pc.folder(10, &format!(r"D:\{}", "x".repeat(30_000)));
    pc.ends(10);
    for _ in 0..13 {
        pc.time += 59;
        pc.wait(1);
    }
    let n = &pc.notes[0];
    assert!(n.ledger.overflow);
    assert!(paths(n).len() <= 150_000);
    let unopened = pc.w.unopened().unwrap();
    assert_eq!(unopened[0].programs.len(), 50);
    // The next one is followed as always.
    pc.installs_orbit();
    pc.wait(11 * 60);
    assert!(!pc.notes[1].ledger.overflow);
}

#[test]
fn a_note_without_a_person_goes_to_nobody_it_names_someone_else_for() {
    let note_of = |setup: &str, folder: &str| {
        let mut pc = Pc::new();
        let image = setup.to_string();
        let c = Change::Started {
            parent: DESKTOP,
            image,
        };
        pc.does(10, c);
        pc.wait(5);
        pc.folder(10, folder);
        pc.key(10, LINE);
        pc.ends(10);
        pc.wait(1000);
        pc.notes.remove(0)
    };
    let of = |n: &Note, name: &str, who: &str| n.is_of(who, &format!(r"C:\Users\{name}"));

    let everyones = note_of(r"C:\Setups\Orbit Setup.exe", r"C:\Program Files\Orbit");
    assert_eq!(everyones.person, None);
    assert!(of(&everyones, "Ann", ANN) && of(&everyones, "Bo", BO));
    let place = r"C:\Users\Ann\AppData\Local\Orbit";
    for anns in [
        note_of(r"C:\Setups\Orbit Setup.exe", place),
        note_of(SETUP, r"C:\Program Files\Orbit"),
    ] {
        assert!(of(&anns, "Ann", ANN) && !of(&anns, "Bo", BO));
    }

    let mut pc = Pc::new();
    pc.installs_orbit();
    pc.wait(1000);
    let n = &pc.notes[0];
    assert!(of(n, "Ann", ANN) && !of(n, "Ann", BO));
}

#[test]
fn a_setup_with_more_lines_than_anyone_has_leaves_a_note_that_can_be_read() {
    let mut pc = Pc::new();
    pc.starts(10, DESKTOP, SETUP);
    for n in 0..3_000 {
        pc.key(10, &format!("{LINE}{n}"));
    }
    pc.wait(5);
    pc.ends(10);
    pc.wait(1000);
    let text = serde_json::to_vec(&pc.notes[0]).unwrap();
    assert!(Note::parse(&text).is_some());
}

#[test]
fn names_that_no_program_has_are_not_kept() {
    let mut pc = Pc::new();
    pc.starts(10, DESKTOP, SETUP);
    let long = format!(r"C:\Orbit\{}\part.exe", "a".repeat(30_000));
    for pid in 1_000..1_100 {
        pc.starts(pid, 10, &long);
    }
    pc.folder(10, r"C:\Program Files\Orbit");
    pc.key(10, LINE);
    pc.wait(5);
    pc.ends(10);
    for pid in 1_000..1_100 {
        pc.ends(pid);
    }
    pc.wait(1000);
    let n = &pc.notes[0];
    assert!(n.ledger.overflow);
    assert!(serde_json::to_vec(n).unwrap().len() < 100_000);
}

/// Any program can report the start of others that aren't there.
#[test]
fn programs_that_only_seem_to_start_do_not_blind_it() {
    let mut pc = Pc::new();
    for pid in 0..30_000 {
        pc.starts_as(BO, pid, 100_000 + pid, DESKTOP, r"C:\Bo\part.exe");
    }
    assert!(pc.w.is_crowded() && !pc.w.wants_all());
    pc.w.recount(&running());
    assert!(!pc.w.is_crowded());
    pc.installs_orbit();
    pc.wait(1000);
    assert_eq!(pc.notes.len(), 1);
    assert!(!pc.notes[0].ledger.overflow);

    // Before they are counted again as well.
    let mut pc = Pc::new();
    for pid in 0..30_000 {
        pc.starts_as(BO, 2, 100_000 + pid, DESKTOP, r"C:\Bo\part.exe");
    }
    pc.installs_orbit();
    pc.wait(1000);
    assert_eq!(pc.notes.len(), 1);
}

#[test]
fn nobody_can_take_all_places() {
    let mut pc = Pc::new();
    for n in 0..20 {
        pc.starts_as(BO, 2, 5_000 + n, DESKTOP, &format!(r"C:\Bo\{n}\setup.exe"));
    }
    pc.wait(5);
    pc.installs_orbit();
    pc.wait(60);
    assert_eq!(pc.dropped, 1, "one of Bo's went for it");
    pc.wait(1000);
    let anns = pc.notes.iter().filter(|n| n.person.as_deref() == Some(ANN));
    assert_eq!(anns.count(), 1);
}

#[test]
fn a_long_row_of_programs_leaves_a_note_that_can_be_read() {
    let mut pc = Pc::new();
    pc.starts(10, DESKTOP, SETUP);
    pc.folder(10, r"C:\Program Files\Orbit");
    pc.key(10, LINE);
    for pid in 1_000..1_600 {
        let up = if pid == 1_000 { 10 } else { pid - 1 };
        pc.starts(pid, up, r"C:\Users\Ann\Downloads\part.exe");
        pc.ends(pid);
    }
    pc.wait(5);
    pc.ends(10);
    pc.wait(1000);
    let text = serde_json::to_vec(&pc.notes[0]).unwrap();
    assert!(Note::parse(&text).is_some());

    // In a file anything can stand, also a program that started the one that started it.
    let mut n = pc.notes.remove(0);
    let procs = &mut n.ledger.procs;
    let last = procs.len() - 1;
    procs[last - 1].parent = Some(last);
    procs[last].parent = Some(last - 1);
    assert!(Note::parse(&serde_json::to_vec(&n).unwrap()).is_none());
}

/// Windows gives the number of a program that has ended to a new one, which can then seem to
/// have started the program that started it. Any program can report such a pair too.
#[test]
fn programs_that_started_each_other_spoil_no_note() {
    let mut pc = Pc::new();
    pc.starts(70_001, 70_002, r"D:\b\msiexec.exe");
    pc.starts(70_002, 70_001, r"D:\b\msiexec.exe");
    pc.starts(70_003, 70_003, r"D:\b\msiexec.exe");
    pc.installs_orbit();
    pc.wait(700);
    let [n] = &pc.notes[..] else {
        panic!("{:?}", pc.notes)
    };
    assert!(Note::parse(&serde_json::to_vec(n).unwrap()).is_some());
}

/// Bob reports many setups each second. Ann's is followed all the same.
#[test]
fn nobody_can_hide_the_setup_of_someone_else() {
    let mut pc = Pc::new();
    let mut fake = 20_000;
    pc.starts_as(BO, 2, 19_999, 1, r"C:\Users\Bo\Downloads\a.exe");
    let mut flood = |pc: &mut Pc| {
        for _ in 0..60 {
            fake += 1;
            pc.starts_as(BO, 2, fake, 1, r"C:\Users\Bo\Downloads\a.exe");
        }
    };
    flood(&mut pc);
    pc.starts(10, DESKTOP, SETUP);
    pc.folder(10, r"C:\Program Files\Orbit");
    pc.key(10, LINE);
    pc.ends(10);
    for _ in 0..20 {
        flood(&mut pc);
        pc.wait(1);
    }
    pc.wait(700);
    let of_ann = |n: &&Note| n.person.as_deref() == Some(ANN);
    assert_eq!(pc.notes.iter().filter(of_ann).count(), 1);
}

/// Another person's setup can say that it made the folder of someone's setup, or started it.
#[test]
fn nobody_can_call_the_setup_of_someone_else_a_part_of_theirs() {
    for made_folder in [false, true] {
        let mut pc = Pc::new();
        pc.starts_as(BO, 2, 5_000, DESKTOP, r"C:\Users\Bo\Downloads\a-setup.exe");
        match made_folder {
            true => pc.folder(5_000, r"C:\Users\Ann\Downloads"),
            false => pc.starts_as(BO, 2, 5_001, 5_000, SETUP),
        }
        pc.wait(5);
        pc.installs_orbit();
        pc.wait(20);
        pc.ends(5_000);
        pc.ends(5_001);
        pc.wait(1500);
        let of_ann = |n: &&Note| n.person.as_deref() == Some(ANN);
        assert_eq!(pc.notes.iter().filter(of_ann).count(), 1, "{made_folder}");
    }
}

/// A setup that Windows itself starts belongs to whoever sits there. Any program can say
/// that it was started by someone's desktop.
#[test]
fn nobody_can_take_the_place_of_who_sits_there() {
    for bob_first in [false, true] {
        let mut pc = Pc::new();
        // Bob's desktop is there before anyone looks where it is, or it is known.
        for known in [vec![(DESKTOP, 1), (910, 2)], vec![(910, 2)], vec![]] {
            pc.w.sessions(&known);
        }
        let says = |pc: &mut Pc, who: &str, pid: u32, desktop: u32| {
            let change = Change::Started {
                parent: desktop,
                image: r"C:\Windows\notepad.exe".into(),
            };
            let e = Event {
                person: Some(who.into()),
                session: Some(1),
                by_starter: true,
                ..Event::new(pid, change)
            };
            pc.w.take(pc.now(), e);
        };
        pc.starts_as(BO, 2, 910, 4, r"C:\Windows\explorer.exe");
        // A program of Bob's says that it is a desktop where Ann sits, and starts another.
        pc.starts_as(BO, 1, 920, 4, r"C:\Windows\explorer.exe");
        assert!(pc.w.wants_sessions() && !pc.w.wants_sessions());
        says(&mut pc, BO, 44, 920);
        if bob_first {
            says(&mut pc, BO, 40, 910);
        }
        says(&mut pc, ANN, 41, DESKTOP);
        says(&mut pc, BO, 42, 910);
        says(&mut pc, BO, 45, 920);
        // Bob's program names Ann's desktop, but it isn't the one that reports.
        let change = Change::Started {
            parent: DESKTOP,
            image: r"C:\Windows\notepad.exe".into(),
        };
        let e = Event {
            person: Some(BO.into()),
            session: Some(1),
            ..Event::new(43, change)
        };
        pc.w.take(pc.now(), e);
        pc.starts_as("S-1-5-18", 1, 10, DESKTOP, SETUP);
        pc.folder(10, r"C:\Program Files\Orbit");
        pc.key(10, LINE);
        pc.ends(10);
        pc.wait(700);
        let [n] = &pc.notes[..] else {
            panic!("{:?}", pc.notes)
        };
        assert_eq!(n.person.as_deref(), Some(ANN), "{bob_first}");
    }
}

/// One report of a setup that isn't there must not keep the service busy for hours.
#[test]
fn a_setup_that_is_not_there_is_given_up() {
    let mut pc = Pc::new();
    pc.starts(10, DESKTOP, SETUP);
    pc.wait(600);
    assert!(pc.w.wants_all(), "it can still be at its first page");
    let mut now = running();
    now.push((10, DESKTOP, "Orbit Setup.exe".into()));
    pc.w.recount(&now);
    pc.wait(60);
    assert!(pc.w.wants_all(), "it is there");
    pc.w.recount(&running());
    pc.wait(60);
    assert!(!pc.w.wants_all());
}

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % sides as u64) as usize
    }

    fn path(&mut self) -> String {
        const PARTS: [&str; 14] = [
            "Users",
            "Ann",
            "Temp",
            "Program Files",
            "İx",
            "setup.exe",
            "msiexec.exe",
            "Windows",
            "",
            "..",
            "services.exe",
            "explorer.exe",
            "Uninstall",
            "CurrentVersion",
        ];
        let parts: Vec<&str> = (0..self.roll(7))
            .map(|_| PARTS[self.roll(PARTS.len())])
            .collect();
        format!(r"C:\{}", parts.join(r"\"))
    }

    fn event(&mut self) -> Event {
        let what = [KeyChange::Created, KeyChange::Deleted, KeyChange::Reopened][self.roll(3)];
        let path = self.path();
        let change = match self.roll(9) {
            0 | 1 => Change::Started {
                parent: self.roll(30) as u32,
                image: path,
            },
            2 => Change::Ended,
            3 => Change::Created {
                path,
                folder: self.roll(2) == 0,
            },
            4 => Change::Renamed {
                from: Some(self.path()),
                to: path,
            },
            5 => Change::Deleted { path },
            6 => Change::KeyCreated { key: pc_key(&path) },
            7 => Change::KeyDeleted {
                key: own_key(&path),
            },
            _ => Change::KeyEnd { what, end: path },
        };
        Event {
            person: [None, Some(ANN.into()), Some(BO.into())][self.roll(3)].clone(),
            session: Some(self.roll(3) as u32),
            ..Event::new(self.roll(30) as u32, change)
        }
    }
}

/// Residue deletes a note that it can't believe, so the service must not write one, whatever
/// it is told.
#[test]
fn whatever_happens_the_notes_can_be_read() {
    let mut notes = 0;
    for seed in 1..120u64 {
        let mut dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut pc = Pc::new();
        for _ in 0..150 {
            let e = dice.event();
            pc.w.take(pc.now(), e);
            if dice.roll(20) == 0 {
                pc.wait(dice.roll(90) as u64);
            }
        }
        let so_far = pc.w.so_far();
        for n in so_far.iter().chain(&pc.notes) {
            notes += 1;
            let text = serde_json::to_vec(n).unwrap();
            assert!(Note::parse(&text).is_some(), "{seed}: {n:?}");
        }
    }
    assert!(notes > 100, "{notes}");
}

/// The list of apps to be opened has room for a number of them only.
#[test]
fn one_persons_many_apps_do_not_push_out_what_others_have() {
    let mut pc = Pc::new();
    let mut install = |who: &str, session, n: u32| {
        let pid = 1000 + n;
        pc.starts_as(who, session, pid, DESKTOP, SETUP);
        pc.file(pid, &format!(r"C:\Program Files\App{n}\a.exe"));
        pc.key(pid, &format!("{LINE}{n}"));
        pc.ends(pid);
        pc.wait(700);
        pc.w.unopened().map(<[_]>::to_vec)
    };
    install(BO, 2, 0);
    let all = (1..70).filter_map(|n| install(ANN, 1, n)).last().unwrap();
    assert_eq!(all.len(), 60);
    assert!(all.iter().any(|u| u.person.as_deref() == Some(BO)));
    assert!(all
        .iter()
        .any(|u| u.programs == [r"c:\program files\app69\a.exe"]));
}

/// Any program can report a setting of any person.
#[test]
fn a_setting_says_whose_installation_it_is_only_when_nobody_else_is_there() {
    for others in [false, true] {
        let mut pc = Pc::new();
        if others {
            let explorer = r"C:\Windows\explorer.exe";
            pc.w.sessions(&[(DESKTOP, 1)]);
            pc.starts_as(BO, 2, 910, 4, explorer);
            pc.w.sessions(&[(910, 2)]);
            for (who, session, pid, desktop) in [(ANN, 1, 41, DESKTOP), (BO, 2, 42, 910)] {
                let image = r"C:\Windows\notepad.exe".into();
                let parent = desktop;
                let mut e = Event::new(pid, Change::Started { parent, image });
                (e.person, e.session, e.by_starter) = (Some(who.into()), Some(session), true);
                pc.w.take(pc.now(), e);
            }
        }
        pc.starts_as(
            "S-1-5-18",
            0,
            10,
            SERVICES,
            r"C:\Windows\System32\msiexec.exe",
        );
        pc.folder(10, r"C:\Program Files\Orbit");
        let line = Change::KeyCreated { key: pc_key(LINE) };
        pc.event(10, line, None, None);
        let key = pc_key(r"Software\Orbit");
        pc.event(10, Change::KeyCreated { key }, Some(ANN), None);
        pc.ends(10);
        pc.wait(700);
        assert_eq!(pc.notes[0].person.as_deref(), (!others).then_some(ANN));
    }
}
