//! One quarantine folder and everything done with it.

mod found;
mod records;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::SystemTime;

use residue_core::channel::{self, Channel};
use residue_core::paths::is_within;
use residue_core::Target;
use sha2::{Digest, Sha256};

pub use self::records::unread;
use self::records::SAVED;
use crate::manifest::*;
use crate::ops::{OpError, Ops, Seal, Starts};

/// The most items that share one record.
const TOGETHER: usize = 32;
/// How long the time is that a removal's name begins with.
const STAMP: usize = 15;

/// Points in a removal where a crash leaves a different state behind. Tests stop
/// at each of them; the app passes a no-op.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    BatchWritten,
    /// `saved.json` is written; the item is still marked pending.
    SavedWritten,
    /// The item is marked moving; it has not been touched.
    RecordWritten,
    /// The item is gone from its place; the record still says moving.
    Taken,
    /// The item is moved. The record says so with the next one that is written.
    ItemDone,
    /// The item is marked restoring; it is not back yet.
    RestoreWritten,
    /// The item is back; the record still says restoring.
    PutBack,
    /// The record says restored.
    RestoreDone,
}

/// How the caller follows and steers a removal.
pub struct Hooks<'a> {
    /// The last check, right before an item is saved and moved.
    pub verify: &'a dyn Fn(&Picked) -> Result<(), OpError>,
    /// Called whenever an item changes state.
    pub progress: &'a dyn Fn(&Manifest),
    /// Asked between items: why to stop now. The rest then stays where it is.
    pub stop: &'a dyn Fn() -> Option<Ended>,
    pub step: &'a dyn Fn(Step),
}

impl Hooks<'_> {
    /// Checks nothing, never stops and tells nobody.
    pub fn none() -> Hooks<'static> {
        Hooks {
            verify: &|_| Ok(()),
            progress: &|_| {},
            stop: &|| None,
            step: &|_| {},
        }
    }
}

/// One entry of the quarantine list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Listed {
    Batch(Manifest),
    /// The record can't be read or trusted. Nothing is done with it by itself.
    Damaged {
        batch: String,
        folder: PathBuf,
        why: String,
        fault: Fault,
    },
}

/// Does something that writes, with the rights that are meant for it.
pub type Write<'a> = &'a dyn Fn(&mut dyn FnMut() -> io::Result<()>) -> io::Result<()>;

/// What is wrong with a record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// It is gone, damaged or was changed: Residue can't restore from it any more.
    Lost,
    /// A newer Residue made it. Nothing is wrong with it.
    Newer,
    /// Windows doesn't let Residue read it now. Nothing has to be wrong with it.
    Unread,
}

pub struct Store<'a> {
    pub root: PathBuf,
    pub scope: Scope,
    pub ops: &'a dyn Ops,
    pub seal: &'a dyn Seal,
    /// What may be touched at all; asked before a removal and before a restore.
    pub guard: &'a dyn Fn(&Target) -> Result<(), OpError>,
}

/// What was written down of an item before it goes.
struct Ready {
    saved: Saved,
    sha256: String,
    open: Vec<String>,
    homes: Vec<Home>,
}

