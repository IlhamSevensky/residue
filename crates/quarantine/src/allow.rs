//! What removal and restore may touch at all. The protected rules in
//! `residue-core` say what is forbidden; this list says what is allowed, and
//! anything not on it is refused. Both are asked, before a removal and again
//! before a restore.

use residue_core::app::same_target;
use residue_core::paths::{is_judgeable, is_within, normalize, parent};
use residue_core::protect::{self, ProtectedRoots, CLASSES_NEVER};
use residue_core::{Hive, Target};

use crate::ops::OpError;

/// The places leftovers are found in on this PC.
#[derive(Debug, Clone, Default)]
pub struct AllowList {
    pub protected: ProtectedRoots,
    /// Folders whose direct subfolders may be removed: Program Files, ProgramData,
    /// the AppData folders and the Store app data folder.
    pub folder_parents: Vec<String>,
    /// Folders that hold shortcuts: Start menu, desktop, Startup.
    pub shortcut_roots: Vec<String>,
    /// How far this one job may reach.
    pub reach: Reach,
}

/// What the allow-list adds for one job.
#[derive(Debug, Clone, Default)]
pub enum Reach {
    /// The leftovers a normal scan finds.
    #[default]
    Scan,
    /// What the record of one uninstalled app names: also its folder inside a
    /// maker's folder, and its settings.
    App(Vec<Target>),
    /// Putting back whatever may have been removed in either way.
    Restore,
}

impl AllowList {
    pub fn check(&self, target: &Target) -> Result<(), OpError> {
        let no = |why: &str| Err(OpError::Refused(why.to_string()));
        if let Some(why) = protect::check(target, &self.protected) {
            return Err(OpError::Refused(format!("Protected: {why}.")));
        }
        let named = match &self.reach {
            Reach::Scan => false,
            Reach::App(own) => own.iter().any(|t| same_target(t, target)),
            Reach::Restore => true,
        };
        match target {
            Target::Folder { path } => {
                let is_root = |p: &str| {
                    let p = normalize(p);
                    self.folder_parents.iter().any(|r| normalize(r) == p)
                };
                let up = parent(path).filter(|_| is_judgeable(path));
                let direct = up.as_deref().is_some_and(is_root);
                let deeper = up.and_then(|p| parent(&p)).as_deref().is_some_and(is_root);
                if direct || (named && deeper) {
                    Ok(())
                } else {
                    no("Not in a folder where apps keep their data.")
                }
            }
            Target::Shortcut { path } => {
                let lnk = normalize(path).ends_with(".lnk");
                if lnk
                    && is_judgeable(path)
                    && self.shortcut_roots.iter().any(|r| is_within(path, r))
                {
                    Ok(())
                } else {
                    no("Not a Start menu, desktop or Startup shortcut.")
                }
            }
            Target::File { .. } => no("Single files are not removed."),
            Target::RegKey { hive, key, .. } => {
                if key_allowed(*hive, key) || (named && is_settings(*hive, key)) {
                    Ok(())
                } else {
                    no("Settings keys can only be viewed in this version.")
                }
            }
            Target::RegValue { key, .. } => {
                let k = normalize(key);
                let known = [
                    r"\currentversion\run",
                    r"\currentversion\runonce",
                    r"\currentversion\shareddlls",
                    r"\windows nt\currentversion\fonts",
                ];
                if known.iter().any(|e| k.ends_with(e)) {
                    Ok(())
                } else {
                    no("Not a startup, shared file or font entry.")
                }
            }
            Target::Service { name } => {
                let plain = !name.is_empty()
                    && name.len() <= 256
                    && !name.contains(['\\', '/'])
                    && !name.chars().any(char::is_control);
                if plain {
                    Ok(())
                } else {
                    no("Not a service name.")
                }
            }
            Target::Task { path } => {
                if path.starts_with('\\') && !path.contains("..") && path.len() > 1 {
                    Ok(())
                } else {
                    no("Not a task path.")
                }
            }
        }
    }
}

/// An app's own settings: directly in HKCU\Software, or in its maker's key.
fn is_settings(hive: Hive, key: &str) -> bool {
    let k = normalize(key);
    let parts: Vec<&str> = k.split('\\').collect();
    hive == Hive::CurrentUser
        && matches!(parts.as_slice(), ["software", top] | ["software", top, _]
            if !["classes", "microsoft", "policies", "wow6432node"].contains(top))
}

/// Installed apps entries, App Paths, "Open with" and a user's file types.
fn key_allowed(hive: Hive, key: &str) -> bool {
    let k = normalize(key);
    let parts: Vec<&str> = k
        .split('\\')
        .filter(|s| !s.is_empty() && *s != "wow6432node")
        .collect();
    match parts.as_slice() {
        ["software", "microsoft", "windows", "currentversion", "uninstall" | "app paths", _] => {
            true
        }
        ["software", "classes", "applications", _] => true,
        ["software", "classes", name] => {
            hive == Hive::CurrentUser && !name.starts_with('.') && !CLASSES_NEVER.contains(name)
        }
        _ => false,
    }
}
