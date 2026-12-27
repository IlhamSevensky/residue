//! Which programs are worth listening to. The net is wide on purpose: what comes of it
//! is thrown away unless an app was installed or updated.

use residue_core::paths::{file_name, is_within, normalize, parent};

use crate::ledger::is_msiexec;

/// Why a program may be installing something, from the surest sign to the weakest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sign {
    /// Windows Installer.
    Installer,
    /// It is called a setup, and lies where setups lie.
    Name,
    /// It lies where people keep downloads, or in a folder for temporary files.
    Place,
    /// It has the name of a setup, but lies in an app's own folder. Most of these only
    /// look for a new version and find none.
    OwnUpdater,
}

/// Parts of a file name that tell of a setup.
const WORDS: [&str; 5] = ["setup", "install", "update", "patch", "unins"];

fn has_word(name: &str) -> bool {
    WORDS.iter().any(|w| name.contains(w))
}

/// Whether a path lies in a folder for temporary files, of a person or of Windows.
pub fn in_temp(path: &str) -> bool {
    let p = normalize(path);
    [r"\temp\", r"\tmp\", r"\systemtemp\"]
        .iter()
        .any(|t| p.contains(t))
}

/// `image` is the full path of a program that has just started, `parent` that of the
/// program that started it.
pub fn of(image: &str, started_by: &str, windows: &str) -> Option<Sign> {
    let path = normalize(image);
    let name = file_name(&path);
    let in_windows = !windows.is_empty() && is_within(image, windows);
    if is_msiexec(name) {
        return in_windows.then_some(Sign::Installer);
    }
    // A service works on its own account all day. What it starts is looked at.
    if file_name(started_by).eq_ignore_ascii_case("services.exe") {
        return None;
    }
    let temp = in_temp(&path);
    let telling = has_word(name);
    // From a shared folder, whose files have no drive letter.
    if path.starts_with(r"\\") || path.starts_with(r"\device\mup\") {
        return telling.then_some(Sign::Name);
    }
    if path.as_bytes().get(1) != Some(&b':') || (in_windows && !temp) {
        return None;
    }
    let kept = [
        r"\program files\",
        r"\program files (x86)\",
        r"\programdata\",
        r"\appdata\",
    ];
    if telling && !temp && kept.iter().any(|k| path.contains(k)) {
        return Some(Sign::OwnUpdater);
    }
    if telling {
        return Some(Sign::Name);
    }
    let top = parent(&path).is_some_and(|p| p.len() <= 3);
    let place = temp
        || top
        || [r"\downloads\", r"\desktop\"]
            .iter()
            .any(|d| path.contains(d));
    place.then_some(Sign::Place)
}

/// Whether a program looks like an app's uninstaller.
pub fn is_uninstaller(image: &str) -> bool {
    file_name(image).to_lowercase().contains("unins")
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXPLORER: &str = r"C:\Windows\explorer.exe";

    fn sign(image: &str) -> Option<Sign> {
        of(image, EXPLORER, r"C:\Windows")
    }

    #[test]
    fn setups_are_noticed_by_name_and_by_place() {
        use Sign::*;
        for (image, want) in [
            (r"C:\Windows\System32\msiexec.exe", Installer),
            (r"C:\Windows\SysWOW64\msiexec.exe", Installer),
            (r"C:\Users\Ann\Downloads\Orbit Setup.exe", Name),
            (r"D:\Tools\Harbor-Installer.exe", Name),
            (r"C:\Users\Ann\Downloads\zephyr-3.1-x64.exe", Place),
            (r"C:\Users\Ann\Desktop\games\quill.exe", Place),
            (r"E:\lumen.exe", Place),
            (r"C:\Users\Ann\AppData\Local\Temp\is-1A\orbit.tmp", Place),
            (r"C:\Windows\SystemTemp\tide_1\setup.exe", Name),
            (r"C:\Users\Ann\AppData\Local\Orbit\Update.exe", OwnUpdater),
            (r"C:\Program Files\Tide\TideUpdater.exe", OwnUpdater),
            (r"C:\Program Files\Tide\Temp\9\setup.exe", Name),
            (r"\Device\Mup\server\apps\setup.exe", Name),
        ] {
            assert_eq!(sign(image), Some(want), "{image}");
        }
    }

    #[test]
    fn everyday_programs_are_not() {
        for image in [
            r"C:\Windows\System32\cmd.exe",
            r"C:\Windows\System32\wusa-update.exe",
            r"C:\Program Files\Editor\editor.exe",
            r"C:\Users\Ann\AppData\Local\Programs\Harbor\harbor.exe",
            r"D:\Games\Breeze\breeze.exe",
            r"C:\Elsewhere\msiexec.exe",
            r"\Device\Mup\server\apps\editor.exe",
            "Registry",
            "",
        ] {
            assert_eq!(sign(image), None, "{image}");
        }
        let service = of(
            r"C:\Program Files\Tide\TideUpdater.exe",
            r"C:\Windows\System32\services.exe",
            r"C:\Windows",
        );
        assert_eq!(service, None);
    }
}
