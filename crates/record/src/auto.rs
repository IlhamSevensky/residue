//! From what the service wrote down to app records.
//!
//! Nobody looked at the PC before the installation, so what was there is worked out
//! backwards: it is what is there now, without what the installation made. The service
//! may not read anyone's settings either, so the last gaps in its notes are filled here,
//! where Residue runs as the person.

use std::collections::BTreeMap;
use std::time::{Duration, UNIX_EPOCH};

use residue_core::app::AppRecord;
use residue_core::channel::Channel;
use residue_core::paths::{file_name, is_someone_elses, normalize, parent};
use residue_core::system::SystemView;
use residue_core::time::{rfc3339, seconds};
use residue_core::trace::Key;
use residue_core::{Hive, Target};
use residue_watch::ledger::{Crew, Ledger, Trail};
use residue_watch::note::{Gap, Kind, Note};

use crate::baseline::{App, Baseline, Thing};
use crate::recording::{self, Auto, Input, Interruption, Output};

/// Every place where a key with this end is. Programs keep the top of a list of settings
/// open, so it goes on right below that, or below `Software`, or below the half of it that
/// 32-bit programs see.
fn places(view: &dyn SystemView, end: &str) -> Vec<Key> {
    let below_software = format!(r"Software\{end}");
    let of_32_bit = format!(r"Software\WOW6432Node\{end}");
    let mut out = Vec::new();
    for path in [end, &below_software, &of_32_bit] {
        for hive in [Hive::CurrentUser, Hive::LocalMachine] {
            if view.key_exists(hive, path) == Some(true) {
                out.push(Key {
                    hive,
                    path: path.to_string(),
                });
            }
        }
    }
    out
}

/// A note, with everything that this PC says about it.
struct Look<'a> {
    view: &'a dyn SystemView,
    note: &'a Note,
    ledger: Ledger,
    after: &'a Baseline,
    crew: Crew,
    /// The note's apps that are still there: whether each is new, or was updated.
    apps: Vec<(App, bool)>,
}

impl<'a> Look<'a> {
    fn new(view: &'a dyn SystemView, note: &'a Note, after: &'a Baseline) -> Self {
        let mut ledger = note.ledger.clone();
        // One that nothing was written to since is an old one that has the same end.
        let is_old = |k: &Key| {
            let written = view.key_written(k.hive, &k.path);
            written.is_some_and(|t| t + 1000 < note.started)
        };
        ledger.place(|end| match places(view, end).as_slice() {
            [one] if !is_old(one) => Some(one.clone()),
            _ => None,
        });
        let line = |a: &App| {
            let key = a.key.as_ref()?;
            let same =
                |hive, path: &str| hive == key.hive && normalize(path) == normalize(&key.path);
            let mut is_new = None;
            for e in &note.entries {
                let hit = match &e.key {
                    Some(k) => same(k.hive, &k.path),
                    None => places(view, &e.path).iter().any(|k| same(k.hive, &k.path)),
                };
                if hit {
                    is_new = Some(is_new.unwrap_or(false) || !e.was_there);
                }
            }
            is_new
        };
        let apps = after
            .apps
            .iter()
            .filter(|a| !a.shared_part && !is_residue(a))
            .filter_map(|a| Some((a.clone(), line(a)?)))
            .collect();
        let mut look = Look {
            view,
            note,
            ledger,
            after,
            crew: Crew::default(),
            apps,
        };
        look.crew = look.find_crew();
        look.add_early_folders();
        look
    }

    fn find_crew(&self) -> Crew {
        self.ledger.crew(&Trail {
            setup: Some(self.note.setup_process),
            windows_dir: self.view.env("SystemRoot").unwrap_or_default(),
            ..Default::default()
        })
    }

    /// The service listens a moment after a setup has started. A folder that was made in
    /// that moment wasn't seen, but the setup went on to write to it.
    fn add_early_folders(&mut self) {
        let time = self.note.started..=self.note.heard_from;
        let ours = |by: usize| self.crew.ours.contains(&by);
        // Every folder that something of theirs is in: there can be very many paths.
        let mut above: BTreeMap<String, usize> = BTreeMap::new();
        for m in self.ledger.paths().filter(|m| ours(m.by) && !m.moved) {
            let mut at = normalize(&m.path);
            while above.insert(at.clone(), m.by).is_none() {
                let Some(up) = parent(&at) else { break };
                at = up;
            }
        }
        let early: Vec<(String, usize)> = self
            .after
            .things
            .iter()
            .filter_map(|t| match &t.target {
                Target::Folder { path } => Some(path),
                _ => None,
            })
            .filter(|f| self.ledger.maker_of(f).is_none())
            .filter_map(|f| {
                let by = *above.get(&normalize(f))?;
                let made = self.view.made_at(f)?;
                time.contains(&made).then(|| (f.clone(), by))
            })
            .collect();
        for (folder, by) in early {
            self.ledger.add_folder(folder, by);
        }
    }

