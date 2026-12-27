//! Registry values, file names and downloads can hold anything, and any program can
//! write them. Whatever they are, nothing in here may break off.

use residue_core::cmdline::{resolve, split};
use residue_core::model::{Hive, RegView};
use residue_core::names::{clean_app_name, clean_publisher, name_from_entry, name_from_path, Name};
use residue_core::paths::*;
use residue_core::system::PathState;
use residue_core::{acl, app::AppRecord, history, inside, protect, release, run, time, Target};

/// Pieces that mean something to one of the readers, and characters of every length.
#[rustfmt::skip]
const PIECES: &[&str] = &[
    "\"", "'", "%", "\\", "\\\\", "/", ":", ";", ",", ".", "..", " ", "\t", "\n", "\0", "*", "?",
    "|", "=", "(", ")", "{", "}", "[", "]", "-", "_", "@", "#", "0", "9", "C:", "C:\\", "\\\\?\\",
    "%ProgramFiles%", "Program Files\\", "rundll32", ".exe", ".dll", " /x ", "msiexec", "İ", "ß",
    "é", "日本", "🦀", "\u{301}", "\u{202e}", "D:", "O:BA", "(A;", "FA;;;BU)", "S-1-5", "Software\\",
    "2026-12-27", "T10:00:00Z", "18446744073709551616", "v1.2.3", "Inc.", "GmbH", "Harbor",
];

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % sides as u64) as usize
    }
    fn text(&mut self) -> String {
        let n = self.roll(9);
        (0..n).map(|_| PIECES[self.roll(PIECES.len())]).collect()
    }
}

#[test]
fn no_text_breaks_a_reader() {
    let mut dice = Dice(0x5265_7369_6475);
    let now = std::time::SystemTime::now();
    for _ in 0..60_000 {
        let (a, b) = (dice.text(), dice.text());
        let side = dice.roll(3);
        let state = |_: &str| [PathState::Exists, PathState::Missing, PathState::Unreadable][side];
        let env = |n: &str| n.len().is_multiple_of(2).then(|| b.clone());
        let done = std::panic::catch_unwind(|| {
            let _ = (split(&a, &env, &state), resolve(&a, &env, &state));
            let _ = (normalize(&a), is_within(&a, &b), is_judgeable(&a));
            let _ = (parent(&a), file_name(&a), expand_env(&a, &env));
            let _ = (name_fits(&a, &b), path_fits(&a, &b));
            let _ = (clean_app_name(&a), clean_publisher(&a), name_from_path(&a));
            let _ = (
                name_from_entry(&a, &b),
                Name::of(&a).likeness(&Name::of(&b)),
            );
            let _ = (
                acl::others_can_swap(&a, false),
                acl::others_can_swap(&a, true),
            );
            let _ = (AppRecord::from_json(&a), AppRecord::file_name(&a));
            let _ = (history::OwnerHistory::from_json(&a), inside::holders(&a));
            let _ = (inside::is_cache(&a, &|_| true), inside::kind_of_file(&a));
            let _ = protect::class_part(Hive::CurrentUser, &a);
            let _ = protect::is_windows_menu_folder(&a);
            for t in [
                Target::Folder { path: a.clone() },
                Target::Task { path: a.clone() },
                Target::RegValue {
                    hive: Hive::LocalMachine,
                    view: RegView::Native64,
                    key: a.clone(),
                    name: b.clone(),
                },
            ] {
                let _ = protect::check(&t, &Default::default());
                let _ = protect::shared_link(&t);
                let _ = protect::check_named(&t, &Default::default());
            }
            let _ = (release::read(&a, &b), release::unpack(a.as_bytes()));
            let _ = (release::Version::parse(&a), time::seconds(&a));
            let _ = time::days_since(&a, now);
            let boot = time::Boot {
                at: &b,
                up: Some(5),
            };
            let _ = run::last(&a, boot);
        });
        assert!(done.is_ok(), "{a:?} and {b:?}");
    }
}
