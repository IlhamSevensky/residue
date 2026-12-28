//! What is in the quarantine, and what an interrupted removal or restore left there.

use std::fs;
use std::io;

use residue_core::Target;

use super::records::{newer, unread, SAVED};
use super::{digest, io_err, is_gone, valid_batch, Fault, Listed, Store};
use crate::manifest::*;
use crate::ops::OpError;

impl Store<'_> {
    /// Everything in this quarantine, newest first. Changes nothing: what is left of
    /// removals that are done with goes in [`Store::tidy`]. An error means that Windows
    /// didn't show what is there, which is not the same as nothing.
    pub fn list(&self) -> Result<Vec<Listed>, OpError> {
        let mut out: Vec<(String, Listed)> = self
            .batches()?
            .into_iter()
            .filter_map(|batch| Some((batch.clone(), self.look(&batch)?)))
            .collect();
        out.sort_by(|a, b| b.0.cmp(&a.0));
        Ok(out.into_iter().map(|(_, l)| l).collect())
    }

    fn batches(&self) -> Result<Vec<String>, OpError> {
        let entries = match fs::read_dir(&self.root) {
            Ok(e) => e,
            Err(_) if is_gone(&self.root) => return Ok(Vec::new()),
            Err(e) => return Err(io_err(e)),
        };
        let mut all = Vec::new();
        for e in entries {
            let name = e.map_err(io_err)?.file_name();
            all.extend(name.to_str().filter(|b| valid_batch(b)).map(String::from));
        }
        Ok(all)
    }

    /// One removal for the list; none when nothing of it is worth showing.
    pub(super) fn look(&self, batch: &str) -> Option<Listed> {
        let damaged = |why: String, fault| Listed::Damaged {
            folder: self.dir(batch),
            batch: batch.to_string(),
            why,
            fault,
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
                        Some(damaged(why.clone(), Fault::Lost))
                    }
                    _ => None,
                }
            }
            // A start that failed before its first record.
            Err(OpError::Missing) if !self.has_items(batch) => None,
            Err(e) => {
                let fault = match &e {
                    e if *e == newer() => Fault::Newer,
                    OpError::Refused(_) | OpError::Missing => Fault::Lost,
                    _ => return Some(damaged(unread().to_string(), Fault::Unread)),
                };
                Some(damaged(e.to_string(), fault))
            }
        }
    }

    /// Whether the record says that nothing is kept for an item that is in its folder.
    pub(super) fn is_unexplained(&self, m: &Manifest, item: &Item) -> bool {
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
        let mut all = self.batches().unwrap_or_default();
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
            // Any program can write a record in the person's own store. What could never
            // be moved to this one isn't even looked for.
            if (self.guard)(&m.items[i].target).is_err() {
                continue;
            }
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
        // Nothing says any more what others could change, so nothing is excused for it.
        item.open_to_others = Some(false);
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
        let is_open = match (&saved, self.ops.capture(&item.target)) {
            (Saved::RegKey { key }, Ok(Saved::RegKey { key: now })) => key.is_open_in(&now),
            _ => true,
        };
        if is_open && self.already_back(&slot, item, &saved) {
            self.ops.flush(&item.target)?;
            return Ok(State::Restored);
        }
        Ok(self.half_back(item, &saved))
    }

    /// An item that isn't back, or not all of it.
    pub(super) fn half_back(&self, item: &Item, saved: &Saved) -> State {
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
    pub(super) fn state_after_crash(&self, m: &Manifest, item: &Item) -> Result<State, OpError> {
        // Something is there that can't be read. It could be new, so the copy is kept.
        self.state_after(m, item, State::Moved)
    }

    /// `unread` is what to take it for when something is in its place that can't be read.
    pub(super) fn state_after(
        &self,
        m: &Manifest,
        item: &Item,
        unread: State,
    ) -> Result<State, OpError> {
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
            // What is there with this name can also be something new. Then the copy is all
            // there is of the old one.
            Saved::RegValue { .. } | Saved::Task { .. } | Saved::Service { .. } => {
                match (present, self.ops.capture(&item.target)) {
                    (Ok(true), Ok(now)) if !same_item(&saved, &now) => State::Moved,
                    (Ok(true), Ok(_)) => State::Skipped,
                    (Ok(true), Err(_)) => unread,
                    _ => State::Moved,
                }
            }
        })
    }
}

/// Whether this is the item as it was saved. Windows and others change small things of a
/// service or a task that is still the same.
fn same_item(saved: &Saved, now: &Saved) -> bool {
    match (saved, now) {
        (Saved::Service { service: a }, Saved::Service { service: b }) => {
            a.image_path == b.image_path && a.account == b.account
        }
        (Saved::Task { xml: a, .. }, Saved::Task { xml: b, .. }) => a == b,
        (a, b) => a == b,
    }
}