    /// Whether the installation made it, or it uses something that the installation made.
    fn is_new(&self, t: &Thing) -> bool {
        let ours = |by: usize| self.crew.ours.contains(&by) || self.crew.shared.contains(&by);
        let made = |path: &str| {
            let m = self.ledger.maker_of(path);
            m.is_some_and(|m| ours(m.by) && !m.moved)
        };
        let itself = match &t.target {
            Target::File { path } | Target::Folder { path } | Target::Shortcut { path } => {
                made(path)
            }
            Target::RegKey { hive, key, .. } => {
                let key = Key {
                    hive: *hive,
                    path: key.clone(),
                };
                self.ledger.key_maker(&key).is_some_and(|m| ours(m.by))
            }
            _ => false,
        };
        itself || t.points_to.iter().any(|p| made(p))
    }

    /// What was there before. `known` says which updated apps have a recording to add to;
    /// the others are left as if nothing had happened.
    fn before(&self, known: &dyn Fn(&App) -> bool) -> Baseline {
        let mut out = self.after.clone();
        out.taken_at = text(self.note.started);
        out.things.retain(|t| !self.is_new(t));
        out.apps.retain_mut(|a| {
            let id = &a.identity.id;
            match self.apps.iter().find(|(mine, _)| mine.identity.id == *id) {
                Some((_, true)) => false,
                Some((mine, false)) if known(mine) => {
                    // Any other version makes it an update.
                    a.identity.version.push('?');
                    true
                }
                _ => true,
            }
        });
        out
    }

    fn doubtful(&self) -> Vec<Key> {
        let ours = |by: usize| self.crew.ours.contains(&by);
        let ends = self.ledger.ends().filter(|m| ours(m.by));
        ends.flat_map(|m| places(self.view, &m.end))
            .filter(|k| self.ledger.key_maker(k).is_none())
            .collect()
    }
}

fn is_residue(a: &App) -> bool {
    let name = |c: Channel| c.app_name();
    let key = a
        .key
        .as_ref()
        .map(|k| file_name(&k.path))
        .unwrap_or_default();
    [name(Channel::Prod), name(Channel::Staging)].contains(&key)
}

fn text(ms: u64) -> String {
    rfc3339(UNIX_EPOCH + Duration::from_millis(ms))
}

/// Whether someone recorded the same installation by hand.
fn recorded_by_hand(note: &Note, app: &App, records: &[AppRecord]) -> bool {
    let (from, to) = (note.started as i64 / 1000, note.finished as i64 / 1000);
    let same = |r: &&AppRecord| r.app.id.eq_ignore_ascii_case(&app.identity.id);
    records.iter().filter(same).any(|r| {
        r.installs.iter().filter(|i| !i.automatic).any(|i| {
            let (Some(a), Some(b)) = (seconds(&i.started_at), seconds(&i.finished_at)) else {
                return false;
            };
            a <= to && from <= b
        })
    })
}

/// Turns a note into app records. Empty when there is nothing to say: the app is gone
/// again, it was only updated and nothing is known about it, or someone recorded it.
pub fn build(
    view: &dyn SystemView,
    note: &Note,
    after: &Baseline,
    records: &[AppRecord],
    own_dirs: Vec<String>,
) -> Output {
    // Nobody looked before, so an app that can't be read says nothing about the others.
    let after = &after.as_known();
    let mut look = Look::new(view, note, after);
    let has_recording = |a: &App| {
        let same = |r: &&AppRecord| r.app.id.eq_ignore_ascii_case(&a.identity.id);
        records
            .iter()
            .find(same)
            .is_some_and(|r| !r.installs.is_empty())
    };
    // An app that was opened for the first time is one that a recording is about.
    let opening = note.kind == Kind::Opening;
    if opening {
        look.apps.iter_mut().for_each(|(_, new)| *new = false);
    }
    look.apps
        .retain(|(a, new)| (*new || has_recording(a)) && !recorded_by_hand(note, a, records));
    if look.apps.is_empty() {
        return Output::default();
    }
    let before = look.before(&has_recording);
    // One that Windows started for nobody in particular can be in someone else's folder.
    let profile = view.env("USERPROFILE").unwrap_or_default();
    let is_told = |s: &String| !opening && !s.is_empty() && !is_someone_elses(s, &profile);
    let setup = Some(note.setup.clone()).filter(is_told);
    recording::build(
        view,
        &Input {
            before: &before,
            after,
            ledger: Some(&look.ledger),
            setup: setup.as_deref().map(|s| file_name(s).to_string()),
            setup_path: setup,
            setup_process: Some(note.setup_process),
            lost: note.lost,
            interrupted: note
                .gaps
                .contains(&Gap::Restart)
                .then_some(Interruption::Restart),
            finished_at: text(note.finished),
            own_dirs,
            auto: Some(Auto {
                opening,
                doubtful: look.doubtful(),
                paused: note.gaps.contains(&Gap::Stopped),
                endless: note.gaps.contains(&Gap::TooLong),
            }),
        },
    )
}
