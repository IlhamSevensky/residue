//! Windows' own folders, and what variables in paths stand for.
//!
//! Any program can change the variables that the person's programs start with, also those
//! that start as administrator. A path that is read with a wrong one could look as if
//! nothing were there. So Windows itself is asked first.

use crate::Listed;
use std::collections::HashMap;
use std::sync::LazyLock;

use residue_core::paths::{expand_env, normalize};
use windows::core::GUID;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::*;
use winreg::enums::*;
use winreg::RegKey;

/// The variables that name one of Windows' own folders.
const FOLDERS: [(&str, &GUID); 13] = [
    ("SYSTEMROOT", &FOLDERID_Windows),
    ("WINDIR", &FOLDERID_Windows),
    ("PROGRAMFILES", &FOLDERID_ProgramFiles),
    ("PROGRAMW6432", &FOLDERID_ProgramFiles),
    ("PROGRAMFILES(X86)", &FOLDERID_ProgramFilesX86),
    ("COMMONPROGRAMFILES", &FOLDERID_ProgramFilesCommon),
    ("COMMONPROGRAMW6432", &FOLDERID_ProgramFilesCommon),
    ("COMMONPROGRAMFILES(X86)", &FOLDERID_ProgramFilesCommonX86),
    ("PROGRAMDATA", &FOLDERID_ProgramData),
    ("ALLUSERSPROFILE", &FOLDERID_ProgramData),
    ("PUBLIC", &FOLDERID_Public),
    ("USERPROFILE", &FOLDERID_Profile),
    ("APPDATA", &FOLDERID_RoamingAppData),
];

/// The others that Residue looks in. They aren't variables.
const MORE_FOLDERS: [(&str, &GUID); 10] = [
    ("LOCALLOW", &FOLDERID_LocalAppDataLow),
    ("PROGRAMS", &FOLDERID_Programs),
    ("COMMONPROGRAMS", &FOLDERID_CommonPrograms),
    ("STARTUP", &FOLDERID_Startup),
    ("COMMONSTARTUP", &FOLDERID_CommonStartup),
    ("DESKTOP", &FOLDERID_Desktop),
    ("PUBLICDESKTOP", &FOLDERID_PublicDesktop),
    ("DOCUMENTS", &FOLDERID_Documents),
    ("SAVEDGAMES", &FOLDERID_SavedGames),
    ("LOCALAPPDATA", &FOLDERID_LocalAppData),
];

/// Asks Windows for a folder. `None` for a name that it has none for.
pub fn folder(name: &str) -> Option<String> {
    let mut all = FOLDERS.iter().chain(&MORE_FOLDERS);
    let (_, id) = all.find(|(n, _)| n.eq_ignore_ascii_case(name))?;
    // SAFETY: Windows allocates the text; it is freed once.
    unsafe {
        let p = SHGetKnownFolderPath(*id, KF_FLAG_DONT_VERIFY, None).ok()?;
        let s = String::from_utf16_lossy(p.as_wide());
        CoTaskMemFree(Some(p.0.cast()));
        (!s.is_empty()).then_some(s)
    }
}

/// The same for the variables, which a scan asks for thousands of times.
static VARIABLES: LazyLock<HashMap<&str, String>> = LazyLock::new(|| {
    let local = ("LOCALAPPDATA", &FOLDERID_LocalAppData);
    let names = FOLDERS.iter().map(|(n, _)| *n).chain([local.0]);
    names.filter_map(|n| Some((n, folder(n)?))).collect()
});

/// The variables for everyone. Only administrators change them.
static FOR_EVERYONE: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
    const KEY: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment";
    let key = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(KEY, KEY_READ);
    let Ok(key) = key else {
        return HashMap::new();
    };
    let names = key.values().flatten().map(|(n, _)| n);
    let own = |n: &str| VARIABLES.get(&*n.to_ascii_uppercase()).cloned();
    names
        .filter_map(|n| {
            let text: String = key.get_value(&n).ok()?;
            Some((n.to_ascii_uppercase(), expand_env(&text, &own)))
        })
        .collect()
});

