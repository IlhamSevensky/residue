//! Files of a recording: the one that runs now, and the finished app records.
//! All of them are the user's own, in Residue's data folder on this PC.

use std::io;
use std::path::{Path, PathBuf};

use residue_core::app::AppRecord;
use residue_core::keep::{self, Kept};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::baseline::Baseline;
use crate::ledger::Ledger;

pub const ACTIVE_VERSION: u32 = 1;

/// A recording that has not been finished. Written before the setup starts, so
/// that a restart in the middle loses little.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Active {
    pub version: u32,
    pub started_at: String,
    /// When the PC had last started then, to notice a restart.
    pub booted_at: String,
    /// For how long it had been running, which no clock can change.
    #[serde(default)]
    pub up_seconds: Option<u64>,
    /// File name of the setup program, when one was chosen.
    pub setup: Option<String>,
    /// Its full path. Missing in recordings started by an older version.
    #[serde(default)]
    pub setup_path: Option<String>,
    pub baseline: Baseline,
}

/// What was seen up to some moment of a running recording.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seen {
    pub ledger: Ledger,
    pub setup_process: Option<usize>,
    pub lost: u32,
}

pub struct Files {
    data: PathBuf,
}

fn write_whole(path: &Path, value: &impl Serialize) -> io::Result<()> {
    keep::replace(path, &serde_json::to_vec(value)?)
}

fn read<T: DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

impl Files {
    /// `data` is Residue's own folder under %LOCALAPPDATA%.
    pub fn new(data: impl Into<PathBuf>) -> Self {
        Files { data: data.into() }
    }

    fn running(&self, name: &str) -> PathBuf {
        self.data.join("recording").join(name)
    }

    pub fn begin(&self, a: &Active) -> io::Result<()> {
        self.end();
        write_whole(&self.running("active.json"), a)
    }

    pub fn note(&self, s: &Seen) -> io::Result<()> {
        write_whole(&self.running("seen.json"), s)
    }

    pub fn active(&self) -> Option<Active> {
        read::<Active>(&self.running("active.json")).filter(|a| a.version == ACTIVE_VERSION)
    }

    pub fn seen(&self) -> Option<Seen> {
        read(&self.running("seen.json"))
    }

    /// Forgets the running recording.
    pub fn end(&self) {
        for f in ["active.json", "seen.json"] {
            let _ = keep::forget(&self.running(f));
        }
    }

    fn apps(&self) -> PathBuf {
        self.data.join("apps")
    }

    /// Every readable app record. Damaged ones are left alone and left out.
    pub fn records(&self) -> Vec<AppRecord> {
        let mut out: Vec<AppRecord> = std::fs::read_dir(self.apps())
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
            .filter_map(|e| std::fs::read_to_string(e.path()).ok())
            .filter_map(|t| AppRecord::from_json(&t))
            .collect();
        out.sort_by_key(|r| r.app.name.to_lowercase());
        out
    }

    /// The records that came from recording an installation.
    pub fn recordings(&self) -> Vec<AppRecord> {
        let mut out = self.records();
        out.retain(|r| !r.installs.is_empty());
        out
    }

    /// Saves a record. What an earlier one of the same app knew stays.
    pub fn save(&self, mut r: AppRecord) -> io::Result<()> {
        let path = self.apps().join(AppRecord::file_name(&r.app.id));
        let parse = |b: &[u8]| AppRecord::from_json(std::str::from_utf8(b).ok()?);
        match keep::read(&path, parse) {
            Kept::Good(old) => r.take_over(old),
            Kept::Busy(e) => return Err(e),
            Kept::Missing | Kept::Damaged => {}
        }
        keep::write(&path, &serde_json::to_vec(&r)?, |b| parse(b).is_some())
    }

    /// Notes that someone has looked at a recording that was made on its own.
    pub fn mark_seen(&self, id: &str) -> io::Result<()> {
        let path = self.apps().join(AppRecord::file_name(id));
        let parse = |b: &[u8]| AppRecord::from_json(std::str::from_utf8(b).ok()?);
        let Kept::Good(mut r) = keep::read(&path, parse) else {
            return Ok(());
        };
        if !r.unseen {
            return Ok(());
        }
        r.unseen = false;
        keep::write(&path, &serde_json::to_vec(&r)?, |b| parse(b).is_some())
    }

    /// Deletes a record. Nothing the app made is touched.
    pub fn delete(&self, id: &str) -> io::Result<()> {
        keep::forget(&self.apps().join(AppRecord::file_name(id)))
    }
}
