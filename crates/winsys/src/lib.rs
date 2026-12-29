//! Read-only Windows implementation of [`SystemView`](residue_core::system::SystemView).
//!
//! Every call here only reads: registry values, the Windows Installer product
//! list, file attributes and drive types. Nothing is written or deleted.

use residue_core::protect::ProtectedRoots;

#[cfg(windows)]
pub mod drives;
#[cfg(windows)]
pub mod link;
#[cfg(windows)]
mod listed;
#[cfg(windows)]
mod open_files;
#[cfg(windows)]
pub mod places;
#[cfg(windows)]
mod programs;
#[cfg(windows)]
pub mod rights;
#[cfg(windows)]
pub mod service;
#[cfg(windows)]
pub mod short;
#[cfg(windows)]
mod store;
#[cfg(windows)]
pub mod trace;
#[cfg(windows)]
mod windows_view;
#[cfg(windows)]
pub use listed::Listed;
#[cfg(windows)]
pub use open_files::who_has_open;
#[cfg(windows)]
pub use programs::{
    awake, booted_at, processes, restarted_since, running as running_programs, sessions, started,
    uptime, windows_version,
};
#[cfg(windows)]
pub use rights::own_rights;
#[cfg(windows)]
pub use store::msi_files_where;
#[cfg(windows)]
pub use windows_view::inbox::create as create_inbox;
#[cfg(windows)]
pub use windows_view::{folder_facts, WindowsView};

/// A product code as Windows Installer writes it in key names (`00295841239F2164...`),
/// as the code itself: `{14859200-F932-4612-...}`.
pub fn unpack_code(packed: &str) -> Option<String> {
    let p: Vec<char> = packed.to_uppercase().chars().collect();
    if p.len() != 32 || !p.iter().all(char::is_ascii_hexdigit) {
        return None;
    }
    let back = |r: std::ops::Range<usize>| p[r].iter().rev().collect::<String>();
    let mut out = format!("{{{}-{}-{}-", back(0..8), back(8..12), back(12..16));
    for i in (16..32).step_by(2) {
        if i == 20 {
            out.push('-');
        }
        out.push(p[i + 1]);
        out.push(p[i]);
    }
    out.push('}');
    Some(out)
}

/// The folders of all people but the one with this profile, and what is next to them.
fn other_profiles(own: &str) -> Vec<String> {
    use residue_core::paths::{expand_env, is_within, normalize, parent};
    const LIST: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList";
    let mut all = Vec::new();
    let list = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE).open_subkey(LIST);
    if let Ok(list) = list {
        let ones = list.keys().flatten();
        let path = |sid: String| {
            list.open_subkey(sid)?
                .get_value::<String, _>("ProfileImagePath")
        };
        all.extend(ones.filter_map(|sid| path(sid).ok()));
        all.extend(list.get_value::<String, _>("Default"));
    }
    if let Some(up) = parent(own) {
        let there = std::fs::read_dir(up).into_iter().flatten().flatten();
        all.extend(there.map(|e| e.path().to_string_lossy().into_owned()));
    }
    let public = places::folder("PUBLIC").unwrap_or_default();
    all.iter_mut()
        .for_each(|p| *p = expand_env(p, &places::variable_for_all));
    // The person's own, or one above it.
    all.retain(|p| p.len() > 3 && !is_within(own, p) && normalize(p) != normalize(&public));
    all
}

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
    if let Some(profile) = env("USERPROFILE") {
        never_inside.extend(other_profiles(&profile));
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

    /// Any program can tell Windows that this person's AppData is `C:\Users`.
    #[test]
    fn nothing_in_another_persons_folder_is_offered() {
        let roots = protected_roots(&places::variable);
        let inside = |p: &str| {
            let is_in = |r: &String| residue_core::paths::is_within(p, r);
            roots.never_inside.iter().any(is_in)
        };
        let own = places::folder("USERPROFILE").unwrap();
        let up = residue_core::paths::parent(&own).unwrap();
        assert!(inside(&format!(r"{up}\Default")) && inside(&format!(r"{up}\Default\AppData")));
        assert!(!inside(&own) && !inside(&format!(r"{own}\AppData\Local\Zephyr")));
        assert!(!inside(&format!(r"{up}\Public\Zephyr")));
    }

    #[test]
    fn product_codes() {
        assert_eq!(
            unpack_code("009CB3389FA052D9CA75D7DFA5D57549").as_deref(),
            Some("{833BC900-0AF9-9D25-AC57-7DFD5A5D5794}")
        );
        assert_eq!(unpack_code("009CB3389FA0"), None);
        assert_eq!(unpack_code("zz9CB3389FA052D9CA75D7DFA5D57549"), None);
    }

    #[test]
    fn roots_from_env() {
        let env = |n: &str| match n {
            "SystemRoot" => Some(r"C:\Windows".to_string()),
            "USERPROFILE" => Some(r"C:\Users\Ann".to_string()),
            "ProgramFiles" => Some(r"C:\Program Files".to_string()),
            _ => None,
        };
        let r = protected_roots(&env);
        assert_eq!(r.never_inside[0], r"C:\Windows");
        // The rest are other people's.
        let ann = r"C:\Users\Ann";
        let is_hers = |p: &String| residue_core::paths::is_within(ann, p);
        assert!(!r.never_inside.iter().any(is_hers));
        assert!(r.never_exact.contains(&r"C:\Users".to_string()));
        assert!(r
            .never_exact
            .contains(&r"C:\Users\Ann\AppData\LocalLow".to_string()));
    }
}
