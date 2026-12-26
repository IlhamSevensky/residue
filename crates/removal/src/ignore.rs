//! Items the user chose to ignore. They are left out of the results until the
//! user shows them again.

use std::path::{Path, PathBuf};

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
}

impl IgnoreList {
    /// Reads the list. A missing or unreadable one is empty: then more is shown,
    /// never less.
    pub fn load(path: &Path) -> Self {
        let mut list = std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice::<IgnoreList>(&b).ok())
            .filter(|l| l.version == IGNORE_VERSION)
            .unwrap_or(IgnoreList {
                version: IGNORE_VERSION,
                items: Vec::new(),
                path: PathBuf::new(),
            });
        list.path = path.to_path_buf();
        list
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
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let temp = self.path.with_extension("tmp");
        std::fs::write(&temp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(&temp, &self.path)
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
        std::fs::write(&path, "nonsense").unwrap();
        assert!(IgnoreList::load(&path).items.is_empty());
        std::fs::remove_file(&path).unwrap();
    }
}
