//! What Windows reports while an installation is recorded: which process made,
//! renamed or deleted what. Plain data, so the rules that read it can be tested
//! anywhere; `residue-winsys` turns Windows' own events into this.

use serde::{Deserialize, Serialize};

use crate::model::{Hive, RegView};
use crate::paths::is_someone_elses;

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

/// What happened to a key of which only the end of the name is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyChange {
    Created,
    Deleted,
    /// As in [`Change::KeyReopened`].
    Reopened,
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
    /// A program asked for a new key, and it was there already. Setups do that with
    /// their app's line in Installed apps, so it tells that an app is being updated.
    KeyReopened {
        key: Key,
    },
    /// The program had opened the key above before anyone listened, so only the end of
    /// the name is known, such as `Software\Zephyr`: not whether it is one person's or
    /// the whole PC's.
    KeyEnd {
        what: KeyChange,
        end: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub pid: u32,
    /// Milliseconds since 1970.
    pub at: u64,
    pub change: Change,
    /// Whose it is, as Windows' own identifier, where Windows says so: who started the
    /// program, or whose settings the key is in.
    pub person: Option<String>,
    /// The Windows session that a started program belongs to.
    pub session: Option<u32>,
    /// The program that starts another one said so itself. Any program can report a start,
    /// but not in the name of another.
    pub by_starter: bool,
}

impl Event {
    pub fn new(pid: u32, change: Change) -> Self {
        Event {
            pid,
            at: 0,
            change,
            person: None,
            session: None,
            by_starter: false,
        }
    }
}

impl Event {
    /// Whether it is about a file or folder of a person other than the one with this
    /// profile.
    pub fn names_someone_elses(&self, profile: &str) -> bool {
        let named: [Option<&String>; 2] = match &self.change {
            Change::Created { path, .. } | Change::Deleted { path } => [Some(path), None],
            Change::Renamed { from, to } => [from.as_ref(), Some(to)],
            _ => [None, None],
        };
        let mut named = named.iter().flatten();
        named.any(|p| is_someone_elses(p, profile))
    }
}

/// Whether an identifier is a person's: a local, domain or Microsoft Entra account, not
/// one of Windows' own or a service's.
pub fn is_person(sid: &str) -> bool {
    let plain = sid.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    let s = sid.to_ascii_uppercase();
    plain && sid.len() < 190 && (s.starts_with("S-1-5-21-") || s.starts_with("S-1-12-1-"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_about_other_people() {
        let says = |change| Event::new(1, change).names_someone_elses(r"C:\Users\Ann");
        let made = |path: &str| Change::Created {
            path: path.into(),
            folder: false,
        };
        assert!(says(made(r"C:\Users\Bob\Documents\plan.docx")));
        assert!(says(Change::Renamed {
            from: Some(r"C:\Users\Bob\a.txt".into()),
            to: r"C:\Users\Ann\a.txt".into(),
        }));
        for own in [
            r"C:\Users\Ann\a.txt",
            r"C:\Users\Public\Desktop\Orbit.lnk",
            r"C:\Program Files\Orbit\orbit.exe",
        ] {
            assert!(!says(made(own)), "{own}");
        }
        assert!(!says(Change::Ended));
    }

    #[test]
    fn people_and_windows_own_accounts() {
        assert!(is_person("S-1-5-21-1-2-3-1001"));
        assert!(is_person("s-1-12-1-7-8-9-10"));
        for other in ["S-1-5-18", "S-1-5-80-1-2", ".DEFAULT", "S-1-5-21-1\\x", ""] {
            assert!(!is_person(other), "{other}");
        }
    }
}
