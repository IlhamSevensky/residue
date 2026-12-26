//! One quarantine folder and everything done with it.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use residue_core::channel::{self, Channel};
use residue_core::{Hive, Target};
use sha2::{Digest, Sha256};

use crate::manifest::*;
use crate::ops::{OpError, Ops, Seal};
use crate::regfile::reg_file;

const MANIFEST: &str = "manifest.json";
const SAVED: &str = "saved.json";
/// A file next to the removals that only takes up space. It is given up when the drive
/// is full, so that a record can still be written: without that, not even deleting
/// something from here would work.
const SPARE: &str = "spare";
const SPARE_BYTES: usize = 1024 * 1024;
/// How long another program, such as an antivirus, may hold a record.
const PATIENCE: Duration = Duration::from_secs(2);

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
    /// The record says moved.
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
        /// A newer Residue made it, so this one doesn't offer to delete it.
        newer: bool,
    },
}

pub struct Store<'a> {
    pub root: PathBuf,
    pub scope: Scope,
    pub ops: &'a dyn Ops,
    pub seal: &'a dyn Seal,
    /// What may be touched at all; asked before a removal and before a restore.
    pub guard: &'a dyn Fn(&Target) -> Result<(), OpError>,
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
        let now = SystemTime::now();
        fs::create_dir_all(&self.root).map_err(io_err)?;
        self.keep_spare()?;
        let batch = self.new_batch(now)?;
        let mut m = Manifest {
            manifest_version: MANIFEST_VERSION,
            batch: batch.clone(),
            group: group.to_string(),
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
                    note: None,
                })
                .collect(),
        };
        if let Err(e) = self.save(&m) {
            let _ = self.drop_batch(&batch);
            return Err(e);
        }
        (hooks.step)(Step::BatchWritten);
        for (i, p) in picked.iter().enumerate() {
            let mut end = (hooks.stop)();
            if end.is_none() {
                end = self.remove_one(&mut m, i, p, hooks);
                (hooks.progress)(&m);
                (hooks.step)(Step::ItemDone);
            }
            if end.is_some() {
                for item in m.items.iter_mut().filter(|i| i.state == State::Pending) {
                    item.state = State::Skipped;
                    item.note = Some("Stopped before this item.".into());
                }
                m.ended = end;
                break;
            }
        }
        // Without these, the next start looks at the machine to see what happened.
        if m.held().next().is_none() {
            let _ = self.save(&m).and_then(|()| self.drop_batch(&batch));
        } else {
            let _ = self.save(&m);
        }
        (hooks.progress)(&m);
        Ok(m)
    }

    /// Moves one item. The answer is why nothing more should be moved, if so.
    fn remove_one(&self, m: &mut Manifest, i: usize, p: &Picked, hooks: &Hooks) -> Option<Ended> {
        let slot = self.slot(&m.batch, m.items[i].n);
        // The undo record goes to disk first. If that fails nothing was touched.
        let prepared = (self.guard)(&p.target)
            .and_then(|()| (hooks.verify)(p))
            .and_then(|()| self.ops.capture(&p.target))
            .and_then(|saved| {
                fs::create_dir_all(&slot).map_err(io_err)?;
                let text =
                    serde_json::to_vec_pretty(&saved).map_err(|e| OpError::Io(e.to_string()))?;
                self.write(&slot.join(SAVED), &text)?;
                self.write_rescue(&slot, &p.target, &saved)?;
                Ok((saved, digest(&text)))
            });
        let (saved, sha256) = match prepared {
            Ok(p) => p,
            Err(e) => {
                skip(&mut m.items[i], &e);
                if e == OpError::Full {
                    return Some(Ended::Full);
                }
                return self.save(m).err().map(ended_by);
            }
        };
        (hooks.step)(Step::SavedWritten);
        m.items[i].saved_sha256 = Some(sha256);
        m.items[i].state = State::Moving;
        if let Err(e) = self.save(m) {
            skip(&mut m.items[i], &e);
            return Some(ended_by(e));
        }
        (hooks.progress)(m);
        (hooks.step)(Step::RecordWritten);
        match self.ops.take(&p.target, &saved, &slot) {
            Ok(()) => {
                (hooks.step)(Step::Taken);
                m.items[i].state = State::Moved;
            }
            Err(e) => {
                // An operation that failed halfway shows up here as "partly gone".
                m.items[i].state = self
                    .state_after_crash(m, &m.items[i])
                    .unwrap_or(State::Moved);
                if m.items[i].state.held() {
                    m.items[i].note = Some(e.to_string());
                } else {
                    skip(&mut m.items[i], &e);
                }
            }
        }
        if let Err(e) = self.save(m) {
            return Some(ended_by(e));
        }
        // It took the last bit of space that was kept for the record.
        (!self.has_spare()).then_some(Ended::Full)
    }

    /// Everything in this quarantine, newest first. Changes nothing: what is left of
    /// removals that are done with goes in [`Store::tidy`].
    pub fn list(&self) -> Vec<Listed> {
        let mut out: Vec<(String, Listed)> = self
            .batches()
            .into_iter()
            .filter_map(|batch| Some((batch.clone(), self.look(&batch)?)))
            .collect();
        out.sort_by(|a, b| b.0.cmp(&a.0));
        out.into_iter().map(|(_, l)| l).collect()
    }

    fn batches(&self) -> Vec<String> {
        fs::read_dir(&self.root)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|b| valid_batch(b))
            .collect()
    }

    /// One removal for the list; none when nothing of it is worth showing.
    fn look(&self, batch: &str) -> Option<Listed> {
        let damaged = |why: String, newer| Listed::Damaged {
            folder: self.dir(batch),
            batch: batch.to_string(),
            why,
            newer,
        };
        match self.load(batch) {
            Ok(m) if m.held().next().is_some() || m.interrupted() => Some(Listed::Batch(m)),
            Ok(mut m) => {
                // Said to be back or never taken, and still a file of it is here.
                let mut found = false;
                for i in 0..m.items.len() {
                    if self.is_unexplained(&m, &m.items[i]) {
                        m.items[i].state = State::Moving;
                        found = true;
                    }
                }
                if found {
                    return Some(Listed::Batch(m));
                }
                match &m.ended {
                    // Marked deleted, but some of it would not go.
                    Some(Ended::Failed(why)) if self.has_items(batch) => {
                        Some(damaged(why.clone(), false))
                    }
                    _ => None,
                }
            }
            // A start that failed before its first record.
            Err(OpError::Missing) if !self.has_items(batch) => None,
            Err(e) => Some(damaged(e.to_string(), e == newer())),
        }
    }

    /// Whether the record says that nothing is kept for an item that is in its folder.
    fn is_unexplained(&self, m: &Manifest, item: &Item) -> bool {
        let done = matches!(item.state, State::Deleted | State::Restored);
        let path = match &item.target {
            Target::File { path } | Target::Folder { path } | Target::Shortcut { path } => path,
            _ => return false,
        };
        let kept = self
            .slot(&m.batch, item.n)
            .join(residue_core::paths::file_name(path));
        !done && !item.state.held() && !is_gone(&kept)
    }

    /// Removals that were restored, deleted or never got anywhere, and of which
    /// something is left.
    pub fn left_over(&self) -> Vec<String> {
        let mut all = self.batches();
        all.retain(|b| self.look(b).is_none());
        all
    }

    /// Deletes one of [`Store::left_over`], and makes room again for the next record.
    /// It can take a while.
    pub fn tidy(&self, batch: &str) {
        if self.look(batch).is_some() {
            return;
        }
        if let Err(e) = self.drop_batch(batch) {
            // It is shown from now on, so a person can see to it.
            if let Ok(mut m) = self.load(batch) {
                m.ended = Some(Ended::Failed(format!(
                    "Some files could not be deleted. {e}"
                )));
                let _ = self.save(&m);
            }
        }
        let _ = self.keep_spare();
    }

    /// Looks at what an interrupted removal or restore left behind and writes down
    /// what really happened to each item. Moves nothing.
    pub fn settle(&self, batch: &str) -> Result<Manifest, OpError> {
        let m = self.settled(batch)?;
        self.save(&m)?;
        Ok(m)
    }

    /// The record as [`Store::settle`] would write it down. Changes nothing.
    pub fn settled(&self, batch: &str) -> Result<Manifest, OpError> {
        let mut m = self.load(batch)?;
        let untouched = || Some("Not changed: the removal was interrupted.".to_string());
        for i in 0..m.items.len() {
            match m.items[i].state {
                State::Pending => {
                    // The record can be older than what happened, after a power cut.
                    m.items[i].state = self.pending_after_crash(&mut m, i)?;
                    if m.items[i].state == State::Skipped {
                        m.items[i].note = untouched();
                    }
                }
                State::Moving => {
                    m.items[i].state = self.state_after_crash(&m, &m.items[i])?;
                    if m.items[i].state == State::Skipped {
                        m.items[i].note = untouched();
                    }
                }
                State::Restoring => {
                    m.items[i].state = self.restoring_after_crash(&m, &m.items[i])?;
                }
                State::Skipped if self.is_unexplained(&m, &m.items[i]) => {
                    m.items[i].state = State::Moved;
                    m.items[i].note = None;
                }
                _ => {}
            }
        }
        Ok(m)
    }

    /// Settles, and forgets that something was cut off: the person has seen it.
    pub fn dismiss(&self, batch: &str) -> Result<Manifest, OpError> {
        let mut m = self.settle(batch)?;
        m.ended = None;
        m.wanted.clear();
        self.save(&m)?;
        Ok(m)
    }

    /// An item that the record doesn't know as touched. When its copy is complete and
    /// the original is gone, it was moved and only the record didn't get to disk.
    fn pending_after_crash(&self, m: &mut Manifest, i: usize) -> Result<State, OpError> {
        let slot = self.slot(&m.batch, m.items[i].n);
        let bytes = match self.read(&slot.join(SAVED)) {
            Ok(b) => b,
            Err(OpError::Missing) => return Ok(State::Skipped),
            Err(e) => return Err(e),
        };
        let mut item = m.items[i].clone();
        item.saved_sha256 = Some(digest(&bytes));
        let Ok(saved) = self.read_saved(m, &item) else {
            return Ok(State::Skipped); // cut off while the copy was written
        };
        let gone = match &saved {
            Saved::Path { name } => !is_gone(&slot.join(name)),
            _ => !self.ops.present(&item.target)?,
        };
        if gone {
            m.items[i] = item;
            return Ok(State::Moved);
        }
        Ok(State::Skipped)
    }

    /// What became of an item whose record says "restoring".
    fn restoring_after_crash(&self, m: &Manifest, item: &Item) -> Result<State, OpError> {
        let slot = self.slot(&m.batch, item.n);
        let Ok(saved) = self.read_saved(m, item) else {
            return Ok(State::Moved);
        };
        if self.already_back(&slot, item, &saved) {
            self.ops.flush(&item.target)?;
            return Ok(State::Restored);
        }
        Ok(self.half_back(item, &saved))
    }

    /// An item that isn't back, or not all of it.
    fn half_back(&self, item: &Item, saved: &Saved) -> State {
        let there = match (saved, self.ops.capture(&item.target)) {
            (Saved::RegKey { key }, Ok(Saved::RegKey { key: now })) => key.covers(&now),
            (Saved::Service { service }, Ok(Saved::Service { service: now })) => {
                service.image_path == now.image_path && service.key.covers(&now.key)
            }
            (Saved::Task { xml, .. }, Ok(Saved::Task { xml: now, .. })) => *xml == now,
            _ => false,
        };
        if there {
            State::Partial
        } else {
            State::Moved
        }
    }

    /// What became of an item whose record says "moving", from the machine itself.
    fn state_after_crash(&self, m: &Manifest, item: &Item) -> Result<State, OpError> {
        let slot = self.slot(&m.batch, item.n);
        let Ok(saved) = self.read_saved(m, item) else {
            return Ok(State::Moved); // kept, so a person can look at it
        };
        let present = self.ops.present(&item.target);
        Ok(match &saved {
            // Only "not found" says that it isn't here. A folder that can't be looked at
            // now says nothing.
            Saved::Path { name } => match fs::symlink_metadata(slot.join(name)) {
                Ok(_) => State::Moved,
                Err(e) if e.kind() == io::ErrorKind::NotFound => State::Skipped,
                Err(e) => return Err(io_err(e)),
            },
            Saved::RegKey { key } => match present {
                Ok(false) => State::Moved,
                _ => match self.ops.capture(&item.target) {
                    Ok(Saved::RegKey { key: now }) if now.same_content(key) => State::Skipped,
                    Ok(Saved::RegKey { key: now }) if key.covers(&now) => State::Partial,
                    _ => State::Moved,
                },
            },
            Saved::RegValue { .. } | Saved::Task { .. } | Saved::Service { .. } => match present {
                Ok(true) => State::Skipped,
                _ => State::Moved,
            },
        })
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
        // Last in, first out: a folder comes back before the entries that point to it
        // only if it was removed after them, so go in reverse order of removal.
        for i in (0..m.items.len()).rev() {
            if !m.wanted.contains(&m.items[i].n) {
                continue;
            }
            m.ended = (hooks.stop)();
            if m.ended.is_some() {
                let _ = self.save(&m);
                break;
            }
            let n = m.items[i].n;
            let (result, end) = self.restore_one(&mut m, i, hooks);
            if let Err(e) = result {
                m.items[i].note = Some(e.to_string());
                problems.push((n, e));
            }
            if end.is_some() {
                m.ended = end;
                break;
            }
            m.wanted.retain(|w| *w != n);
            // Written down with the next item, or right here after the last.
            if let Err(e) = self.save(&m) {
                m.ended = Some(ended_by(e));
                break;
            }
            (hooks.progress)(&m);
            (hooks.step)(Step::RestoreDone);
        }
        problems.reverse();
        if m.ended.is_none() && !m.wanted.is_empty() {
            // It got to the end. What didn't come back is told by its note.
            m.wanted.clear();
            let _ = self.save(&m);
        }
        if m.held().next().is_none() && m.ended.is_none() {
            // Everything is back. What can't be deleted now goes with the next tidy.
            let _ = self.drop_batch(batch);
        }
        Ok((m, problems))
    }

    /// Puts one item back. The second answer is why nothing more should be tried.
    fn restore_one(
        &self,
        m: &mut Manifest,
        i: usize,
        hooks: &Hooks,
    ) -> (Result<(), OpError>, Option<Ended>) {
        let item = m.items[i].clone();
        let saved = match (self.guard)(&item.target).and_then(|()| self.read_saved(m, &item)) {
            Ok(s) => s,
            Err(e) => return (Err(e), None),
        };
        // First the record, so that a restore that is cut off can be finished.
        m.items[i].state = State::Restoring;
        if let Err(e) = self.save(m) {
            m.items[i].state = item.state;
            return (Err(e.clone()), Some(ended_by(e)));
        }
        (hooks.progress)(m);
        (hooks.step)(Step::RestoreWritten);
        // And the item to disk, before its copy goes.
        let result = self
            .put_back(m, &item, &saved)
            .and_then(|()| self.ops.flush(&item.target));
        (hooks.step)(Step::PutBack);
        match &result {
            Ok(()) => {
                m.items[i].state = State::Restored;
                m.items[i].note = None;
            }
            // Something else is in its place, or it is half back.
            Err(OpError::Exists) => m.items[i].state = item.state,
            Err(_) => m.items[i].state = self.half_back(&item, &saved),
        }
        (result, None)
    }

    fn put_back(&self, m: &Manifest, item: &Item, saved: &Saved) -> Result<(), OpError> {
        let slot = self.slot(&m.batch, item.n);
        let fill = item.state == State::Partial;
        match self.ops.put_back(&item.target, saved, &slot, fill) {
            // A crash after an earlier restore, before it was written down.
            Err(OpError::Exists) if self.already_back(&slot, item, saved) => Ok(()),
            r => r,
        }
    }

    fn already_back(&self, slot: &Path, item: &Item, saved: &Saved) -> bool {
        match saved {
            Saved::Path { name } => match fs::read_dir(slot.join(name)) {
                // An empty folder is back as soon as a folder is there again,
                // for example because something in it was restored first.
                Ok(mut kept) => kept.next().is_none() && self.ops.capture(&item.target).is_ok(),
                Err(_) => fs::symlink_metadata(slot.join(name)).is_err(),
            },
            Saved::RegKey { key } => matches!(
                self.ops.capture(&item.target),
                Ok(Saved::RegKey { key: now }) if now.same_content(key)
            ),
            other => self
                .ops
                .capture(&item.target)
                .is_ok_and(|now| now == *other),
        }
    }

    /// Deletes a removal's items permanently. The record is changed first, so a
    /// half deleted removal can never be offered for restore.
    pub fn delete(&self, batch: &str) -> Result<(), OpError> {
        let mut m = self.load(batch)?;
        for item in &mut m.items {
            if item.state.held() || item.state == State::Pending {
                item.state = State::Deleted;
            }
        }
        m.ended = None;
        m.wanted.clear();
        self.save(&m)?;
        self.drop_batch(batch)
    }

    fn has_items(&self, batch: &str) -> bool {
        fs::read_dir(self.dir(batch).join("items")).is_ok_and(|mut d| d.next().is_some())
    }

    /// Copies what is kept of a removal to a folder of the person's choice, for one
    /// whose record can't be used. Every item gets a folder with its number. Links are
    /// not followed. Returns how many files were copied, and what could not be.
    pub fn copy_out(&self, batch: &str, to: &Path) -> Result<(u64, Vec<PathBuf>), OpError> {
        if !valid_batch(batch) {
            return Err(OpError::Refused("Not a quarantine entry.".into()));
        }
        let from = self.dir(batch);
        // A new folder: nothing that is there already is written over.
        let mut out = to.join(format!("Residue {batch}"));
        for n in 2.. {
            match fs::create_dir(&out) {
                Ok(()) => break,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists && n < 100 => {
                    out = to.join(format!("Residue {batch} ({n})"));
                }
                Err(e) => return Err(io_err(e)),
            }
        }
        let (mut files, mut left) = (0, Vec::new());
        let mut stack = vec![(from.join("items"), out)];
        while let Some((from, to)) = stack.pop() {
            let entries = match fs::read_dir(&from) {
                Ok(e) => e,
                Err(_) => {
                    left.push(from);
                    continue;
                }
            };
            for e in entries.flatten() {
                let (from, to) = (e.path(), to.join(e.file_name()));
                let copied = match e.file_type() {
                    Ok(t) if t.is_dir() => fs::create_dir(&to).map(|()| {
                        stack.push((from.clone(), to));
                    }),
                    Ok(t) if t.is_file() => fs::copy(&from, &to).map(|_| files += 1),
                    Ok(_) => Err(io::ErrorKind::Unsupported.into()),
                    Err(e) => Err(e),
                };
                match copied.map_err(io_err) {
                    Ok(()) => {}
                    Err(OpError::Full) => return Err(OpError::Full),
                    Err(_) => left.push(from),
                }
            }
        }
        Ok((files, left))
    }

    /// Deletes a removal whose record can't be used any more, with all it holds.
    pub fn discard(&self, batch: &str) -> Result<(), OpError> {
        self.drop_batch(batch)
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

    /// Reads and checks a record.
    pub fn load(&self, batch: &str) -> Result<Manifest, OpError> {
        let bad = |why: &str| Err(OpError::Refused(why.to_string()));
        if !valid_batch(batch) {
            return bad("Not a quarantine entry.");
        }
        let bytes = self.read(&self.dir(batch).join(MANIFEST))?;
        if !self.seal.accepts(batch, &digest(&bytes)) {
            return bad("The record was changed outside Residue.");
        }
        #[derive(serde::Deserialize)]
        struct Head {
            manifest_version: u32,
        }
        match serde_json::from_slice::<Head>(&bytes) {
            Ok(h) if h.manifest_version > MANIFEST_VERSION => return Err(newer()),
            Ok(h) if h.manifest_version > 0 => {}
            _ => return bad("The record is damaged."),
        }
        let m: Manifest = match serde_json::from_slice(&bytes) {
            Ok(m) => m,
            Err(_) => return bad("The record is damaged."),
        };
        let numbered = m.items.iter().zip(1..).all(|(i, n)| i.n == n);
        if m.batch != batch || m.scope != self.scope || !numbered {
            return bad("The record does not belong here.");
        }
        Ok(m)
    }

    fn read_saved(&self, m: &Manifest, item: &Item) -> Result<Saved, OpError> {
        let bytes = self.read(&self.slot(&m.batch, item.n).join(SAVED))?;
        if item.saved_sha256.as_deref() != Some(digest(&bytes).as_str()) {
            return Err(OpError::Refused(
                "The saved copy was changed outside Residue.".into(),
            ));
        }
        let saved: Saved = serde_json::from_slice(&bytes)
            .map_err(|_| OpError::Refused("The saved copy is damaged.".into()))?;
        let fits = match (&item.target, &saved) {
            (
                Target::File { path } | Target::Folder { path } | Target::Shortcut { path },
                Saved::Path { name },
            ) => residue_core::paths::file_name(path) == name && plain_name(name),
            (Target::RegKey { .. }, Saved::RegKey { .. })
            | (Target::RegValue { .. }, Saved::RegValue { .. })
            | (Target::Task { .. }, Saved::Task { .. }) => true,
            (Target::Service { name }, Saved::Service { service }) => *name == service.name,
            _ => false,
        };
        if fits {
            Ok(saved)
        } else {
            Err(OpError::Refused(
                "The saved copy does not match the item.".into(),
            ))
        }
    }

    /// Writes the record: the new one is complete on disk before it takes the old
    /// one's place, and the seal accepts both until then.
    fn save(&self, m: &Manifest) -> Result<(), OpError> {
        let bytes = serde_json::to_vec_pretty(m).map_err(|e| OpError::Io(e.to_string()))?;
        let new = digest(&bytes);
        let path = self.dir(&m.batch).join(MANIFEST);
        let temp = path.with_extension("tmp");
        let now = match self.read(&path) {
            Ok(b) => Some(digest(&b)),
            Err(OpError::Missing) => None,
            Err(e) => return Err(e),
        };
        if now
            .as_ref()
            .is_some_and(|d| !self.seal.accepts(&m.batch, d))
        {
            return Err(OpError::Refused(
                "The record was changed outside Residue.".into(),
            ));
        }
        self.with_spare(|| {
            self.seal.prepare(&m.batch, now.as_deref(), &new)?;
            self.write(&temp, &bytes)?;
            patiently(|| self.ops.replace(&temp, &path))
        })?;
        // Both are accepted when this fails, and the next record puts it right.
        let _ = self.seal.settle(&m.batch, &new);
        Ok(())
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> Result<(), OpError> {
        patiently(|| self.ops.write(path, bytes))
    }

    fn read(&self, path: &Path) -> Result<Vec<u8>, OpError> {
        patiently(|| fs::read(path))
    }

    /// Tries again without the spare file when there is no space.
    fn with_spare<T>(&self, f: impl Fn() -> Result<T, OpError>) -> Result<T, OpError> {
        match f() {
            Err(OpError::Full) if fs::remove_file(self.root.join(SPARE)).is_ok() => f(),
            r => r,
        }
    }

    fn has_spare(&self) -> bool {
        self.root.join(SPARE).exists()
    }

    /// Makes the spare file when it isn't there. [`OpError::Full`] when there is no room.
    fn keep_spare(&self) -> Result<(), OpError> {
        if self.has_spare() {
            return Ok(());
        }
        let path = self.root.join(SPARE);
        let made = self.write(&path, &vec![0x52; SPARE_BYTES]);
        if made.is_err() {
            let _ = fs::remove_file(&path);
        }
        made
    }

    fn write_rescue(&self, slot: &Path, target: &Target, saved: &Saved) -> Result<(), OpError> {
        match (target, saved) {
            (Target::RegKey { hive, key, .. }, Saved::RegKey { key: k }) => {
                let hive = match hive {
                    Hive::LocalMachine => "HKEY_LOCAL_MACHINE",
                    Hive::CurrentUser => "HKEY_CURRENT_USER",
                };
                let text = reg_file(&format!("{hive}\\{key}"), k);
                self.write(&slot.join("key.reg"), &utf16(&text))
            }
            (_, Saved::Task { xml, .. }) => self.write(&slot.join("task.xml"), &utf16(xml)),
            (Target::Service { name }, Saved::Service { service }) => {
                let path = format!(r"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Services\{name}");
                self.write(
                    &slot.join("service.reg"),
                    &utf16(&reg_file(&path, &service.key)),
                )
            }
            _ => Ok(()),
        }
    }

    /// Makes a new, empty folder for one removal.
    fn new_batch(&self, now: SystemTime) -> Result<String, OpError> {
        let nanos = now
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        let mut seed = nanos ^ std::process::id().rotate_left(13);
        for _ in 0..16 {
            seed = seed.wrapping_mul(0x9E37_79B1).wrapping_add(0x7F4A_7C15);
            let batch = format!("{}-{:04x}", residue_core::time::file_stamp(now), seed >> 16);
            // Must be new: a folder that is already there is not ours.
            match fs::create_dir(self.dir(&batch)) {
                Ok(()) => return Ok(batch),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(io_err(e)),
            }
        }
        Err(OpError::Io(
            "Could not make a new quarantine folder.".into(),
        ))
    }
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

fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.eq_ignore_ascii_case(SAVED)
        && !name.contains(['\\', '/', ':'])
}

fn utf16(text: &str) -> Vec<u8> {
    let mut out = vec![0xFF, 0xFE];
    out.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    out
}

/// Tries again for a moment while another program has the file open.
fn patiently<T>(f: impl Fn() -> io::Result<T>) -> Result<T, OpError> {
    const SHARING: [i32; 3] = [32, 33, 1224];
    let start = Instant::now();
    loop {
        match f() {
            Err(e)
                if start.elapsed() < PATIENCE
                    && (e.kind() == io::ErrorKind::PermissionDenied
                        || (cfg!(windows)
                            && e.raw_os_error().is_some_and(|c| SHARING.contains(&c)))) =>
            {
                std::thread::sleep(Duration::from_millis(40));
            }
            r => return r.map_err(io_err),
        }
    }
}

/// Whether nothing is there for sure.
fn is_gone(path: &Path) -> bool {
    matches!(fs::symlink_metadata(path), Err(e) if e.kind() == io::ErrorKind::NotFound)
}

fn newer() -> OpError {
    OpError::Refused("Made by a newer version of Residue. Update Residue to restore it.".into())
}

fn ended_by(e: OpError) -> Ended {
    match e {
        OpError::Full => Ended::Full,
        e => Ended::Failed(e.to_string()),
    }
}

fn io_err(e: io::Error) -> OpError {
    match e.kind() {
        io::ErrorKind::PermissionDenied => OpError::AccessDenied,
        io::ErrorKind::NotFound => OpError::Missing,
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => OpError::Full,
        _ => OpError::Io(e.to_string()),
    }
}

pub fn digest(bytes: &[u8]) -> String {
    to_hex(&Sha256::digest(bytes))
}
