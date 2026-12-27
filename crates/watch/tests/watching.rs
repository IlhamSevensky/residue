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

    fn key(&mut self, pid: u32, path: &str) {
        self.does(pid, Change::KeyCreated { key: pc_key(path) });
    }

    /// Downloads folder, two clicks, done.
    fn installs_orbit(&mut self) {
        self.starts(10, DESKTOP, SETUP);
        self.wait(5);
        self.folder(10, r"C:\Program Files\Orbit");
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
    assert_eq!(left[0].folders, [r"C:\Program Files\Orbit"]);
    assert!(pc.w.unopened().is_none(), "nothing new since");

    pc.wait(3600);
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
    assert_eq!(unopened[0].folders.len(), 50);
    // The next one is followed as always.
    pc.installs_orbit();
    pc.wait(11 * 60);
    assert!(!pc.notes[1].ledger.overflow);
}