impl Store<'_> {
    fn dir(&self, batch: &str) -> PathBuf {
        self.root.join(batch)
    }

    fn slot(&self, batch: &str, n: u32) -> PathBuf {
        self.dir(batch).join("items").join(n.to_string())
    }

    /// Removes the picked items, one after another. An item that can't be removed
    /// is skipped with a reason. When the record can't be written any more, it stops:
    /// `ended` says why, and the states say what really happened. An error means that
    /// nothing was touched.
    pub fn remove(
        &self,
        group: &str,
        picked: &[Picked],
        hooks: &Hooks,
    ) -> Result<Manifest, OpError> {
        self.remove_with(group, None, picked, hooks)
    }

    /// The same for the second half of a removal, of which `partner` is the first.
    pub fn remove_with(
        &self,
        group: &str,
        partner: Option<&str>,
        picked: &[Picked],
        hooks: &Hooks,
    ) -> Result<Manifest, OpError> {
        let now = SystemTime::now();
        fs::create_dir_all(&self.root).map_err(io_err)?;
        self.keep_spare()?;
        let batch = self.new_batch(now)?;
        let mut m = Manifest {
            manifest_version: MANIFEST_VERSION,
            batch: batch.clone(),
            group: group.to_string(),
            partner: partner.map(Into::into),
            tool_version: channel::version(),
            channel: Channel::current(),
            scope: self.scope,
            created_at: residue_core::time::rfc3339(now),
            ended: None,
            wanted: Vec::new(),
            items: picked
                .iter()
                .enumerate()
                .map(|(i, p)| Item {
                    n: i as u32 + 1,
                    state: State::Pending,
                    target: p.target.clone(),
                    app: p.app.clone(),
                    class: p.class,
                    size_bytes: p.size_bytes,
                    saved_sha256: None,
                    open_to_others: None,
                    open_programs: Vec::new(),
                    homes: Vec::new(),
                    note: None,
                })
                .collect(),
        };
        if let Err(e) = self.save(&m) {
            let _ = self.drop_batch(&batch);
            return Err(e);
        }
        (hooks.step)(Step::BatchWritten);
        let mut next = 0;
        while next < picked.len() && m.ended.is_none() {
            let n = together(picked[next..].iter().map(|p| &p.target));
            m.ended = self.remove_some(&mut m, next, &picked[next..next + n], hooks);
            next += n;
        }
        self.ops.done();
        if m.ended.is_some() {
            for item in m.items.iter_mut().filter(|i| i.state == State::Pending) {
                item.state = State::Skipped;
                item.note = Some("Stopped before this item.".into());
            }
        }
        // Without these, the next start looks at the machine to see what happened.
        if m.held().next().is_none() {
            let _ = self.save(&m).and_then(|()| self.drop_batch(&batch));
        } else if let Err(e) = self.save(&m) {
            m.ended.get_or_insert(ended_by(e));
        }
        (hooks.progress)(&m);
        Ok(m)
    }

    /// Moves the items from `first` on that go [`together`]: their copies are written, then
    /// one record says "moving" for all of them, and then they go one after another. What
    /// became of them is written down with the next record. When that never comes, the
    /// machine itself tells, see [`Store::settled`]. The answer is why nothing more should
    /// be moved, if so.
    fn remove_some(
        &self,
        m: &mut Manifest,
        first: usize,
        picked: &[Picked],
        hooks: &Hooks,
    ) -> Option<Ended> {
        let mut ready = Vec::new();
        let mut end = None;
        for (i, p) in (first..).zip(picked) {
            end = (hooks.stop)();
            if end.is_some() {
                break;
            }
            match self.prepare(m, i, p, hooks) {
                Ok(Ready {
                    saved,
                    sha256,
                    open,
                    homes,
                }) => {
                    (hooks.step)(Step::SavedWritten);
                    m.items[i].homes = homes;
                    m.items[i].saved_sha256 = Some(sha256);
                    m.items[i].open_to_others = Some(!open.is_empty());
                    m.items[i].open_programs = open;
                    ready.push((i, p, saved));
                }
                Err(e) => {
                    skip(&mut m.items[i], &e);
                    if e == OpError::Full {
                        end = Some(Ended::Full);
                        break;
                    }
                }
            }
        }
        if ready.is_empty() {
            (hooks.progress)(m);
            return end;
        }
        let mut record = m.clone();
        for (i, ..) in &ready {
            record.items[*i].state = State::Moving;
        }
        if let Err(e) = self.save(&record) {
            for (i, ..) in &ready {
                skip(&mut m.items[*i], &e);
            }
            return Some(ended_by(e));
        }
        for (i, p, saved) in &ready {
            m.items[*i].state = State::Moving;
            (hooks.progress)(m);
            (hooks.step)(Step::RecordWritten);
            self.take(m, *i, p, saved, hooks);
            (hooks.progress)(m);
            (hooks.step)(Step::ItemDone);
        }
        // They took the last bit of space that was kept for the record.
        end.or_else(|| (!self.has_spare()).then_some(Ended::Full))
    }

    /// Checks an item for the last time and writes its copy to disk. If that fails
    /// nothing was touched. Also tells whether others decide what it starts.
    fn prepare(&self, m: &Manifest, i: usize, p: &Picked, hooks: &Hooks) -> Result<Ready, OpError> {
        let slot = self.slot(&m.batch, m.items[i].n);
        (self.guard)(&p.target)?;
        (hooks.verify)(p)?;
        if let (Scope::Machine, Target::Folder { path }) = (self.scope, &p.target) {
            self.ops.still_needed(path)?;
        }
        let saved = self.ops.capture(&p.target)?;
        let mut open = self.starts(&saved, place_of(&p.target));
        if let (Scope::Machine, Target::Folder { path }) = (self.scope, &p.target) {
            let now = self.ops.others_decide(path);
            if now != Starts::Safely {
                open.push((path.clone(), now));
            }
        }
        // Taken for open, it could come back later with another program in its place.
        if open.iter().any(|(_, s)| *s == Starts::Unknown) {
            return Err(cant_tell());
        }
        let open = open.into_iter().map(|(p, _)| p.to_lowercase()).collect();
        let homes = self.homes(&p.target, &saved).map_err(|_| cant_tell())?;
        fs::create_dir_all(&slot).map_err(io_err)?;
        let text = serde_json::to_vec_pretty(&saved).map_err(|e| OpError::Io(e.to_string()))?;
        // What can't be read back can't be put back.
        if serde_json::from_slice::<Saved>(&text).ok().as_ref() != Some(&saved) {
            return Err(OpError::Refused(
                "It can't be saved in a way that brings it back.".into(),
            ));
        }
        self.write(&slot.join(SAVED), &text)?;
        self.write_rescue(&slot, &p.target, &saved)?;
        Ok(Ready {
            saved,
            sha256: digest(&text),
            open,
            homes: homes.into_iter().map(|(_, h)| h).collect(),
        })
    }

    /// What has the names on the way to what an item starts, or to a folder, that others could
    /// have taken.
    fn homes(&self, target: &Target, saved: &Saved) -> Result<Vec<(String, Home)>, OpError> {
        match target {
            Target::Folder { path } if self.scope == Scope::Machine => {
                let home = self.ops.home_of(path)?;
                Ok(home.map(|h| (path.clone(), h)).into_iter().collect())
            }
            Target::Folder { .. } => Ok(Vec::new()),
            t => {
                let own = self.scope == Scope::User;
                self.ops.homes(saved, place_of(t), own)
            }
        }
    }

    fn take(&self, m: &mut Manifest, i: usize, p: &Picked, saved: &Saved, hooks: &Hooks) {
        let slot = self.slot(&m.batch, m.items[i].n);
        match self.ops.take(&p.target, saved, &slot) {
            Ok(()) => {
                (hooks.step)(Step::Taken);
                m.items[i].state = State::Moved;
            }
            Err(e) => {
                // An operation that failed halfway shows up here as "partly gone".
                // One that can't be read now is as it was, for example a service that was
                // started just before.
                m.items[i].state = self
                    .state_after(m, &m.items[i], State::Skipped)
                    .unwrap_or(State::Moved);
                if m.items[i].state.held() {
                    m.items[i].note = Some(e.to_string());
                } else {
                    skip(&mut m.items[i], &e);
                }
            }
        }
    }

    /// Puts items back: all that are held, or only `which`. Never overwrites.
    /// Returns the record afterwards and what could not be restored. When it stops
    /// early, `ended` says why and `wanted` which items were still to come.
    pub fn restore(
        &self,
        batch: &str,
        which: Option<&[u32]>,
        hooks: &Hooks,
    ) -> Result<(Manifest, Vec<(u32, OpError)>), OpError> {
        self.restore_beside(batch, which, &|| Ok(Vec::new()), hooks)
    }

    /// The same, where `beside` says which folders another store keeps, as
    /// [`Store::free_names`] does.
    pub fn restore_beside(
        &self,
        batch: &str,
        which: Option<&[u32]>,
        beside: &dyn Fn() -> Result<Vec<String>, OpError>,
        hooks: &Hooks,
    ) -> Result<(Manifest, Vec<(u32, OpError)>), OpError> {
        let mut m = self.load(batch)?;
        if m.interrupted() || m.items.iter().any(|i| self.is_unexplained(&m, i)) {
            m = self.settle(batch)?;
        }
        m.manifest_version = MANIFEST_VERSION;
        m.ended = None;
        m.wanted = m
            .held()
            .map(|i| i.n)
            .filter(|n| which.is_none_or(|w| w.contains(n)))
            .collect();
        let mut problems = Vec::new();
        let elsewhere = self.free_names(Some(batch), batch).and_then(|mut all| {
            all.extend(beside()?);
            Ok(all)
        });
        // Last in, first out: a folder comes back before the entries that point to it
        // only if it was removed after them, so go in reverse order of removal.
        let mut order: Vec<usize> = (0..m.items.len())
            .rev()
            .filter(|i| m.wanted.contains(&m.items[*i].n))
            .collect();
        // The folders whose names are free first: a link in another one can lead there.
        if self.scope == Scope::Machine {
            order.sort_by_key(|i| match &m.items[*i].target {
                Target::Folder { path } => self.ops.others_take(path) == Starts::Safely,
                _ => true,
            });
        }
        let mut next = 0;
        while next < order.len() {
            m.ended = (hooks.stop)();
            if m.ended.is_some() {
                let _ = self.save(&m);
                break;
            }
            let n = together(order[next..].iter().map(|i| &m.items[*i].target));
            let few = &order[next..next + n];
            next += n;
            let (failed, end) = self.restore_some(&mut m, few, &elsewhere, hooks);
            for (i, e) in failed {
                m.items[i].note = Some(e.to_string());
                problems.push((m.items[i].n, e));
            }
            if end.is_some() {
                m.ended = end;
                break;
            }
            let done: Vec<u32> = few.iter().map(|i| m.items[*i].n).collect();
            m.wanted.retain(|w| !done.contains(w));
            if let Err(e) = self.save(&m) {
                m.ended = Some(ended_by(e));
                break;
            }
            (hooks.progress)(&m);
            for _ in few {
                (hooks.step)(Step::RestoreDone);
            }
        }
        problems.reverse();
        if m.ended.is_none() && !m.wanted.is_empty() {
            // It got to the end. What didn't come back is told by its note.
            m.wanted.clear();
            let _ = self.save(&m);
        }
        let lost = |i: &Item| self.is_unexplained(&m, i);
        if m.held().next().is_none() && m.ended.is_none() && !m.items.iter().any(lost) {
            // Everything is back. What can't be deleted now goes with the next tidy.
            let _ = self.drop_batch(batch);
        }
        Ok((m, problems))
    }

    /// Puts items back that go [`together`]. Returns which could not be restored, and why
    /// nothing more should be tried, if so.
    fn restore_some(
        &self,
        m: &mut Manifest,
        few: &[usize],
        elsewhere: &Result<Vec<String>, OpError>,
        hooks: &Hooks,
    ) -> (Vec<(usize, OpError)>, Option<Ended>) {
        let mut failed = Vec::new();
        let mut ready = Vec::new();
        for &i in few {
            let item = m.items[i].clone();
            let saved = (self.guard)(&item.target).and_then(|()| self.read_saved(m, &item));
            match saved {
                Ok(saved) => ready.push((i, item, saved)),
                Err(e) => failed.push((i, e)),
            }
        }
        if ready.is_empty() {
            return (failed, None);
        }
        // First the record, so that a restore that is cut off can be finished.
        let mut record = m.clone();
        for (i, ..) in &ready {
            record.items[*i].state = State::Restoring;
        }
        if let Err(e) = self.save(&record) {
            failed.extend(ready.iter().map(|(i, ..)| (*i, e.clone())));
            return (failed, Some(ended_by(e)));
        }
        let mut back = Vec::new();
        for (i, item, saved) in &ready {
            m.items[*i].state = State::Restoring;
            (hooks.progress)(m);
            (hooks.step)(Step::RestoreWritten);
            back.push(self.put_back(m, item, saved, elsewhere));
            (hooks.step)(Step::PutBack);
        }
        // And the items to disk, before their copies go.
        let mut flushed: Vec<(String, Result<(), OpError>)> = Vec::new();
        for ((i, item, saved), back) in ready.iter().zip(back) {
            let result = back.and_then(|made| {
                let place = place_on_disk(&item.target);
                let done = flushed.iter().find(|(p, _)| *p == place);
                let r = match done {
                    Some((_, r)) => r.clone(),
                    None => {
                        let r = self.ops.flush(&item.target);
                        flushed.push((place, r.clone()));
                        r
                    }
                };
                r.map(|()| made)
            });
            match &result {
                Ok(made) => {
                    m.items[*i].state = State::Restored;
                    m.items[*i].note = None;
                    // Only what this made itself. Anyone can have put something there meanwhile.
                    if let (Target::Folder { path }, false) = (&item.target, made.is_empty()) {
                        let home = self.ops.home_of(path).ok().flatten();
                        let homes = &mut m.items[*i].homes;
                        let is_new = |h: &Home| made.contains(&h.id) && !homes.contains(h);
                        homes.extend(home.filter(is_new));
                    }
                }
                // Something else is in its place, or it is half back.
                Err(OpError::Exists) => m.items[*i].state = item.state,
                Err(_) => m.items[*i].state = self.half_back(item, saved),
            }
            if let Err(e) = result {
                failed.push((*i, e));
            }
        }
        (failed, None)
    }

    fn put_back(
        &self,
        m: &Manifest,
        item: &Item,
        saved: &Saved,
        elsewhere: &Result<Vec<String>, OpError>,
    ) -> Result<Vec<String>, OpError> {
        let slot = self.slot(&m.batch, item.n);
        let fill = item.state == State::Partial;
        self.starts_as_before(&slot, m, item, saved)?;
        self.folders_are_back(m, item)?;
        let kept = place_of(&item.target).and_then(Path::file_name);
        let kept = kept.map(|n| slot.join(n));
        if let Target::Folder { path } = &item.target {
            // It starts nothing, and it may be the one that others wait for. But a link in it can
            // lead what does to a folder whose name is free.
            let own = self.not_back(m).filter(|(i, _)| i.n != item.n);
            let own: Vec<String> = own.map(|(i, _)| i.target.display()).collect();
            let free = elsewhere
                .as_ref()
                .map(|all| [all.as_slice(), &own].concat());
            if free.as_ref().is_ok_and(Vec::is_empty) {
                return self.fill_in(item, saved, &slot, fill);
            }
            let kept = kept.as_deref().ok_or(OpError::Missing)?;
            let links = match self.ops.links_in(kept, path) {
                // It is back already.
                Err(OpError::Missing) => Vec::new(),
                r => r?,
            };
            let free = match free {
                Err(e) if !links.is_empty() => return Err(e.clone()),
                free => free.unwrap_or_default(),
            };
            let is_free = |l: &String| free.iter().any(|f| is_within(l, f) || is_within(f, l));
            if links.iter().any(is_free) {
                return Err(not_back_yet());
            }
        } else {
            let elsewhere = elsewhere.as_ref().map_err(Clone::clone)?;
            // Those of the same removal: anything but a key waits for them anyway.
            let own = self.not_back(m).map(|(i, _)| i.target.display());
            for folder in elsewhere.iter().cloned().chain(own) {
                if self.ops.names(saved, kept.as_deref(), &folder)? {
                    return Err(not_back_yet());
                }
            }
        }
        self.fill_in(item, saved, &slot, fill)
    }

    fn fill_in(
        &self,
        item: &Item,
        saved: &Saved,
        slot: &Path,
        fill: bool,
    ) -> Result<Vec<String>, OpError> {
        match self.ops.put_back(&item.target, saved, slot, fill) {
            // A crash after an earlier restore, before it was written down.
            Err(OpError::Exists) if self.already_back(slot, item, saved) => Ok(Vec::new()),
            // It was cut off, and Windows didn't say what was there then.
            Err(OpError::Exists) if self.is_half_there(item, saved) => {
                self.ops.put_back(&item.target, saved, slot, true)
            }
            r => r,
        }
    }

    /// What an item starts and others could put in place: others than administrators, and
    /// than the person themself for an item of their own.
    fn starts(&self, saved: &Saved, file: Option<&Path>) -> Vec<(String, Starts)> {
        self.ops.starts(saved, file, self.scope == Scope::User)
    }

    /// Refuses to bring back what starts a program with the rights of Windows or of someone
    /// else, when another program could be in that place by now: while the app's folder was
    /// here, its name was free. What was like that before may come back as it was.
    fn starts_as_before(
        &self,
        slot: &Path,
        m: &Manifest,
        item: &Item,
        saved: &Saved,
    ) -> Result<(), OpError> {
        let kept = place_of(&item.target).and_then(Path::file_name);
        let kept = kept.map(|n| slot.join(n));
        let mut now = self.starts(saved, kept.as_deref());
        now.retain(|(program, now)| match item.open_to_others {
            // A record from before their names were written down.
            Some(true) if item.open_programs.is_empty() => false,
            Some(_) => !item.open_programs.contains(&program.to_lowercase()),
            // And one from before any of this was.
            None => *now != Starts::NothingYet,
        });
        if now.iter().any(|(_, s)| *s == Starts::Unknown) {
            return Err(cant_tell());
        }
        if !now.is_empty() {
            return Err(not_its_program());
        }
        if matches!(item.target, Target::Folder { .. }) {
            return Ok(());
        }
        // One that nobody can change now can still be another one, that someone put there.
        let own = self.scope == Scope::User;
        let homes = self.ops.homes(saved, kept.as_deref(), own);
        let is_new = |(program, home): &(String, Home)| {
            let was_open = item.open_programs.contains(&program.to_lowercase())
                || item.open_to_others == Some(true) && item.open_programs.is_empty();
            !was_open && !m.items.iter().any(|i| i.homes.contains(home))
        };
        match homes.map_err(|_| cant_tell())?.iter().any(is_new) {
            true => Err(not_its_program()),
            false => Ok(()),
        }
    }

    /// The folders for everyone that removals keep, all but this one, or that were deleted for
    /// good since the removal `since`, and whose names anyone can take. An error when that can't
    /// be told: any program can hold a record open for as long as it likes.
    pub fn free_names(&self, but: Option<&str>, since: &str) -> Result<Vec<String>, OpError> {
        if self.scope != Scope::Machine {
            return Ok(Vec::new());
        }
        // A removal begins with its time. A later one knows what was there by itself.
        let since = since.get(..STAMP).unwrap_or_default();
        let lost = self.seal.lost().map_err(|_| cant_tell())?;
        let lost = lost.into_iter().filter(|(_, when)| when.as_str() >= since);
        let lost = lost.map(|(folder, _)| folder);
        let mut out: Vec<String> = lost
            .filter(|p| self.ops.others_take(p) != Starts::Safely)
            .collect();
        for l in self.list().map_err(|_| cant_tell())? {
            let m = match l {
                Listed::Batch(m) => m,
                Listed::Damaged { batch, .. } if but == Some(&*batch) => continue,
                // Nobody can say any more what it held, and no other program can do that.
                Listed::Damaged {
                    fault: Fault::Lost, ..
                } => continue,
                Listed::Damaged { .. } => return Err(cant_tell()),
            };
            if but == Some(&*m.batch) {
                continue;
            }
            for i in m.held() {
                if let Target::Folder { path } = &i.target {
                    if self.ops.others_take(path) != Starts::Safely {
                        out.push(path.clone());
                    }
                }
            }
        }
        Ok(out)
    }

    /// The folders of a removal that aren't back as they were, and who decides about their
    /// names. One that is back can be in a folder that someone else has made meanwhile.
    fn not_back<'m>(&'m self, m: &'m Manifest) -> impl Iterator<Item = (&'m Item, Starts)> {
        let folders = m.items.iter().filter_map(|i| match &i.target {
            Target::Folder { path } if self.scope == Scope::Machine => Some((i, path)),
            _ => None,
        });
        folders.filter_map(|(i, path)| {
            let was_open = i.open_programs.contains(&path.to_lowercase());
            if !(i.state.held() || i.state == State::Restored && !was_open) {
                return None;
            }
            let who = match i.state.held() {
                // Whatever has its name now, it isn't this one.
                true => self.ops.others_take(path),
                false => match self.is_own_home(m, path) {
                    Ok(true) => self.ops.others_decide(path),
                    Ok(false) => Starts::SomethingOpen,
                    Err(_) => Starts::Unknown,
                },
            };
            (who != Starts::Safely).then_some((i, who))
        })
    }

    /// Whether what has the name on the way to a folder that others could have taken is what had
    /// it before, or was made by this restore.
    fn is_own_home(&self, m: &Manifest, path: &str) -> Result<bool, OpError> {
        let now = self.ops.home_of(path)?;
        Ok(now.is_none_or(|h| m.items.iter().any(|i| i.homes.contains(&h))))
    }

    /// What starts for everyone waits for the app's folders from the same removal. It can
    /// find one of them in ways that nobody sees from here, for example by a name that is
    /// built into the program.
    fn folders_are_back(&self, m: &Manifest, item: &Item) -> Result<(), OpError> {
        let starts = !matches!(item.target, Target::Folder { .. } | Target::RegKey { .. });
        if self.scope != Scope::Machine || !starts {
            return Ok(());
        }
        match self.not_back(m).next() {
            None => Ok(()),
            Some((_, Starts::Unknown)) => Err(cant_tell()),
            Some((i, _)) if i.state == State::Restored => Err(OpError::Refused("Others can change one of the app's folders by now, so they could decide what this starts. It stays in Quarantine.".into())),
            Some(_) => Err(not_back_yet()),
        }
    }

    /// Whether a key has only what was removed, so that the rest can be added to it.
    fn is_half_there(&self, item: &Item, saved: &Saved) -> bool {
        let Saved::RegKey { key } = saved else {
            return false;
        };
        let now = self.ops.capture(&item.target);
        matches!(now, Ok(Saved::RegKey { key: now }) if key.covers(&now))
    }

    fn already_back(&self, slot: &Path, item: &Item, saved: &Saved) -> bool {
        match saved {
            Saved::Path { name } => match fs::read_dir(slot.join(name)) {
                // An empty folder is back as soon as a folder is there again,
                // for example because something in it was restored first.
                Ok(mut kept) => {
                    kept.next().is_none()
                        && self.ops.capture(&item.target).is_ok()
                        && self.is_not_someones(item)
                }
                Err(_) => is_gone(&slot.join(name)),
            },
            Saved::RegKey { key } => matches!(
                self.ops.capture(&item.target),
                Ok(Saved::RegKey { key: now }) if now.same_content(key) && key.is_open_in(&now)
            ),
            other => self
                .ops
                .capture(&item.target)
                .is_ok_and(|now| now == *other),
        }
    }

    /// Whether a folder for everyone is as closed to others as the one that was removed. Any
    /// app can make one with a name that is free.
    fn is_not_someones(&self, item: &Item) -> bool {
        let Target::Folder { path } = &item.target else {
            return true;
        };
        self.scope != Scope::Machine
            || item.open_programs.contains(&path.to_lowercase())
            || self.ops.others_decide(path) == Starts::Safely
    }

    /// Deletes a removal's items permanently. The record is changed first, so a
    /// half deleted removal can never be offered for restore.
    pub fn delete(&self, batch: &str) -> Result<(), OpError> {
        let mut m = self.load(batch)?;
        // What another removal brings back later can still start something in a folder that
        // is gone then, and whose name is free.
        let folders = m.held().filter_map(|i| match &i.target {
            Target::Folder { path } if self.scope == Scope::Machine => Some(path),
            _ => None,
        });
        let when = residue_core::time::file_stamp(SystemTime::now());
        let folders = folders.filter(|p| self.ops.others_take(p) != Starts::Safely);
        let folders: Vec<String> = folders.cloned().collect();
        for path in &folders {
            self.seal.lose(path, &when)?;
        }
        for item in &mut m.items {
            if item.state.held() || item.state == State::Pending {
                item.state = State::Deleted;
            }
        }
        m.ended = None;
        m.wanted.clear();
        if let Err(e) = self.save(&m) {
            // It can still be restored, unless the new record is there after all.
            if self.load(batch).is_ok_and(|m| m.held().next().is_some()) {
                folders.iter().for_each(|f| self.seal.find(f));
            }
            return Err(e);
        }
        self.drop_batch(batch)
    }

    /// Also when that can't be told.
    fn has_items(&self, batch: &str) -> bool {
        match fs::read_dir(self.dir(batch).join("items")) {
            Ok(mut inside) => inside.next().is_some(),
            // Without an administrator's rights it can't be looked at.
            Err(e) => e.kind() != io::ErrorKind::NotFound,
        }
    }

    /// Copies what is kept of a removal to a folder of the person's choice: the files and
    /// folders among these `items`, or everything there is for a removal whose record
    /// can't be used; then every item gets a folder with its number. Links are not
    /// followed. Everything in `to` is made through `write`, which can take other rights for
    /// it than those that read the quarantine. Returns how many files were copied, and what
    /// could not be.
    pub fn copy_out(
        &self,
        batch: &str,
        items: Option<&[u32]>,
        to: &Path,
        write: Write,
    ) -> Result<(u64, Vec<PathBuf>), OpError> {
        if !valid_batch(batch) {
            return Err(OpError::Refused("Not a quarantine entry.".into()));
        }
        let all = self.dir(batch).join("items");
        let mut from = vec![(all.clone(), PathBuf::new())];
        if let Some(items) = items {
            let m = self.load(batch)?;
            from.clear();
            for i in m.held().filter(|i| items.contains(&i.n)) {
                if let Saved::Path { name } = self.read_saved(&m, i)? {
                    let slot = all.join(i.n.to_string()).join(&name);
                    // Windows takes two names for the same that differ only in their case.
                    let same =
                        |to: &Path| to.to_string_lossy().to_lowercase() == name.to_lowercase();
                    let taken = from.iter().any(|(_, to)| same(to));
                    let to = if taken {
                        format!("{name} ({})", i.n)
                    } else {
                        name
                    };
                    from.push((slot, to.into()));
                }
            }
        }
        // Others can have a right to change the folder. Everything goes into the one that is open,
        // and what was made stays open until all that belongs in it is there.
        let make = |folder: &fs::File, path: &Path, is_file: bool| {
            let mut made = Err(OpError::Missing);
            write(&mut || {
                made = self.ops.new_in(folder, path, is_file);
                Ok(())
            })
            .map_err(io_err)?;
            made
        };
        let mut chosen = Err(OpError::Missing);
        write(&mut || {
            chosen = self.ops.open_chosen(to);
            Ok(())
        })
        .map_err(io_err)?;
        let chosen = chosen?;
        // A new folder: nothing that is there already is written over.
        let mut out = to.join(format!("Residue {batch}"));
        let mut tries = 1;
        let top = loop {
            match make(&chosen, &out, false) {
                Err(OpError::Exists) if tries < 99 => {
                    tries += 1;
                    out = to.join(format!("Residue {batch} ({tries})"));
                }
                made => break Rc::new(made?),
            }
        };
        let (mut files, mut left) = (0, Vec::new());
        // The last one first.
        let mut todo: Vec<(PathBuf, Rc<fs::File>, PathBuf)> = from
            .into_iter()
            .map(|(from, name)| (from, top.clone(), out.join(name)))
            .collect();
        while let Some((from, folder, to)) = todo.pop() {
            let kind = fs::symlink_metadata(&from).map(|m| m.file_type());
            let copied = match kind {
                Ok(t) if t.is_dir() => self.ops.open_kept(&from, true).and_then(|held| {
                    let inside = fs::read_dir(&from).map_err(io_err)?;
                    // The folder for everything is there already.
                    let made = match from == all {
                        true => folder,
                        false => Rc::new(make(&folder, &to, false)?),
                    };
                    for e in inside {
                        match e {
                            Ok(e) => todo.push((e.path(), made.clone(), to.join(e.file_name()))),
                            Err(_) => left.push(from.clone()),
                        }
                    }
                    drop(held);
                    Ok(())
                }),
                Ok(t) if t.is_file() => self.ops.open_kept(&from, false).and_then(|mut file| {
                    let mut new = make(&folder, &to, true)?;
                    if let Err(e) = io::copy(&mut file, &mut new) {
                        // A part of it would look like the whole file.
                        self.ops.drop_new(new, &to);
                        return Err(io_err(e));
                    }
                    if let Ok(date) = file.metadata().and_then(|m| m.modified()) {
                        let _ = new.set_modified(date);
                    }
                    files += 1;
                    Ok(())
                }),
                // A link.
                Ok(_) => Err(OpError::Missing),
                Err(e) => Err(io_err(e)),
            };
            match copied {
                Ok(()) => {}
                Err(OpError::Full) => return Err(OpError::Full),
                Err(_) => left.push(from),
            }
        }
        Ok((files, left))
    }

    /// Deletes a removal whose record can't be used any more, with all it holds.
    ///
    /// The record is looked at once more: one that another program only held for a moment
    /// can still bring everything back.
    pub fn discard(&self, batch: &str) -> Result<(), OpError> {
        let again = "This removal can be restored again. Open Quarantine again to see it.";
        match self.look(batch) {
            Some(Listed::Batch(_)) => Err(OpError::Refused(again.into())),
            Some(Listed::Damaged { why, fault, .. }) if fault != Fault::Lost => {
                Err(OpError::Refused(why))
            }
            _ => self.drop_batch(batch),
        }
    }

    fn drop_batch(&self, batch: &str) -> Result<(), OpError> {
        if !valid_batch(batch) {
            return Err(OpError::Refused("Not a quarantine entry.".into()));
        }
        let dir = self.dir(batch);
        // The items first and the record last: after a crash in between, the record
        // still says there is nothing to restore, and the next list finishes this.
        let items = dir.join("items");
        if fs::symlink_metadata(&items).is_ok() {
            self.ops.delete_tree(&items)?;
        }
        self.ops.delete_tree(&dir)?;
        self.seal.forget(batch);
        Ok(())
    }
}