/// The variables of this person alone. A program that runs as administrator doesn't start
/// with them, and still has to know which folders they name.
static OWN: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
    let key = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags("Environment", KEY_READ);
    let Ok(key) = key else {
        return HashMap::new();
    };
    let known = |n: &str| {
        let n = n.to_ascii_uppercase();
        let folder = VARIABLES.get(&*n).or_else(|| FOR_EVERYONE.get(&n));
        folder.cloned()
    };
    let names = key.values().flatten().map(|(n, _)| n);
    names
        .filter_map(|n| {
            let text: String = key.get_value(&n).ok()?;
            Some((n.to_ascii_uppercase(), expand_env(&text, &known)))
        })
        .collect()
});

/// Every variable with what it stands for: those of this program, and those of the person.
pub fn variables() -> Vec<(String, String)> {
    let mut all: Vec<(String, String)> = std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect();
    let new: Vec<_> = OWN
        .iter()
        .filter(|(k, v)| {
            !all.iter()
                .any(|(a, b)| a.eq_ignore_ascii_case(k) && b == *v)
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    all.extend(new);
    all
}

/// What a variable in a path stands for. `None` too when it is one thing for everyone and
/// another for this person: a path with it can't be judged then.
pub fn variable(name: &str) -> Option<String> {
    let upper = name.to_ascii_uppercase();
    if let Some(folder) = VARIABLES.get(&*upper) {
        return Some(folder.clone());
    }
    if upper == "SYSTEMDRIVE" {
        let windows = VARIABLES.get("SYSTEMROOT")?;
        return windows.get(..2).map(String::from);
    }
    let (ours, own) = (std::env::var(name).ok(), OWN.get(&upper).cloned());
    // Everyone has their own of these, or a longer one.
    match &*upper {
        "PATH" => {
            let all: Vec<String> = ours.into_iter().chain(own).collect();
            return (!all.is_empty()).then(|| all.join(";"));
        }
        "TEMP" | "TMP" => return own.or(ours),
        _ => {}
    }
    one([ours, own, FOR_EVERYONE.get(&upper).cloned()])
}

/// The same for what is there for everyone: only what administrators set counts.
pub fn variable_for_all(name: &str) -> Option<String> {
    let upper = name.to_ascii_uppercase();
    match VARIABLES.get(&*upper) {
        Some(folder) => Some(folder.clone()),
        None if upper == "SYSTEMDRIVE" => variable(name),
        None => FOR_EVERYONE.get(&upper).cloned(),
    }
}

/// The one place that all of them name.
fn one(places: [Option<String>; 3]) -> Option<String> {
    let mut all = places.into_iter().flatten();
    let first = all.next()?;
    all.all(|p| normalize(&p) == normalize(&first))
        .then_some(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variables_that_a_program_changed_lead_nowhere_else() {
        let real = variable("windir").unwrap();
        for name in ["windir", "SystemRoot", "ProgramFiles", "LOCALAPPDATA"] {
            let before = std::env::var(name).unwrap();
            std::env::set_var(name, r"C:\Elsewhere");
            let now = variable(name).unwrap();
            std::env::set_var(name, &before);
            assert_eq!(normalize(&now), normalize(&before), "{name}");
        }
        assert_eq!(variable("SystemDrive").as_deref(), real.get(..2));
        // Windows sets this one for everyone.
        let before = std::env::var("ComSpec").unwrap();
        assert!(variable("ComSpec").is_some());
        std::env::set_var("ComSpec", r"C:\Elsewhere\cmd.exe");
        assert_eq!(variable("ComSpec"), None);
        std::env::set_var("ComSpec", before);
        std::env::set_var("RESIDUE_TEST_PLACE", r"D:\Mine");
        assert_eq!(variable("Residue_Test_Place").as_deref(), Some(r"D:\Mine"));
        assert_eq!(folder("Nowhere"), None);
    }

    #[test]
    fn a_variable_that_means_two_things_means_nothing() {
        let is = |t: &str| Some(t.to_string());
        assert_eq!(one([None, is(r"C:\Java"), is(r"c:\java\")]), is(r"C:\Java"));
        assert_eq!(one([is(r"C:\Java"), None, is(r"D:\Java")]), None);
        assert_eq!(one([None, None, None]), None);
    }
}
