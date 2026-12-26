//! Owner history: which installed app used which folder, remembered between
//! scans on this PC only. When the app is later uninstalled and the folder stays,
//! the folder is no longer a mere hint: Residue knows whose it was.
//!
//! Stored as JSON in Residue's own data folder. Nothing leaves the PC.

use serde::{Deserialize, Serialize};

/// Bump when the meaning of a field changes (see CONTRIBUTING.md, Format versions).
pub const HISTORY_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnerHistory {
    pub version: u32,
    pub owners: Vec<Owned>,
}

/// One folder and the installed app that used it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Owned {
    /// Folder path, as found.
    pub path: String,
    /// App name, as cleaned for display.
    pub app: String,
    /// Date (YYYY-MM-DD) the app was last seen installed while using the folder.
    pub last_seen: String,
    /// Only the beginning of the folder's name is the app's, so it can be another's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_longer_name: bool,
}

impl Default for OwnerHistory {
    fn default() -> Self {
        Self::new()
    }
}

impl OwnerHistory {
    pub fn new() -> Self {
        OwnerHistory {
            version: HISTORY_VERSION,
            owners: Vec::new(),
        }
    }

    /// Reads a stored history, or starts fresh when it is missing, unreadable or
    /// from another format version.
    pub fn from_json(text: &str) -> Self {
        Self::parse(text.as_bytes()).unwrap_or_default()
    }

    /// `None` for something that isn't a history this version understands.
    pub fn parse(text: &[u8]) -> Option<Self> {
        serde_json::from_slice::<OwnerHistory>(text)
            .ok()
            .filter(|h| h.version == HISTORY_VERSION)
    }

    pub fn owner_of(&self, path: &str) -> Option<&Owned> {
        let p = crate::paths::normalize(path);
        self.owners
            .iter()
            .find(|o| crate::paths::normalize(&o.path) == p)
    }

    /// Records that `app` uses `path` today, replacing any older record.
    pub fn record(&mut self, path: &str, app: &str, today: &str, by_longer_name: bool) {
        let p = crate::paths::normalize(path);
        self.owners
            .retain(|o| crate::paths::normalize(&o.path) != p);
        self.owners.push(Owned {
            path: path.to_string(),
            app: app.to_string(),
            last_seen: today.to_string(),
            by_longer_name,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_version() {
        let mut h = OwnerHistory::new();
        h.record(r"C:\Program Files\Tool", "Tool", "2026-12-01", true);
        h.record(r"c:\program files\tool\", "Tool Pro", "2026-12-26", false);
        assert_eq!(h.owners.len(), 1);
        assert_eq!(
            h.owner_of(r"C:\PROGRAM FILES\TOOL").unwrap().app,
            "Tool Pro"
        );
        assert!(!h.owners[0].by_longer_name);
        let back = OwnerHistory::from_json(&serde_json::to_string(&h).unwrap());
        assert_eq!(back, h);
        assert!(OwnerHistory::from_json(r#"{"version":99,"owners":[]}"#)
            .owners
            .is_empty());
        assert_eq!(OwnerHistory::from_json("not json").version, HISTORY_VERSION);
    }
}
