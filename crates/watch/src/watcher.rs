//! From Windows' reports to notes: when an installation begins, whose work is whose,
//! and when it has ended.
//!
//! The service hands in every report and, once a second, the time. It gets back whether
//! to listen to everything and which notes to write. Two clocks are used: one of the
//! day, for what people read, and one that stands still while the PC sleeps, for waiting.

use std::collections::{BTreeMap, BTreeSet};

use residue_core::paths::{file_name, is_within};
use residue_core::trace::{is_person, Change, Event};

use crate::ledger::Ledger;
use crate::note::{Entry, Gap, Kind, Note, Stage, Unopened};
use crate::sign::{self, Sign};
pub use crate::take::Boot;
use crate::take::{Take, View};

const SECOND: u64 = 1000;
const MINUTE: u64 = 60 * SECOND;

/// An installation has ended when nothing new came for this long.
const QUIET: u64 = 30 * SECOND;
/// After this long a setup isn't followed any further.
const LONGEST: u64 = 4 * 60 * MINUTE;
/// The same for a program that may only be an app in the Downloads folder.
const LONGEST_UNSURE: u64 = 30 * MINUTE;
/// An app's own updater that makes nothing for this long isn't updating.
const IDLE_UPDATER: u64 = 2 * MINUTE;
/// The app is installed, but the setup is still open, at its last page.
const LEFT_OPEN: u64 = 10 * MINUTE;
/// How long the first opening of a new app is waited for.
const FIRST_OPENING: u64 = 10 * MINUTE;
/// How long an app that was opened for the first time is listened to.
const AFTER_OPENING: u64 = MINUTE;
/// How long programs of an installation are waited for after a restart.
const AFTER_RESTART: u64 = 10 * MINUTE;
/// More at the same time than anyone installs.
const MOST: usize = 8;
const MOST_UNOPENED: usize = 60;
/// Separate things in all installations that are followed, so that the service stays small
/// whatever a program does. Each of them is a few hundred bytes.
const MOST_THINGS: usize = 150_000;
const UNOPENED_DAYS: u64 = 90;

/// The time, in milliseconds.
#[derive(Debug, Clone, Copy, Default)]
pub struct Now {
    /// Since 1970.
    pub wall: u64,
    /// Since Windows started, without the time that the PC slept.
    pub awake: u64,
}

/// What the service has to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Do {
    Write(Box<Note>),
    /// Nothing came of it, so its note goes, if there is one.
    Drop(String),
}

pub struct Watcher {
    windows: String,
    /// The folder of the service itself, whose programs aren't looked at.
    own: String,
    takes: Vec<Take>,
    unopened: Vec<Unopened>,
    unopened_changed: bool,
    /// Every program that runs now: its parent's number, its path and its session.
    running: BTreeMap<u32, (u32, String, Option<u32>)>,
    /// Who sits at which session.
    people: BTreeMap<u32, String>,
    lost: u32,
    /// How many things are known in all of `takes`.
    things: usize,
    counter: u64,
    now: Now,
    boot: Boot,
}

impl Watcher {
    /// `running` holds every program that runs now: number, parent's number, path or name.
    pub fn new(windows: &str, own: &str, running: &[(u32, u32, String)], boot: Boot) -> Self {
        let running = running
            .iter()
            .map(|(pid, up, image)| (*pid, (*up, image.clone(), None)))
            .collect();
        Watcher {
            windows: windows.to_string(),
            own: own.to_string(),
            takes: Vec::new(),
            unopened: Vec::new(),
            unopened_changed: false,
            running,
            people: BTreeMap::new(),
            lost: 0,
            things: 0,
            counter: 0,
            now: Now::default(),
            boot,
        }
    }

    /// Goes on with what a service that ended in the middle had written down.
    pub fn resume(&mut self, now: Now, notes: Vec<Note>, unopened: Vec<Unopened>, restart: bool) {
        self.now = now;
        self.unopened = unopened;
        let running = if restart { Vec::new() } else { self.list() };
        let fresh = self.list();
        for n in notes
            .into_iter()
            .filter(|n| n.stage != Stage::Done)
            .take(MOST)
        {
            let mut ledger = n.ledger;
            ledger.resume(&running);
            if restart {
                ledger.resume(&fresh);
            }
            let mut gaps = n.gaps;
            gaps.insert(if restart { Gap::Restart } else { Gap::Stopped });
            self.takes.push(Take {
                id: n.id,
                kind: n.kind,
                sign: Sign::Name,
                person: n.person,
                session: None,
                started: n.started,
                heard_from: Some(n.heard_from),
                ledger,
                setup: n.setup_process,
                entries: n.entries,
                gaps,
                lost: n.lost,
                began: now.awake,
                changed: now.awake,
                seen: (0, 0, 0),
                installed: (n.stage == Stage::Installed).then_some(now.awake),
                opened: None,
                resumed: true,
            });
        }
    }

