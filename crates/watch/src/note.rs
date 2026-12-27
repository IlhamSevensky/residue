//! What the service writes down about one installation, and leaves for Residue. The file
//! holds only what that installation made: names, and which of its programs made them.

use std::collections::BTreeSet;

use residue_core::trace::{is_person, Key};
use serde::{Deserialize, Serialize};

use crate::ledger::Ledger;

pub const NOTE_VERSION: u32 = 1;

/// A bigger file is not one of ours.
pub const MAX_NOTE: u64 = 64 * 1024 * 1024;

/// Notes that nobody has picked up for this long are deleted.
pub const KEPT_DAYS: u32 = 90;

/// How far it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    /// The setup runs.
    Installing,
    /// The app is installed. Its first opening is still waited for.
    Installed,
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// An installation, or an update of an installed app.
    Setup,
    /// An app was opened for the first time, some time after its installation.
    Opening,
}

/// Why something may be missing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Gap {
    /// Windows restarted in the middle.
    Restart,
    /// The service itself was stopped for a while.
    Stopped,
    /// The setup never ended.
    TooLong,
}

/// An app's line in Installed apps that the installation made or asked for again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// `None` when only the end of its name is known.
    pub key: Option<Key>,
    /// The path of the key, or its end.
    pub path: String,
    /// It was there before, so this was an update.
    pub was_there: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    pub version: u32,
    /// Also the name of the file.
    pub id: String,
    pub kind: Kind,
    pub stage: Stage,
    /// Whose installation it is, as Windows' own identifier.
    pub person: Option<String>,
    /// Milliseconds since 1970.
    pub started: u64,
    pub finished: u64,
    /// From when on everything was listened to. The setup had started a moment before.
    pub heard_from: u64,
    /// Full path of the setup, or of the app that was opened.
    pub setup: String,
    /// Its place in the ledger.
    pub setup_process: usize,
    pub ledger: Ledger,
    pub entries: Vec<Entry>,
    /// Reports that Windows had to drop.
    pub lost: u32,
    pub gaps: BTreeSet<Gap>,
    /// When Windows had started, to tell a restart from a pause.
    pub booted_at: String,
    #[serde(default)]
    pub up_seconds: Option<u64>,
}

impl Note {
    /// Reads a file of the service. It runs with few rights, but still: whatever could
    /// write there could write anything, so nothing in it is taken on trust.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let mut n: Note = serde_json::from_slice(bytes).ok()?;
        n.ledger.keep_local();
        n.makes_sense().then_some(n)
    }

    fn makes_sense(&self) -> bool {
        self.version == NOTE_VERSION
            && valid_id(&self.id)
            && self.person.as_deref().is_none_or(is_person)
            && self.setup_process < self.ledger.procs.len()
            && self.ledger.holds_together()
            && self.started <= self.finished
            && self.entries.len() < 1000
    }

    pub fn file_name(id: &str) -> String {
        format!("{id}.json")
    }
}

/// Sixteen digits, so the id can be a file's name.
pub fn valid_id(id: &str) -> bool {
    let digit = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
    id.len() == 16 && id.bytes().all(digit)
}

/// An app that wasn't opened yet when its recording ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unopened {
    pub folders: Vec<String>,
    pub person: Option<String>,
    pub entries: Vec<Entry>,
    /// Milliseconds since 1970.
    pub since: u64,
}

/// What the service says about itself, for Residue to show.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Health {
    /// When it began to listen, in milliseconds since 1970; `None` when it can't.
    pub listens_since: Option<u64>,
    /// What Windows said when it couldn't.
    pub trouble: Option<i32>,
}
