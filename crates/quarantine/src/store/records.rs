//! The files of a removal: its record, the copies next to it, and room for the next one.

use std::fs;
use std::io;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

use residue_core::{Hive, Target};

use super::{digest, io_err, valid_batch, Store};
use crate::manifest::*;
use crate::ops::OpError;
use crate::regfile::reg_file;

const MANIFEST: &str = "manifest.json";
pub(super) const SAVED: &str = "saved.json";
/// A file next to the removals that only takes up space. It is given up when the drive
/// is full, so that a record can still be written: without that, not even deleting
/// something from here would work.
const SPARE: &str = "spare";
const SPARE_BYTES: usize = 1024 * 1024;
/// How long another program, such as an antivirus, may hold a record.
const PATIENCE: Duration = Duration::from_secs(2);

impl Store<'_> {
    /// Reads and checks a record.
    pub fn load(&self, batch: &str) -> Result<Manifest, OpError> {
        let bad = |why: &str| Err(OpError::Refused(why.to_string()));
        if !valid_batch(batch) {
            return bad("Not a quarantine entry.");
        }
        let bytes = self.read(&self.dir(batch).join(MANIFEST))?;
        if !self.seal.accepts(batch, &digest(&bytes))? {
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

    pub(super) fn read_saved(&self, m: &Manifest, item: &Item) -> Result<Saved, OpError> {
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
    pub(super) fn save(&self, m: &Manifest) -> Result<(), OpError> {
        let bytes = serde_json::to_vec_pretty(m).map_err(|e| OpError::Io(e.to_string()))?;
        let new = digest(&bytes);
        let path = self.dir(&m.batch).join(MANIFEST);
        let temp = path.with_extension("tmp");
        let now = match self.read(&path) {
            Ok(b) => Some(digest(&b)),
            Err(OpError::Missing) => None,
            Err(e) => return Err(e),
        };
        if let Some(d) = &now {
            if !self.seal.accepts(&m.batch, d)? {
                return Err(OpError::Refused(
                    "The record was changed outside Residue.".into(),
                ));
            }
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

    pub(super) fn write(&self, path: &Path, bytes: &[u8]) -> Result<(), OpError> {
        patiently(|| self.ops.write(path, bytes))
    }

    pub(super) fn read(&self, path: &Path) -> Result<Vec<u8>, OpError> {
        patiently(|| fs::read(path))
    }

    /// Tries again without the spare file when there is no space.
    fn with_spare<T>(&self, f: impl Fn() -> Result<T, OpError>) -> Result<T, OpError> {
        match f() {
            Err(OpError::Full) if fs::remove_file(self.root.join(SPARE)).is_ok() => f(),
            r => r,
        }
    }

    pub(super) fn has_spare(&self) -> bool {
        self.root.join(SPARE).exists()
    }

    /// Makes the spare file when it isn't there. [`OpError::Full`] when there is no room.
    pub(super) fn keep_spare(&self) -> Result<(), OpError> {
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

    /// The same once more for Registry Editor or Task Scheduler, for a person without
    /// Residue. Residue itself only needs [`SAVED`], so Windows may take its time to put this
    /// one on disk.
    pub(super) fn write_rescue(
        &self,
        slot: &Path,
        target: &Target,
        saved: &Saved,
    ) -> Result<(), OpError> {
        let write = |name: &str, bytes: Vec<u8>| patiently(|| fs::write(slot.join(name), &bytes));
        match (target, saved) {
            (Target::RegKey { hive, key, .. }, Saved::RegKey { key: k }) => {
                let hive = match hive {
                    Hive::LocalMachine => "HKEY_LOCAL_MACHINE",
                    Hive::CurrentUser => "HKEY_CURRENT_USER",
                };
                let text = reg_file(&format!("{hive}\\{key}"), k);
                write("key.reg", utf16(&text))
            }
            (_, Saved::Task { xml, .. }) => write("task.xml", utf16(xml)),
            (Target::Service { name }, Saved::Service { service }) => {
                let path = format!(r"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Services\{name}");
                write("service.reg", utf16(&reg_file(&path, &service.key)))
            }
            _ => Ok(()),
        }
    }

    /// Makes a new, empty folder for one removal.
    pub(super) fn new_batch(&self, now: SystemTime) -> Result<String, OpError> {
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
                Ok(()) => {
                    // What is kept of an item can hold what only administrators may read.
                    let items = self.dir(&batch).join("items");
                    self.ops.make_private(&items).map_err(io_err)?;
                    return Ok(batch);
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(io_err(e)),
            }
        }
        Err(OpError::Io(
            "Could not make a new quarantine folder.".into(),
        ))
    }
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

pub(super) fn newer() -> OpError {
    OpError::Refused("Made by a newer version of Residue. Update Residue to restore it.".into())
}

pub fn unread() -> OpError {
    OpError::Refused("Another program has its record open, or Windows doesn't let Residue read it. Nothing is wrong with it. Try again in a moment.".into())
}