    fn list(&self) -> Vec<(u32, u32, String)> {
        let one =
            |(pid, (up, image, _)): (&u32, &(u32, String, Option<u32>))| (*pid, *up, image.clone());
        self.running.iter().map(one).collect()
    }

    /// Whether everything has to be listened to now, and not only the start of programs.
    pub fn wants_all(&self) -> bool {
        !self.takes.is_empty()
    }

    /// The service listens to everything from `wall` on.
    pub fn listens(&mut self, wall: u64) {
        for t in &mut self.takes {
            t.heard_from.get_or_insert(wall);
        }
    }

    /// How many reports Windows had to drop up to now.
    pub fn lost(&mut self, all: u32) {
        let more = all.saturating_sub(self.lost);
        self.lost = all;
        for t in &mut self.takes {
            t.lost = t.lost.saturating_add(more);
        }
    }

    /// Apps that weren't opened yet, when that has changed.
    pub fn unopened(&mut self) -> Option<&[Unopened]> {
        std::mem::take(&mut self.unopened_changed).then_some(&self.unopened)
    }

    pub fn take(&mut self, now: Now, e: Event) {
        self.now = now;
        let (mut up, mut by) = (0, String::new());
        match &e.change {
            Change::Started { parent, image } => {
                up = *parent;
                let starter = self.running.get(parent);
                by = starter.map(|s| s.1.clone()).unwrap_or_default();
                // Explorer runs as the person at the screen, whoever else is at work there.
                let desktop = file_name(&by).eq_ignore_ascii_case("explorer.exe");
                if let (true, Some(s), Some(p)) = (desktop, e.session, &e.person) {
                    if is_person(p) {
                        self.people.insert(s, p.clone());
                    }
                }
                self.running
                    .insert(e.pid, (*parent, image.clone(), e.session));
            }
            Change::Ended => {
                self.running.remove(&e.pid);
            }
            _ => {}
        }
        let adds = matches!(
            e.change,
            Change::Created { .. }
                | Change::Renamed { .. }
                | Change::KeyCreated { .. }
                | Change::KeyEnd { .. }
        );
        for t in &mut self.takes {
            if !t.accepts(&e) {
                continue;
            }
            if adds && self.things >= MOST_THINGS {
                t.ledger.overflow = true;
                continue;
            }
            let before = t.ledger.count();
            t.ledger.take(e.clone());
            self.things = (self.things + t.ledger.count()).saturating_sub(before);
        }
        if let Change::Started { image, .. } = &e.change {
            self.started(&e, image, up, &by);
        }
    }

    /// Decides whether a program that has just started begins an installation.
    fn started(&mut self, e: &Event, image: &str, up: u32, by: &str) {
        if self.takes.len() >= MOST || (!self.own.is_empty() && is_within(image, &self.own)) {
            return;
        }
        let person = e
            .person
            .clone()
            .filter(|p| is_person(p))
            .or_else(|| self.people.get(&e.session?).cloned());
        if let Some(sign) = sign::of(image, by, &self.windows) {
            let from_service = file_name(by).eq_ignore_ascii_case("services.exe");
            let known = |t: &Take| {
                t.kind == Kind::Setup
                    && (from_service
                        // Quick to tell, for a setup that starts hundreds of parts.
                        || t.descends(e.pid)
                        || t.ledger
                            .find(e.pid)
                            .is_some_and(|i| t.crew(&self.windows).ours.contains(&i)))
            };
            if !self.takes.iter().any(known) {
                self.begin(e, Kind::Setup, sign, person, Vec::new());
            }
            return;
        }
        let first = |u: &Unopened| {
            u.folders.iter().any(|f| is_within(image, f))
                && (u.person.is_none() || person.is_none() || u.person == person)
        };
        if sign::is_uninstaller(image) {
            return;
        }
        // Not by the setup itself, which is still followed.
        let followed = self
            .takes
            .iter()
            .any(|t| t.descends(e.pid) || t.descends(up));
        if let Some(i) = self.unopened.iter().position(first).filter(|_| !followed) {
            let u = self.unopened.remove(i);
            self.unopened_changed = true;
            self.begin(e, Kind::Opening, Sign::Name, person.or(u.person), u.entries);
        }
    }

