//! Protected rules. A protected finding is shown with its reason but can never
//! be selected. Phase 2 runs the same checks again right before removal.

use crate::model::{Hive, Target};
use crate::paths::{is_judgeable, is_within, normalize};

/// Folders that are never offered, and nothing above them. Filled from the
/// machine (Windows folder, Program Files roots, known folders) by the caller.
#[derive(Debug, Clone, Default)]
pub struct ProtectedRoots {
    /// Never offered, and nothing inside them either.
    pub never_inside: Vec<String>,
    /// Never offered themselves (or anything above them), but things inside may be.
    pub never_exact: Vec<String>,
}

/// Folder names that are never offered wherever they are (from BCU's list).
const NEVER_NAMES: [&str; 22] = [
    "microsoft",
    "microsoft games",
    "temp",
    "programs",
    "common",
    "common files",
    "clients",
    "downloads",
    "desktop",
    "internet explorer",
    "windows",
    "windows nt",
    "windows defender",
    "windows mail",
    "windows media player",
    "uninstall information",
    "reference assemblies",
    "installshield installation information",
    "installer",
    "winsxs",
    "windowsapps",
    "directx",
];

/// Top-level keys under SOFTWARE that are never offered.
const NEVER_KEYS: [&str; 6] = [
    "microsoft",
    "classes",
    "policies",
    "clients",
    "registeredapplications",
    "wow6432node",
];

/// Keys directly under Software\Classes that are Windows' own, not file types.
pub const CLASSES_NEVER: [&str; 16] = [
    "*",
    "allfilesystemobjects",
    "appid",
    "applications",
    "clsid",
    "directory",
    "drive",
    "folder",
    "interface",
    "local settings",
    "mime",
    "protocols",
    "systemfileassociations",
    "typelib",
    "wow6432node",
    "unknown",
];

/// More keys under HKCU\Software that Windows itself keeps.
const HKCU_NEVER_KEYS: [&str; 1] = ["appdatalow"];

/// Returns the reason the target is protected, or `None`.
pub fn check(target: &Target, roots: &ProtectedRoots) -> Option<String> {
    match target {
        Target::File { path } | Target::Folder { path } | Target::Shortcut { path } => {
            check_path(path, roots)
        }
        Target::RegKey { hive, key, .. } => check_key(*hive, key, None),
        Target::RegValue {
            hive, key, name, ..
        } => check_key(*hive, key, Some(name)),
        Target::Service { name } => {
            (name.trim().is_empty()).then(|| "Service has no name".to_string())
        }
        Target::Task { path } => {
            is_within(path, r"\Microsoft").then(|| "Windows' own scheduled task".to_string())
        }
    }
}

fn check_path(path: &str, roots: &ProtectedRoots) -> Option<String> {
    if !is_judgeable(path) {
        return Some("Not a full local path".into());
    }
    let p = normalize(path);
    if p.len() <= 3 {
        return Some("A drive root".into());
    }
    for r in &roots.never_inside {
        if is_within(&p, r) {
            return Some(format!("Inside a protected folder ({r})"));
        }
    }
    for r in roots.never_exact.iter().chain(roots.never_inside.iter()) {
        // The path itself, or anything above a protected folder.
        if is_within(r, &p) {
            return Some(format!("Holds or is a protected folder ({r})"));
        }
    }
    let name = crate::paths::file_name(&p);
    if NEVER_NAMES.contains(&name) {
        return Some(format!("Folder name \"{name}\" is never removed"));
    }
    None
}

