//! One quarantine folder and everything done with it.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use residue_core::channel::{self, Channel};
use residue_core::{Hive, Target};
use sha2::{Digest, Sha256};

use crate::manifest::*;
use crate::ops::{OpError, Ops, Seal};
use crate::regfile::reg_file;

const MANIFEST: &str = "manifest.json";
const SAVED: &str = "saved.json";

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
}

/// How the caller follows and steers a removal.
pub struct Hooks<'a> {
    /// The last check, right before an item is saved and moved.
    pub verify: &'a dyn Fn(&Picked) -> Result<(), OpError>,
    /// Called whenever an item changes state.
    pub progress: &'a dyn Fn(&Manifest),
    /// Asked between items; the rest then stays where it is.
    pub stop: &'a dyn Fn() -> bool,
    pub step: &'a dyn Fn(Step),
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
    /// is skipped with a reason; an error means the record itself could not be
    /// written, and then nothing more is touched.
    pub fn remove(
        &self,
        group: &str,
        picked: &[Picked],
        hooks: &Hooks,
    ) -> Result<Manifest, OpError> {
        let now = SystemTime::now();
        let batch = self.new_batch(now)?;
        let mut m = Manifest {
            manifest_version: MANIFEST_VERSION,
            batch: batch.clone(),
            group: group.to_string(),
            tool_version: channel::version(),
            channel: Channel::current(),
            scope: self.scope,
            created_at: residue_core::time::rfc3339(now),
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
        self.save(&m)?;
        (hooks.step)(Step::BatchWritten);
        for (i, p) in picked.iter().enumerate() {
            if (hooks.stop)() {
                for item in &mut m.items[i..] {
                    item.state = State::Skipped;
                    item.note = Some("Stopped before this item.".into());
                }
                break;
            }
            self.remove_one(&mut m, i, p, hooks)?;
            (hooks.progress)(&m);
            (hooks.step)(Step::ItemDone);
        }
        if m.held().next().is_none() {
            self.drop_batch(&batch)?;
        } else {
            self.save(&m)?;
        }
        (hooks.progress)(&m);
        Ok(m)
    }

    fn remove_one(
        &self,
        m: &mut Manifest,
        i: usize,
        p: &Picked,
        hooks: &Hooks,
    ) -> Result<(), OpError> {
        let slot = self.slot(&m.batch, m.items[i].n);
        let saved = (self.guard)(&p.target)
            .and_then(|()| (hooks.verify)(p))
            .and_then(|()| self.ops.capture(&p.target));
        let saved = match saved {
            Ok(s) => s,
            Err(e) => {
                skip(&mut m.items[i], &e);
                return self.save(m);
            }
        };
        // The undo record goes to disk first. If that fails nothing was touched.
        fs::create_dir_all(&slot).map_err(io_err)?;
        let text = serde_json::to_vec_pretty(&saved).map_err(|e| OpError::Io(e.to_string()))?;
        write_synced(&slot.join(SAVED), &text)?;
        write_rescue(&slot, &p.target, &saved)?;
        (hooks.step)(Step::SavedWritten);
        m.items[i].saved_sha256 = Some(digest(&text));
        m.items[i].state = State::Moving;
        self.save(m)?;
        (hooks.progress)(m);
        (hooks.step)(Step::RecordWritten);
        match self.ops.take(&p.target, &saved, &slot) {
            Ok(()) => {
                (hooks.step)(Step::Taken);
                m.items[i].state = State::Moved;
            }
            Err(e) => {
                // An operation that failed halfway shows up here as "partly gone".
                m.items[i].state = self.state_after_crash(m, &m.items[i]);
                if m.items[i].state.held() {
                    m.items[i].note = Some(e.to_string());
                } else {
                    skip(&mut m.items[i], &e);
                }
            }
        }
        self.save(m)
    }

    /// Everything in this quarantine, newest first.
    pub fn list(&self) -> Vec<Listed> {
        let mut out: Vec<(String, Listed)> = fs::read_dir(&self.root)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let batch = e.file_name().to_string_lossy().into_owned();
                if !valid_batch(&batch) {
                    return None;
                }
                let entry = match self.load(&batch) {
                    // Everything restored or deleted: only the folder is left over.
                    Ok(m) if m.held().next().is_none() && !m.interrupted() => {
                        if self.drop_batch(&batch).is_ok() || !self.has_items(&batch) {
                            return None;
                        }
                        // Marked deleted, but some of it would not go.
                        Listed::Damaged {
                            folder: self.dir(&batch),
                            batch: batch.clone(),
                            why: "Some files could not be deleted.".into(),
                        }
                    }
                    Ok(m) => Listed::Batch(m),
                    Err(e) => Listed::Damaged {
                        folder: self.dir(&batch),
                        batch: batch.clone(),
                        why: e.to_string(),
                    },
                };
                Some((batch, entry))
            })
            .collect();
        out.sort_by(|a, b| b.0.cmp(&a.0));
        out.into_iter().map(|(_, l)| l).collect()
    }

    /// Looks at what an interrupted removal left behind and writes down what
    /// really happened to each item. Moves nothing.
    pub fn settle(&self, batch: &str) -> Result<Manifest, OpError> {
        let mut m = self.load(batch)?;
        for i in 0..m.items.len() {
            match m.items[i].state {
                State::Pending => {
                    m.items[i].state = State::Skipped;
                    m.items[i].note = Some("Not changed: the removal was interrupted.".into());
                }
                State::Moving => {
                    m.items[i].state = self.state_after_crash(&m, &m.items[i]);
                    if m.items[i].state == State::Skipped {
                        m.items[i].note = Some("Not changed: the removal was interrupted.".into());
                    }
                }
                _ => {}
            }
        }
        self.save(&m)?;
        Ok(m)
    }

    /// What became of an item whose record says "moving", from the machine itself.
    fn state_after_crash(&self, m: &Manifest, item: &Item) -> State {
        let slot = self.slot(&m.batch, item.n);
        let Ok(saved) = self.read_saved(m, item) else {
            return State::Moved; // kept, so a person can look at it
        };
        let present = self.ops.present(&item.target);
        match &saved {
            Saved::Path { name } => {
                if fs::symlink_metadata(slot.join(name)).is_ok() {
                    State::Moved
                } else {
                    State::Skipped
                }
            }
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
        }
    }

    /// Puts items back: all that are held, or only `which`. Never overwrites.
    /// Returns the record afterwards and what could not be restored.
    pub fn restore(
        &self,
        batch: &str,
        which: Option<&[u32]>,
    ) -> Result<(Manifest, Vec<(u32, OpError)>), OpError> {
        let mut m = self.load(batch)?;
        if m.interrupted() {
            m = self.settle(batch)?;
        }
        let mut problems = Vec::new();
        // Last in, first out: a folder comes back before the entries that point to it
        // only if it was removed after them, so go in reverse order of removal.
        for i in (0..m.items.len()).rev() {
            let item = m.items[i].clone();
            if !item.state.held() || which.is_some_and(|w| !w.contains(&item.n)) {
                continue;
            }
            let result = (self.guard)(&item.target)
                .and_then(|()| self.read_saved(&m, &item))
                .and_then(|saved| self.put_back(&m, &item, &saved));
            match result {
                Ok(()) => {
                    m.items[i].state = State::Restored;
                    m.items[i].note = None;
                }
                Err(e) => {
                    m.items[i].note = Some(e.to_string());
                    problems.push((item.n, e));
                }
            }
            self.save(&m)?;
        }
        problems.reverse();
        if m.held().next().is_none() {
            self.drop_batch(batch)?;
        }
        Ok((m, problems))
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
        self.save(&m)?;
        self.drop_batch(batch)
    }

    fn has_items(&self, batch: &str) -> bool {
        fs::read_dir(self.dir(batch).join("items")).is_ok_and(|mut d| d.next().is_some())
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
        let bytes = fs::read(self.dir(batch).join(MANIFEST)).map_err(io_err)?;
        if !self.seal.accepts(batch, &digest(&bytes)) {
            return bad("The record was changed outside Residue.");
        }
        let m: Manifest = match serde_json::from_slice(&bytes) {
            Ok(m) => m,
            Err(_) => return bad("The record is damaged."),
        };
        if m.manifest_version != MANIFEST_VERSION {
            return bad("The record was made by another version of Residue.");
        }
        let numbered = m.items.iter().zip(1..).all(|(i, n)| i.n == n);
        if m.batch != batch || m.scope != self.scope || !numbered {
            return bad("The record does not belong here.");
        }
        Ok(m)
    }

    fn read_saved(&self, m: &Manifest, item: &Item) -> Result<Saved, OpError> {
        let bytes = fs::read(self.slot(&m.batch, item.n).join(SAVED)).map_err(io_err)?;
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

    fn save(&self, m: &Manifest) -> Result<(), OpError> {
        let bytes = serde_json::to_vec_pretty(m).map_err(|e| OpError::Io(e.to_string()))?;
        let d = digest(&bytes);
        self.seal.prepare(&m.batch, &d)?;
        let path = self.dir(&m.batch).join(MANIFEST);
        let temp = path.with_extension("tmp");
        write_synced(&temp, &bytes)?;
        fs::rename(&temp, &path).map_err(io_err)?;
        self.seal.settle(&m.batch, &d)
    }

    /// Makes a new, empty folder for one removal.
    fn new_batch(&self, now: SystemTime) -> Result<String, OpError> {
        fs::create_dir_all(&self.root).map_err(io_err)?;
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

fn write_rescue(slot: &Path, target: &Target, saved: &Saved) -> Result<(), OpError> {
    match (target, saved) {
        (Target::RegKey { hive, key, .. }, Saved::RegKey { key: k }) => {
            let hive = match hive {
                Hive::LocalMachine => "HKEY_LOCAL_MACHINE",
                Hive::CurrentUser => "HKEY_CURRENT_USER",
            };
            let text = reg_file(&format!("{hive}\\{key}"), k);
            write_synced(&slot.join("key.reg"), &utf16(&text))
        }
        (_, Saved::Task { xml, .. }) => write_synced(&slot.join("task.xml"), &utf16(xml)),
        (Target::Service { name }, Saved::Service { service }) => {
            let path = format!(r"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Services\{name}");
            write_synced(
                &slot.join("service.reg"),
                &utf16(&reg_file(&path, &service.key)),
            )
        }
        _ => Ok(()),
    }
}

fn utf16(text: &str) -> Vec<u8> {
    let mut out = vec![0xFF, 0xFE];
    out.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    out
}

fn write_synced(path: &Path, bytes: &[u8]) -> Result<(), OpError> {
    let mut f = fs::File::create(path).map_err(io_err)?;
    f.write_all(bytes).map_err(io_err)?;
    f.sync_all().map_err(io_err)
}

fn io_err(e: io::Error) -> OpError {
    match e.kind() {
        io::ErrorKind::PermissionDenied => OpError::AccessDenied,
        io::ErrorKind::NotFound => OpError::Missing,
        _ => OpError::Io(e.to_string()),
    }
}

pub fn digest(bytes: &[u8]) -> String {
    to_hex(&Sha256::digest(bytes))
}