/// How many of the next items share one record. Writing a record all the way to the disk
/// takes longer than anything else, and an app can leave hundreds of small registry
/// entries. Whether one of those is there can always be seen on the machine itself, and it
/// only goes while it is the same as its copy. Everything else goes alone.
fn together<'a>(targets: impl Iterator<Item = &'a Target>) -> usize {
    let small = |t: &&Target| matches!(t, Target::RegKey { .. } | Target::RegValue { .. });
    targets.take(TOGETHER).take_while(small).count().max(1)
}

/// What is written to disk at once for an item: Windows keeps the registry in a few files
/// and always writes a whole one.
fn place_on_disk(t: &Target) -> String {
    match t {
        Target::RegKey { hive, key, .. } | Target::RegValue { hive, key, .. } => {
            let top: Vec<&str> = key.split('\\').take(2).collect();
            format!(r"{}\{}", hive.short(), top.join(r"\")).to_lowercase()
        }
        t => t.display(),
    }
}

/// The path of a file, folder or shortcut.
fn place_of(t: &Target) -> Option<&Path> {
    match t {
        Target::File { path } | Target::Folder { path } | Target::Shortcut { path } => {
            Some(Path::new(path))
        }
        _ => None,
    }
}

fn cant_tell() -> OpError {
    OpError::Refused("Residue can't check now who may change the program it starts. Close other apps, then try again.".into())
}

fn skip(item: &mut Item, why: &OpError) {
    item.state = State::Skipped;
    item.note = Some(why.to_string());
}

/// `20261226-194205-7f3a`, as [`Store::new_batch`] makes them. Anything else never
/// becomes part of a path.
pub fn valid_batch(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 20
        && b.iter().enumerate().all(|(i, c)| match i {
            8 | 15 => *c == b'-',
            0..=14 => c.is_ascii_digit(),
            _ => c.is_ascii_digit() || (b'a'..=b'f').contains(c),
        })
}

/// Whether nothing is there for sure.
fn is_gone(path: &Path) -> bool {
    matches!(fs::symlink_metadata(path), Err(e) if e.kind() == io::ErrorKind::NotFound)
}

fn ended_by(e: OpError) -> Ended {
    match e {
        OpError::Full => Ended::Full,
        e => Ended::Failed(e.to_string()),
    }
}

pub(crate) fn io_err(e: io::Error) -> OpError {
    match e.kind() {
        io::ErrorKind::PermissionDenied => OpError::AccessDenied,
        io::ErrorKind::NotFound => OpError::Missing,
        io::ErrorKind::AlreadyExists => OpError::Exists,
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => OpError::Full,
        _ => OpError::Io(e.to_string()),
    }
}

pub fn digest(bytes: &[u8]) -> String {
    to_hex(&Sha256::digest(bytes))
}

fn not_back_yet() -> OpError {
    OpError::Refused("One of the app's folders isn't back, and any app could make a folder with that name. Restore that folder first. If you deleted it for good, this stays in Quarantine.".into())
}

fn not_its_program() -> OpError {
    OpError::Refused("Its program isn't back in a place that only administrators can change, so another program could be started instead. Restore the app's folder first.".into())
}
