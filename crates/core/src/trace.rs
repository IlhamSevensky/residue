//! What Windows reports while an installation is recorded: which process made,
//! renamed or deleted what. Plain data, so the rules that read it can be tested
//! anywhere; `residue-winsys` turns Windows' own events into this.

use serde::{Deserialize, Serialize};

use crate::model::{Hive, RegView};

/// A registry key, with its path as Registry Editor shows it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Key {
    pub hive: Hive,
    pub path: String,
}

impl Key {
    /// The view the key belongs to, from its path.
    pub fn view(&self) -> RegView {
        let p = self.path.to_lowercase();
        if p.split('\\').any(|s| s == "wow6432node") {
            RegView::Wow32
        } else {
            RegView::Native64
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    /// The process itself started.
    Started {
        parent: u32,
        image: String,
    },
    Ended,
    Created {
        path: String,
        folder: bool,
    },
    /// `from` is not always known.
    Renamed {
        from: Option<String>,
        to: String,
    },
    Deleted {
        path: String,
    },
    KeyCreated {
        key: Key,
    },
    KeyDeleted {
        key: Key,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub pid: u32,
    pub change: Change,
}