    fn begin(
        &mut self,
        e: &Event,
        kind: Kind,
        sign: Sign,
        person: Option<String>,
        entries: Vec<Entry>,
    ) {
        let mut before = self.list();
        before.retain(|(pid, ..)| *pid != e.pid);
        let mut ledger = Ledger::new(&before);
        ledger.take(e.clone());
        let Some(setup) = ledger.find(e.pid) else {
            return;
        };
        let started = if e.at > 0 { e.at } else { self.now.wall };
        // Another one is being followed already, so nothing of this one was missed.
        let heard = self.takes.iter().any(|t| t.heard_from.is_some());
        self.counter += 1;
        self.takes.push(Take {
            id: format!(
                "{:012x}{:04x}",
                started & 0xffff_ffff_ffff,
                self.counter & 0xffff
            ),
            kind,
            sign,
            person,
            session: e.session,
            started,
            heard_from: heard.then_some(started),
            ledger,
            setup,
            entries,
            gaps: BTreeSet::new(),
            lost: 0,
            began: self.now.awake,
            changed: self.now.awake,
            seen: (0, 0, 0),
            installed: None,
            opened: None,
            resumed: false,
        });
    }

    /// Looks at every installation. Call it about once a second.
    pub fn tick(&mut self, now: Now) -> Vec<Do> {
        self.now = now;
        let mut out = Vec::new();
        for mut t in std::mem::take(&mut self.takes) {
            if t.person.is_none() {
                t.person = t.session.and_then(|s| self.people.get(&s).cloned());
            }
            let view = t.look(now, &self.windows);
            match self.judge(&mut t, &view) {
                Verdict::GoesOn => self.takes.push(t),
                Verdict::Nothing => out.push(Do::Drop(t.id)),
                Verdict::Ended => {
                    self.remember_unopened(&t, &view);
                    out.push(match t.note(&view, Stage::Done, now, &self.boot) {
                        Some(n) => Do::Write(Box::new(n)),
                        None => Do::Drop(t.id),
                    });
                }
            }
        }
        self.things = self.takes.iter().map(|t| t.ledger.count()).sum();
        out
    }

    fn judge(&self, t: &mut Take, view: &View) -> Verdict {
        let now = self.now.awake;
        let age = now.saturating_sub(t.began);
        let quiet = now.saturating_sub(t.changed);
        if t.kind == Kind::Opening {
            return if age >= AFTER_OPENING {
                Verdict::Ended
            } else {
                Verdict::GoesOn
            };
        }
        let installed = !view.entries.is_empty();
        if age >= LONGEST {
            t.gaps.insert(Gap::TooLong);
            return if installed {
                Verdict::Ended
            } else {
                Verdict::Nothing
            };
        }
        if !installed {
            let longest = match t.sign {
                _ if t.resumed && !view.busy => AFTER_RESTART,
                Sign::Installer | Sign::Name => LONGEST,
                Sign::Place | Sign::OwnUpdater => LONGEST_UNSURE,
            };
            let idle = t.sign == Sign::OwnUpdater && quiet >= IDLE_UPDATER;
            let over = !view.busy && quiet >= QUIET && !t.resumed;
            return if over || idle || age >= longest {
                Verdict::Nothing
            } else {
                Verdict::GoesOn
            };
        }
        let ended = if view.busy {
            quiet >= LEFT_OPEN
        } else {
            quiet >= QUIET
        };
        if !ended {
            return Verdict::GoesOn;
        }
        let since = *t.installed.get_or_insert(now);
        // An update: the app was opened long ago.
        let only_update = view.entries.iter().all(|e| e.was_there);
        let opened = t
            .opened
            .is_some_and(|at| now.saturating_sub(at) >= AFTER_OPENING);
        if only_update || opened || now.saturating_sub(since) >= FIRST_OPENING {
            Verdict::Ended
        } else {
            Verdict::GoesOn
        }
    }

    fn remember_unopened(&mut self, t: &Take, view: &View) {
        let day = 24 * 60 * MINUTE;
        let old = self.unopened.len();
        let now = self.now.wall;
        self.unopened
            .retain(|u| now.saturating_sub(u.since) < UNOPENED_DAYS * day);
        self.unopened_changed |= self.unopened.len() != old;
        let new = view.entries.iter().any(|e| !e.was_there);
        let folders = t.folders(&view.crew);
        if t.kind == Kind::Setup && new && !view.opened && !folders.is_empty() {
            self.unopened.push(Unopened {
                folders,
                person: t.person.clone(),
                entries: view.entries.clone(),
                since: now,
            });
            let over = self.unopened.len().saturating_sub(MOST_UNOPENED);
            self.unopened.drain(..over);
            self.unopened_changed = true;
        }
    }

    /// The notes as they stand, for the disk: in case Windows restarts, or because the
    /// service is asked to stop.
    pub fn so_far(&mut self) -> Vec<Note> {
        let now = self.now;
        let mut takes = std::mem::take(&mut self.takes);
        let notes = takes
            .iter_mut()
            .filter_map(|t| {
                let view = t.look(now, &self.windows);
                let stage = match t.installed {
                    Some(_) => Stage::Installed,
                    None => Stage::Installing,
                };
                t.note(&view, stage, now, &self.boot)
            })
            .collect();
        self.takes = takes;
        notes
    }
}

enum Verdict {
    GoesOn,
    /// Nothing was installed.
    Nothing,
    Ended,
}
