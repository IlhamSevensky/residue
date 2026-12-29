//! One installation that is being followed: which programs belong to it, whether it
//! still works, and what it has made up to now.

use std::collections::BTreeSet;

use residue_core::paths::{file_name, is_within};
use residue_core::trace::{Change, Event, Key};

use crate::ledger::{entry_in, is_msiexec_service, Crew, Ledger, Proc, Trail};
use crate::note::{Entry, Gap, Kind, Note, Stage, NOTE_VERSION};
use crate::sign::{self, Sign};
use crate::watcher::Now;

/// An app's programs are in one or two folders. Every program that starts is compared
/// with them, so there must not be thousands.
const MOST_PROGRAMS: usize = 50;
/// No setup adds that many lines to Installed apps.
const MOST_ENTRIES: usize = 500;

pub struct Take {
    pub id: String,
    pub kind: Kind,
    pub sign: Sign,
    pub person: Option<String>,
    pub session: Option<u32>,
    pub started: u64,
    pub heard_from: Option<u64>,
    pub ledger: Ledger,
    pub setup: usize,
    /// For an opening: the app's own lines, known from its installation.
    pub entries: Vec<Entry>,
    pub gaps: BTreeSet<Gap>,
    pub lost: u32,
    /// On the clock that stands still in sleep, like all times below.
    pub began: u64,
    pub changed: u64,
    pub seen: (usize, usize, usize),
    pub installed: Option<u64>,
    pub opened: Option<u64>,
    /// Goes on after a restart, or after the service was stopped.
    pub resumed: bool,
}

/// When Windows started.
#[derive(Debug, Clone, Default)]
pub struct Boot {
    pub at: String,
    pub up_seconds: Option<u64>,
}

/// What a look at one installation says.
pub struct View {
    pub crew: Crew,
    /// Its setup programs are still running.
    pub busy: bool,
    pub entries: Vec<Entry>,
    pub opened: bool,
}

impl Take {
    pub fn trail(&self, windows: &str) -> Trail {
        Trail {
            setup: Some(self.setup),
            windows_dir: windows.to_string(),
            ..Default::default()
        }
    }

    pub fn crew(&self, windows: &str) -> Crew {
        self.ledger.crew(&self.trail(windows))
    }

    /// The programs that do the installing. An installed app that the setup opened at its
    /// end isn't one, nor is what that app starts in turn.
    pub fn workers(&self, crew: &Crew, windows: &str) -> BTreeSet<usize> {
        let procs = &self.ledger.procs;
        let mut out = BTreeSet::new();
        // Who starts a program comes before it in the list.
        for &i in &crew.ours {
            let p = &procs[i];
            let by = p.parent.map_or("", |q| &procs[q].image);
            let helper = is_within(&p.image, windows)
                && p.parent.is_some_and(|q| out.contains(&q))
                && !file_name(&p.image).eq_ignore_ascii_case("explorer.exe");
            let works = if i == self.setup {
                self.kind == Kind::Setup
            } else {
                sign::of(&p.image, by, windows).is_some() || helper
            };
            if works {
                out.insert(i);
            }
        }
        out
    }

    pub fn entries(&self, crew: &Crew) -> Vec<Entry> {
        let mine = |by: usize| crew.ours.contains(&by) || crew.shared.contains(&by);
        let mut out: Vec<Entry> = Vec::new();
        let mut known = BTreeSet::new();
        let mut add = |key: Option<&Key>, path: &str, was_there: bool| {
            if out.len() >= MOST_ENTRIES {
                return;
            }
            let Some(line) = entry_in(path) else { return };
            let key = key.map(|k| Key {
                hive: k.hive,
                path: line.to_string(),
            });
            if known.insert((key.clone(), line.to_ascii_lowercase())) {
                out.push(Entry {
                    key,
                    path: line.to_string(),
                    was_there,
                });
            }
        };
        // Something new inside a line that was there is an update too.
        let new = |path: &str| entry_in(path).is_some_and(|e| e.len() == path.len());
        for m in self.ledger.keys().filter(|m| mine(m.by)) {
            add(Some(&m.key), &m.key.path, !new(&m.key.path));
        }
        for m in self.ledger.ends().filter(|m| mine(m.by)) {
            add(None, &m.end, !new(&m.end));
        }
        for m in self.ledger.reopened().filter(|m| mine(m.by)) {
            add(Some(&m.key), &m.key.path, true);
        }
        for m in self.ledger.reopened_ends().filter(|m| mine(m.by)) {
            add(None, &m.end, true);
        }
        out
    }

