//! Files of a recording: the one that runs now, and the finished app records.
//! All of them are the user's own, in Residue's data folder on this PC.

use std::io;
use std::path::{Path, PathBuf};

use residue_core::app::{AppRecord, RecordState};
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
    serde_json::from_slice(&keep::bytes(path).ok()?).ok()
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
        let names = keep::list(&self.apps(), ".json").into_iter();
        let read = |n: String| AppRecord::read(&n, &keep::bytes(&self.apps().join(&n)).ok()?);
        let mut out: Vec<AppRecord> = names.filter_map(read).collect();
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
        let file = AppRecord::file_name(&r.app.id);
        let path = self.apps().join(&file);
        let parse = |b: &[u8]| AppRecord::read(&file, b);
        match keep::read(&path, parse) {
            Kept::Good(mut old) => {
                if old.origin != residue_core::app::RecordOrigin::InstallRecording {
                    old.only_seen();
                }
                // An uninstall that waits for its end still does.
                let waits = !old.doubted
                    && matches!(
                        old.state,
                        RecordState::Uninstalling | RecordState::AwaitingRestart { .. }
                    );
                if waits && r.state == RecordState::Installed {
                    r.state = old.state.clone();
                }
                r.take_over(old);
            }
            Kept::Busy(e) => return Err(e),
            Kept::Missing | Kept::Damaged => {}
        }
        self.write(&file, &r)
    }

    fn write(&self, file: &str, r: &AppRecord) -> io::Result<()> {
        let bytes = serde_json::to_vec(r)?;
        keep::write(&self.apps().join(file), &bytes, |b| {
            AppRecord::read(file, b).is_some()
        })?;
        AppRecord::seal(file, &bytes);
        Ok(())
    }

    /// Notes that someone has looked at a recording that was made on its own.
    pub fn mark_seen(&self, id: &str) -> io::Result<()> {
        let file = AppRecord::file_name(id);
        let path = self.apps().join(&file);
        let parse = |b: &[u8]| AppRecord::read(&file, b);
        let Kept::Good(mut r) = keep::read(&path, parse) else {
            return Ok(());
        };
        if !r.unseen {
            return Ok(());
        }
        r.unseen = false;
        self.write(&file, &r)
    }

    /// Deletes a record. Nothing the app made is touched.
    pub fn delete(&self, id: &str) -> io::Result<()> {
        let file = AppRecord::file_name(id);
        keep::forget(&self.apps().join(&file))?;
        AppRecord::forget_seal(&file);
        Ok(())
    }
}
