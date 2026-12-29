//! Owner history: which installed app used which folder, remembered between
//! scans on this PC only. When the app is later uninstalled and the folder stays,
//! the folder is no longer a mere hint: Residue knows whose it was.
//!
//! Stored as JSON in Residue's own data folder. Nothing leaves the PC. A program of the
//! person's can write that file too, so each saved history is sealed as Residue's own (a
//! fingerprint kept where only administrators can write). A history that isn't sealed, or was
//! changed, is only a hint: it never raises a folder's verdict. See [`crate::app::Seals`].

use serde::{Deserialize, Serialize};

/// Bump when the meaning of a field changes (see CONTRIBUTING.md, Format versions).
pub const HISTORY_VERSION: u32 = 1;

#[derive(Debug, Clone, Eq, Serialize, Deserialize)]
pub struct OwnerHistory {
    pub version: u32,
    pub owners: Vec<Owned>,
    /// Whether the file was sealed as Residue's own (see [`crate::app::blob_is_ours`]). A
    /// program of the person's can write this file, so an unsealed history is only a hint and
    /// never raises a folder's verdict. Runtime only: not stored and not part of the data.
    #[serde(skip)]
    pub trusted: bool,
}

impl PartialEq for OwnerHistory {
    fn eq(&self, other: &Self) -> bool {
        self.version == other.version && self.owners == other.owners
    }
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
    /// The same with its time, RFC 3339. Missing in what older versions wrote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen_at: Option<String>,
    /// Only the beginning of the folder's name is the app's, so it can be another's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_longer_name: bool,
}

impl Owned {
    /// When the app was last seen, RFC 3339. The end of the day when only the day is known.
    pub fn seen(&self) -> String {
        let day = || format!("{}T23:59:59Z", self.last_seen);
        self.seen_at.clone().unwrap_or_else(day)
    }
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
            trusted: false,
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

    /// Records that `app` uses `path` at `now` (RFC 3339), replacing any older record.
    pub fn record(&mut self, path: &str, app: &str, now: &str, by_longer_name: bool) {
        let p = crate::paths::normalize(path);
        self.owners
            .retain(|o| crate::paths::normalize(&o.path) != p);
        self.owners.push(Owned {
            path: path.to_string(),
            app: app.to_string(),
            last_seen: now.chars().take(10).collect(),
            seen_at: (now.len() > 10).then(|| now.to_string()),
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