    /// The outermost new folders, where the app's programs will be.
    pub fn programs(&self, crew: &Crew) -> Vec<String> {
        let mine = |by: usize| crew.ours.contains(&by) || crew.shared.contains(&by);
        let made = self.ledger.programs().filter(|(_, by)| mine(*by));
        let mut all: Vec<&String> = made.map(|(p, _)| p).collect();
        all.retain(|p| !sign::in_temp(p) && !sign::is_uninstaller(p));
        // The app's own is most often the least deep.
        all.sort_by_key(|p| p.matches('\\').count());
        all.into_iter().take(MOST_PROGRAMS).cloned().collect()
    }

    pub fn look(&mut self, now: Now, windows: &str) -> View {
        let crew = self.crew(windows);
        let procs = &self.ledger.procs;
        let workers = self.workers(&crew, windows);
        let service = |p: &Proc| is_msiexec_service(p, procs);
        let busy = workers
            .iter()
            .any(|&i| !procs[i].ended && !procs[i].before && !service(&procs[i]));
        let by_worker = |by: usize| workers.contains(&by) || crew.shared.contains(&by);
        let seen = (
            workers.len(),
            self.ledger.paths().filter(|m| by_worker(m.by)).count(),
            self.ledger.keys().filter(|m| by_worker(m.by)).count()
                + self.ledger.ends().filter(|m| by_worker(m.by)).count(),
        );
        if seen != self.seen {
            self.seen = seen;
            self.changed = now.awake;
        }
        let opened = crew.ours.iter().any(|&i| {
            let p = &procs[i];
            let made = || {
                let m = self.ledger.maker_of(&p.image);
                m.is_some_and(|m| crew.ours.contains(&m.by) || crew.shared.contains(&m.by))
            };
            !p.before
                && !p.image.is_empty()
                && !workers.contains(&i)
                && !sign::is_uninstaller(&p.image)
                && made()
        });
        if opened && self.opened.is_none() {
            self.opened = Some(now.awake);
        }
        let entries = if self.kind == Kind::Opening {
            self.entries.clone()
        } else {
            self.entries(&crew)
        };
        View {
            crew,
            busy,
            entries,
            opened,
        }
    }

    pub fn note(&self, view: &View, stage: Stage, now: Now, boot: &Boot) -> Option<Note> {
        let (ledger, setup) = self.ledger.only(&view.crew, Some(self.setup));
        Some(Note {
            version: NOTE_VERSION,
            id: self.id.clone(),
            kind: self.kind,
            stage,
            person: self.person.clone(),
            started: self.started,
            finished: now.wall.max(self.started),
            heard_from: self.heard_from.unwrap_or(now.wall),
            setup: self.ledger.procs[self.setup].image.clone(),
            setup_process: setup?,
            ledger,
            entries: view.entries.clone(),
            lost: self.lost,
            gaps: self.gaps.clone(),
            booted_at: boot.at.clone(),
            up_seconds: boot.up_seconds,
        })
    }

    /// Whether a report is this installation's business. Settings of another person
    /// aren't. `nobody_else` says that no other person is known to be at work: any program can
    /// report a setting of someone else, so only then it tells whose installation this is.
    pub fn accepts(&mut self, e: &Event, nobody_else: impl Fn(&str) -> bool) -> bool {
        let setting = matches!(
            e.change,
            Change::KeyCreated { .. } | Change::KeyDeleted { .. } | Change::KeyReopened { .. }
        );
        let Some(whose) = e.person.as_ref().filter(|_| setting) else {
            return true;
        };
        if self.person.is_none() && nobody_else(whose) && self.descends(e.pid) {
            self.person = Some(whose.clone());
        }
        self.person
            .as_ref()
            .is_some_and(|p| p.eq_ignore_ascii_case(whose))
    }

    /// Whether a program is the setup or was started by it.
    pub fn descends(&self, pid: u32) -> bool {
        let mut at = self.ledger.find(pid);
        for _ in 0..64 {
            match at {
                Some(i) if i == self.setup => return true,
                Some(i) => at = self.ledger.procs[i].parent,
                None => return false,
            }
        }
        false
    }
}
