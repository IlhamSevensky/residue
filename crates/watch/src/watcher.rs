//! From Windows' reports to notes: when an installation begins, whose work is whose,
//! and when it has ended.
//!
//! The service hands in every report and, once a second, the time. It gets back whether
//! to listen to everything and which notes to write. Two clocks are used: one of the
//! day, for what people read, and one that stands still while the PC sleeps, for waiting.

use std::collections::{BTreeMap, BTreeSet};

use residue_core::paths::{file_name, is_within, normalize};
use residue_core::trace::{is_person, Change, Event};

use crate::ledger::{Ledger, MAX_NAME};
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
/// Programs that are remembered as running. A PC has a few hundred. Well below what one
/// installation holds, which begins with all of them.
const MOST_RUNNING: usize = 5_000;
const MOST_PEOPLE: usize = 1_000;
/// Setups that one person starts while others are followed, in one second. Each of them has to be
/// compared with all programs of the others.
const MOST_COMPARED: usize = 50;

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
    people: Vec<(u32, String)>,
    /// Of a desktop that has just started Windows has to say where it is.
    new_desktop: bool,
    /// What had to go for someone else's installation.
    given_up: Vec<String>,
    /// Setups that were compared since the last look, for each person who started them.
    compared: BTreeMap<Option<String>, usize>,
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
            people: Vec::new(),
            new_desktop: false,
            given_up: Vec::new(),
            compared: BTreeMap::new(),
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

    /// Whether more programs seem to run than there is room for. Then [`Self::recount`]
    /// helps, since any program can report the start of others that aren't there.
    pub fn is_crowded(&self) -> bool {
        self.running.len() >= MOST_RUNNING
    }

    /// Goes on with the programs that run now, as Windows lists them. An installation whose
    /// programs aren't there any more can end then.
    pub fn recount(&mut self, running: &[(u32, u32, String)]) {
        let old = std::mem::take(&mut self.running);
        for (pid, up, image) in running.iter().take(MOST_RUNNING) {
            let session = old.get(pid).and_then(|p| p.2);
            self.running.insert(*pid, (*up, image.clone(), session));
        }
        for t in &mut self.takes {
            t.ledger.recount(running);
        }
    }

    /// Which Windows session each program belongs to, as Windows itself says.
    pub fn sessions(&mut self, all: &[(u32, u32)]) {
        for (pid, session) in all {
            if let Some(p) = self.running.get_mut(pid) {
                p.2 = Some(*session);
            }
        }
    }

    /// Whether a desktop has started of which Windows hasn't said yet where it is.
    pub fn wants_sessions(&mut self) -> bool {
        std::mem::take(&mut self.new_desktop)
    }

    /// Someone's own desktop, which Windows says is in this session, started a program.
    fn sits_at(&mut self, session: u32, person: &str) {
        // Services run there, and nobody sits at it.
        if session == 0 {
            return;
        }
        self.people.retain(|p| p.0 != session);
        if self.people.len() >= MOST_PEOPLE {
            self.people.remove(0);
        }
        self.people.push((session, person.to_string()));
    }

    fn person_at(&self, session: Option<u32>) -> Option<String> {
        let all = self.people.iter();
        let one = all.rev().find(|p| Some(p.0) == session);
        one.map(|p| p.1.clone())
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
                let at = starter.and_then(|s| s.2);
                by = starter.map(|s| s.1.clone()).unwrap_or_default();
                // Explorer runs as the person at the screen, whoever else is at work there.
                let desktop = is_desktop(&by) && e.by_starter;
                if let (true, Some(s), Some(p)) = (desktop, e.session, &e.person) {
                    // Any program can say so, and name another session than its own.
                    if is_person(p) && at == Some(s) {
                        self.sits_at(s, p);
                    }
                }
                let fits = self.running.len() < MOST_RUNNING || self.running.contains_key(&e.pid);
                // Without a name that fits, only that it runs is known.
                let name = Some(image).filter(|i| i.len() <= MAX_NAME);
                // Which session it is in isn't taken from the report: see `sessions`.
                let program = (*parent, name.cloned().unwrap_or_default(), None);
                self.new_desktop |= is_desktop(image);
                if fits {
                    self.running.insert(e.pid, program);
                }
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
        let people = &self.people;
        let nobody_else = |p: &str| people.iter().all(|(_, q)| q.eq_ignore_ascii_case(p));
        for t in &mut self.takes {
            if !t.accepts(&e, nobody_else) {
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
        if let Some(image) = image_of(&e).filter(|i| i.len() <= MAX_NAME) {
            self.started(&e, image, up, &by);
        }
    }

    /// Decides whether a program that has just started begins an installation.
    fn started(&mut self, e: &Event, image: &str, up: u32, by: &str) {
        if !self.own.is_empty() && is_within(image, &self.own) {
            return;
        }
        let person = e
            .person
            .clone()
            .filter(|p| is_person(p))
            .or_else(|| self.person_at(e.session));
        if self.takes.len() >= MOST && self.to_give_up(&person).is_none() {
            return;
        }
        if let Some(sign) = sign::of(image, by, &self.windows) {
            if !self.takes.is_empty() {
                // Whoever reports a start can't say that it was someone else.
                let count = self.compared.entry(e.person.clone()).or_default();
                *count += 1;
                if *count > MOST_COMPARED {
                    return;
                }
            }
            let from_service = file_name(by).eq_ignore_ascii_case("services.exe");
            let known = |t: &Take| {
                t.kind == Kind::Setup
                    && (from_service
                        // Quick to tell, for a setup that starts hundreds of parts.
                        || t.descends(e.pid)
                        // Another person's program can only be a part of it when it started it.
                        || (t.person.is_none() || person.is_none() || t.person == person)
                            && t.ledger
                            .find(e.pid)
                            .is_some_and(|i| t.crew(&self.windows).ours.contains(&i)))
            };
            if !self.takes.iter().any(known) {
                self.begin(e, Kind::Setup, sign, person, Vec::new());
            }
            return;
        }
        let first = |u: &Unopened| {
            // Another app can be in a folder that this setup was the first to make.
            u.programs.contains(&normalize(image))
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
        if self.takes.len() >= MOST {
            let Some(i) = self.to_give_up(&person) else {
                return;
            };
            self.given_up.push(self.takes.remove(i).id);
        }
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

    /// The installation that goes when there is no room for one of `person`: nobody can keep
    /// all places for themselves. The latest one of whoever has the most, unless its app is
    /// installed already.
    fn to_give_up(&self, person: &Option<String>) -> Option<usize> {
        let count = |who: &Option<String>| self.takes.iter().filter(|t| t.person == *who).count();
        let mine = count(person);
        let all = self.takes.iter().enumerate();
        all.filter(|(_, t)| t.installed.is_none() && count(&t.person) > mine + 1)
            .max_by_key(|(i, t)| (count(&t.person), *i))
            .map(|(i, _)| i)
    }

    /// Looks at every installation. Call it about once a second.
    pub fn tick(&mut self, now: Now) -> Vec<Do> {
        self.now = now;
        self.compared.clear();
        let mut out: Vec<Do> = self.given_up.drain(..).map(Do::Drop).collect();
        for mut t in std::mem::take(&mut self.takes) {
            if t.person.is_none() {
                t.person = self.person_at(t.session);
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
        let programs = t.programs(&view.crew);
        if t.kind == Kind::Setup && new && !view.opened && !programs.is_empty() {
            self.unopened.push(Unopened {
                programs,
                person: t.person.clone(),
                entries: view.entries.clone(),
                since: now,
            });
            while self.unopened.len() > MOST_UNOPENED {
                // The oldest of whoever has the most: nobody can push out what others have.
                let count = |u: &Unopened| {
                    let same = self.unopened.iter().filter(|v| v.person == u.person);
                    same.count()
                };
                let all = self.unopened.iter().enumerate();
                let first = all.max_by_key(|(i, u)| (count(u), std::cmp::Reverse(*i)));
                let Some(i) = first.map(|(i, _)| i) else {
                    break;
                };
                self.unopened.remove(i);
            }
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

fn image_of(e: &Event) -> Option<&String> {
    match &e.change {
        Change::Started { image, .. } => Some(image),
        _ => None,
    }
}

enum Verdict {
    GoesOn,
    /// Nothing was installed.
    Nothing,
    Ended,
}

fn is_desktop(image: &str) -> bool {
    file_name(image).eq_ignore_ascii_case("explorer.exe")
}
