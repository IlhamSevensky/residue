//! Read-only Windows implementation of [`SystemView`](residue_core::system::SystemView).
//!
//! Every call here only reads: registry values, the Windows Installer product
//! list, file attributes and drive types. Nothing is written or deleted.

use residue_core::protect::ProtectedRoots;

#[cfg(windows)]
mod programs;
#[cfg(windows)]
mod store;
#[cfg(windows)]
pub mod trace;
#[cfg(windows)]
mod windows_view;
#[cfg(windows)]
pub use programs::{booted_at, processes, running as running_programs};
#[cfg(windows)]
pub use windows_view::{folder_facts, WindowsView};

/// Protected folders for this machine, from the standard environment variables.
///
/// Milestone 1a uses the environment; the full known-folder list
/// (`IKnownFolderManager`) is added with the folder detectors.
pub fn protected_roots(env: &dyn Fn(&str) -> Option<String>) -> ProtectedRoots {
    let mut never_inside = Vec::new();
    let mut never_exact = Vec::new();
    for v in ["SystemRoot", "windir"] {
        if let Some(p) = env(v) {
            never_inside.push(p);
        }
    }
    for v in [
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramW6432",
        "CommonProgramFiles",
        "CommonProgramFiles(x86)",
        "CommonProgramW6432",
        "ProgramData",
        "ALLUSERSPROFILE",
        "PUBLIC",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "TEMP",
        "TMP",
        "OneDrive",
    ] {
        if let Some(p) = env(v) {
            never_exact.push(p);
        }
    }
    if let Some(profile) = env("USERPROFILE") {
        for sub in [
            "AppData",
            r"AppData\LocalLow",
            "Desktop",
            "Documents",
            "Downloads",
            "Pictures",
            "Music",
            "Videos",
            "Saved Games",
        ] {
            never_exact.push(format!(r"{profile}\{sub}"));
        }
        if let Some(users) = residue_core::paths::parent(&profile) {
            never_exact.push(users);
        }
    }
    if let Some(drive) = env("SystemDrive") {
        never_exact.push(format!(r"{drive}\"));
    }
    ProtectedRoots {
        never_inside,
        never_exact,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roots_from_env() {
        let env = |n: &str| match n {
            "SystemRoot" => Some(r"C:\Windows".to_string()),
            "USERPROFILE" => Some(r"C:\Users\ilham".to_string()),
            "ProgramFiles" => Some(r"C:\Program Files".to_string()),
            _ => None,
        };
        let r = protected_roots(&env);
        assert_eq!(r.never_inside, vec![r"C:\Windows".to_string()]);
        assert!(r.never_exact.contains(&r"C:\Users".to_string()));
        assert!(r
            .never_exact
            .contains(&r"C:\Users\ilham\AppData\LocalLow".to_string()));
    }
}
