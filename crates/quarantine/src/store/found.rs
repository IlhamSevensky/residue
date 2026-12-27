//! What is in the quarantine, and what an interrupted removal or restore left there.

use std::fs;
use std::io;

use residue_core::Target;

use super::records::{newer, SAVED};
use super::{digest, io_err, is_gone, valid_batch, Listed, Store};
use crate::manifest::*;
use crate::ops::OpError;

impl Store<'_> {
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
}
