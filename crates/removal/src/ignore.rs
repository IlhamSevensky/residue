//! Items the user chose to ignore. They are left out of the results until the
//! user shows them again.

use std::path::{Path, PathBuf};

use residue_core::keep::{self, Kept};
use residue_core::Target;
use serde::{Deserialize, Serialize};

pub const IGNORE_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ignored {
    pub target: Target,
    pub app: String,
    pub since: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IgnoreList {
    pub version: u32,
    pub items: Vec<Ignored>,
    #[serde(skip)]
    path: PathBuf,
    /// Something holds the file, so what is in it must not be written over.
    #[serde(skip)]
    held: bool,
}

impl IgnoreList {
    fn parse(text: &[u8]) -> Option<Self> {
        serde_json::from_slice::<IgnoreList>(text)
            .ok()
            .filter(|l| l.version == IGNORE_VERSION)
    }

    /// Reads the list. A missing or unreadable one is empty: then more is shown,
    /// never less.
    pub fn load(path: &Path) -> Self {
        let (list, held) = match keep::read(path, Self::parse) {
            Kept::Good(l) => (Some(l), false),
            Kept::Busy(_) => (None, true),
            Kept::Missing | Kept::Damaged => (None, false),
        };
        IgnoreList {
            version: IGNORE_VERSION,
            items: list.map(|l| l.items).unwrap_or_default(),
            path: path.to_path_buf(),
            held,
        }
    }

    pub fn contains(&self, t: &Target) -> bool {
        self.items.iter().any(|i| i.target == *t)
    }

    pub fn add(&mut self, target: &Target, app: &str) -> std::io::Result<()> {
        if !self.contains(target) {
            self.items.push(Ignored {
                target: target.clone(),
                app: app.to_string(),
                since: residue_core::time::rfc3339(std::time::SystemTime::now()),
            });
        }
        self.save()
    }

    pub fn remove(&mut self, target: &Target) -> std::io::Result<()> {
        self.items.retain(|i| i.target != *target);
        self.save()
    }

    fn save(&self) -> std::io::Result<()> {
        if self.held {
            return Err(std::io::Error::other(
                "The list is open in another program. Try again.",
            ));
        }
        keep::write(&self.path, &serde_json::to_vec_pretty(self)?, |b| {
            Self::parse(b).is_some()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_and_forgets() {
        let path = std::env::temp_dir().join(format!("residue-ignore-{}.json", std::process::id()));
        let t = Target::Folder {
            path: r"C:\X\Kept".into(),
        };
        let mut l = IgnoreList::load(&path);
        assert!(!l.contains(&t));
        l.add(&t, "Kept").unwrap();
        l.add(&t, "Kept").unwrap();
        let mut l = IgnoreList::load(&path);
        assert_eq!(l.items.len(), 1);
        l.remove(&t).unwrap();
        assert!(!IgnoreList::load(&path).contains(&t));
        // A damaged list costs only the last change.
        std::fs::write(&path, "nonsense").unwrap();
        assert_eq!(IgnoreList::load(&path).items.len(), 1);
        keep::forget(&path).unwrap();
        assert!(IgnoreList::load(&path).items.is_empty());
    }
}