fn check_key(hive: Hive, key: &str, value: Option<&str>) -> Option<String> {
    let k = normalize(key);
    let parts: Vec<&str> = k.split('\\').filter(|s| !s.is_empty()).collect();
    if parts.first() != Some(&"software") {
        return Some("Outside the SOFTWARE key".into());
    }
    // Fold WOW6432Node so one rule covers both views.
    let rest: Vec<&str> = parts[1..]
        .iter()
        .copied()
        .filter(|p| *p != "wow6432node")
        .collect();
    let Some(top) = rest.first() else {
        return Some("The SOFTWARE key itself".into());
    };
    let is_run = k.ends_with(r"\currentversion\run") || k.ends_with(r"\currentversion\runonce");
    let is_uninstall_entry = rest.len() == 5 && k.contains(r"\currentversion\uninstall\");
    let is_app_paths_entry = rest.len() == 5 && k.contains(r"\currentversion\app paths\");
    let is_shared_dlls = k.ends_with(r"\currentversion\shareddlls");
    let is_fonts = k.ends_with(r"\windows nt\currentversion\fonts");
    // HKCU Software\Classes\<ProgID>: a file type a user's app registered. Keys
    // Windows itself keeps there are refused by name.
    let is_user_file_type = hive == Hive::CurrentUser
        && rest.len() == 2
        && rest[0] == "classes"
        && !rest[1].starts_with('.')
        && !CLASSES_NEVER.contains(&rest[1]);
    // Software\Classes\Applications\<program>: the "Open with" entry of one program.
    let is_open_with_entry = rest.len() == 3 && rest[0] == "classes" && rest[1] == "applications";
    match value {
        Some(_) if is_run || is_shared_dlls || is_fonts => None,
        Some(_) => {
            Some("Only startup values and shared-file counters may be removed one by one".into())
        }
        None if is_uninstall_entry
            || is_app_paths_entry
            || is_open_with_entry
            || is_user_file_type =>
        {
            None
        }
        None if NEVER_KEYS.contains(top) || HKCU_NEVER_KEYS.contains(top) => {
            Some(format!("Shared key ({top})"))
        }
        // A whole vendor key is only offered for the current user; machine-wide
        // vendor keys are left to phase 2 rules.
        None if rest.len() < 2 && hive != Hive::CurrentUser => {
            Some("A top-level vendor key; checked by phase 2 rules".into())
        }
        None => None,
    }
}

/// The hive must be HKLM or HKCU; the model already only allows those two.
pub fn hive_allowed(_h: Hive) -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::RegView;

    fn roots() -> ProtectedRoots {
        ProtectedRoots {
            never_inside: vec![r"C:\Windows".into()],
            never_exact: vec![
                r"C:\Program Files".into(),
                r"C:\Users\ilham\AppData\Roaming".into(),
            ],
        }
    }

    #[test]
    fn paths() {
        let r = roots();
        assert!(check_path(r"C:\Windows\System32\x.dll", &r).is_some());
        assert!(check_path(r"C:\Program Files", &r).is_some());
        assert!(check_path(r"C:\", &r).is_some());
        assert!(
            check_path(r"C:\Users", &r).is_some(),
            "above a protected folder"
        );
        assert!(
            check_path(r"C:\Users\ilham\AppData\Roaming\Microsoft", &r).is_some(),
            "name rule"
        );
        assert!(check_path(r"C:\Program Files\OldTool", &r).is_none());
        assert!(check_path(r"\\server\share\x", &r).is_some());
    }

    #[test]
    fn keys() {
        let run = Target::RegValue {
            hive: Hive::CurrentUser,
            view: RegView::Native64,
            key: r"Software\Microsoft\Windows\CurrentVersion\Run".into(),
            name: "OldTool".into(),
        };
        assert!(check(&run, &roots()).is_none());
        let other_value = Target::RegValue {
            hive: Hive::CurrentUser,
            view: RegView::Native64,
            key: r"Software\Vendor".into(),
            name: "X".into(),
        };
        assert!(check(&other_value, &roots()).is_some());
        let un = Target::RegKey {
            hive: Hive::LocalMachine,
            view: RegView::Wow32,
            key: r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\{A31F09C2-1111-2222-3333-444455556666}".into(),
        };
        assert!(check(&un, &roots()).is_none());
        let ms = Target::RegKey {
            hive: Hive::LocalMachine,
            view: RegView::Native64,
            key: r"SOFTWARE\Microsoft".into(),
        };
        assert!(check(&ms, &roots()).is_some());
        let uninstall_root = Target::RegKey {
            hive: Hive::LocalMachine,
            view: RegView::Native64,
            key: r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall".into(),
        };
        assert!(check(&uninstall_root, &roots()).is_some());
        let vendor = |hive| Target::RegKey {
            hive,
            view: RegView::Native64,
            key: r"Software\OldVendor".into(),
        };
        assert!(check(&vendor(Hive::CurrentUser), &roots()).is_none());
        assert!(check(&vendor(Hive::LocalMachine), &roots()).is_some());
        let low = Target::RegKey {
            hive: Hive::CurrentUser,
            view: RegView::Native64,
            key: r"Software\AppDataLow".into(),
        };
        assert!(check(&low, &roots()).is_some());
    }

    #[test]
    fn tasks() {
        assert!(check(
            &Target::Task {
                path: r"\Microsoft\Windows\Defrag\ScheduledDefrag".into()
            },
            &roots()
        )
        .is_some());
        assert!(check(
            &Target::Task {
                path: r"\HarborVPN\UpdateCheck".into()
            },
            &roots()
        )
        .is_none());
    }
}
