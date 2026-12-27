//! One quarantine folder and everything done with it.

mod found;
mod records;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use residue_core::channel::{self, Channel};
use residue_core::Target;
use sha2::{Digest, Sha256};

use self::records::SAVED;
use crate::manifest::*;
use crate::ops::{OpError, Ops, Seal};

/// The most items that share one record.
const TOGETHER: usize = 32;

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
        let mut next = 0;
        while next < picked.len() && m.ended.is_none() {
            let n = together(picked[next..].iter().map(|p| &p.target));
            m.ended = self.remove_some(&mut m, next, &picked[next..next + n], hooks);
            next += n;
        }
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
                Ok((saved, sha256)) => {
                    (hooks.step)(Step::SavedWritten);
                    m.items[i].saved_sha256 = Some(sha256);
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
    /// nothing was touched.
    fn prepare(
        &self,
        m: &Manifest,
        i: usize,
        p: &Picked,
        hooks: &Hooks,
    ) -> Result<(Saved, String), OpError> {
        let slot = self.slot(&m.batch, m.items[i].n);
        (self.guard)(&p.target)?;
        (hooks.verify)(p)?;
        let saved = self.ops.capture(&p.target)?;
        fs::create_dir_all(&slot).map_err(io_err)?;
        let text = serde_json::to_vec_pretty(&saved).map_err(|e| OpError::Io(e.to_string()))?;
        self.write(&slot.join(SAVED), &text)?;
        self.write_rescue(&slot, &p.target, &saved)?;
        Ok((saved, digest(&text)))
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
        let order: Vec<usize> = (0..m.items.len())
            .rev()
            .filter(|i| m.wanted.contains(&m.items[*i].n))
            .collect();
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
            let (failed, end) = self.restore_some(&mut m, few, hooks);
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
        if m.held().next().is_none() && m.ended.is_none() {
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
        hooks: &Hooks,
    ) -> (Vec<(usize, OpError)>, Option<Ended>) {
        let mut failed = Vec::new();
        let mut ready = Vec::new();
        for &i in few {
            let item = m.items[i].clone();
            match (self.guard)(&item.target).and_then(|()| self.read_saved(m, &item)) {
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
            back.push(self.put_back(m, item, saved));
            (hooks.step)(Step::PutBack);
        }
        // And the items to disk, before their copies go.
        let mut flushed: Vec<(String, Result<(), OpError>)> = Vec::new();
        for ((i, item, saved), back) in ready.iter().zip(back) {
            let result = back.and_then(|()| {
                let place = place_on_disk(&item.target);
                if let Some((_, r)) = flushed.iter().find(|(p, _)| *p == place) {
                    return r.clone();
                }
                let r = self.ops.flush(&item.target);
                flushed.push((place, r.clone()));
                r
            });
            match &result {
                Ok(()) => {
                    m.items[*i].state = State::Restored;
                    m.items[*i].note = None;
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

    /// Copies what is kept of a removal to a folder of the person's choice: the files and
    /// folders among these `items`, or everything there is for a removal whose record
    /// can't be used; then every item gets a folder with its number. Links are not
    /// followed. Returns how many files were copied, and what could not be.
    pub fn copy_out(
        &self,
        batch: &str,
        items: Option<&[u32]>,
        to: &Path,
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
                    let taken = from.iter().any(|(_, to)| to.as_os_str() == name.as_str());
                    let to = if taken {
                        format!("{name} ({})", i.n)
                    } else {
                        name
                    };
                    from.push((slot, to.into()));
                }
            }
        }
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
        let mut stack = Vec::new();
        for (from, name) in from {
            let to = out.join(name);
            match fs::symlink_metadata(&from).map(|m| m.file_type()) {
                Ok(t) if t.is_dir() => {
                    // The folder for everything is there already.
                    if to != out {
                        fs::create_dir(&to).map_err(io_err)?;
                    }
                    stack.push((from, to));
                }
                Ok(t) if t.is_file() => match fs::copy(&from, &to).map_err(io_err) {
                    Ok(_) => files += 1,
                    Err(OpError::Full) => return Err(OpError::Full),
                    Err(_) => left.push(from),
                },
                _ => left.push(from),
            }
        }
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
