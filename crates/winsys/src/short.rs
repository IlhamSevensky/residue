//! Short names (`C:\PROGRA~1`). Old setups still write them in the registry, and a path with
//! one doesn't look like the same place under its usual name.

use std::sync::LazyLock;

use windows::core::HSTRING;
use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetLongPathNameW};

/// A text from the registry, with the short names in its paths as the long ones, and with
/// Windows' old names of folders as the folders that they lead to.
pub fn with_long_names(text: String) -> String {
    let text = match text.contains('~') {
        true => residue_core::paths::with_long_names(&text, &long),
        false => text,
    };
    let lower = text.to_ascii_lowercase();
    let signs = [
        "all users",
        "application data",
        "documents and settings",
        "local settings",
    ];
    match signs.iter().any(|s| lower.contains(s)) {
        true => residue_core::paths::with_new_places(&text, &OLD),
        false => text,
    }
}

/// The links that Windows itself makes for old setups, in the order in which they lead on.
static OLD: LazyLock<Vec<(String, String)>> = LazyLock::new(|| {
    use crate::places::folder;
    let get = |n: &str| folder(n).unwrap_or_default();
    let (all, own) = (get("PROGRAMDATA"), get("USERPROFILE"));
    let (roaming, local) = (get("APPDATA"), get("LOCALAPPDATA"));
    let people = residue_core::paths::parent(&get("PUBLIC")).unwrap_or_default();
    let drive = people.get(..3).unwrap_or_default().to_string();
    let links = [
        (format!("{drive}Documents and Settings"), &people),
        (format!(r"{people}\All Users"), &all),
        (format!(r"{all}\Application Data"), &all),
        (format!(r"{own}\Local Settings\Application Data"), &local),
        (format!(r"{own}\Local Settings"), &local),
        (format!(r"{own}\Application Data"), &roaming),
        (format!(r"{local}\Application Data"), &local),
    ];
    // Another program can have put something else there.
    let leads = |(old, new): (String, &String)| {
        let real = std::fs::canonicalize(&old).ok()?;
        let real = real
            .to_string_lossy()
            .trim_start_matches(r"\\?\")
            .to_string();
        real.eq_ignore_ascii_case(new).then(|| (old, new.clone()))
    };
    links.into_iter().filter_map(leads).collect()
});

/// Only on this PC's own drives: any other can keep a scan waiting.
fn long(path: &str) -> Option<String> {
    const FIXED: u32 = 3;
    let drive = HSTRING::from(path.get(..3)?);
    let mut buf = vec![0u16; 1024];
    // SAFETY: zero-terminated texts, and Windows writes at most `buf.len()` characters.
    let len = unsafe {
        if GetDriveTypeW(&drive) != FIXED {
            return None;
        }
        GetLongPathNameW(&HSTRING::from(path), Some(&mut buf)) as usize
    };
    let whole = buf.get(..len).filter(|b| !b.is_empty())?;
    Some(String::from_utf16_lossy(whole))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_name_is_the_same_place() {
        use windows::Win32::Storage::FileSystem::GetShortPathNameW;
        let real = crate::places::folder("ProgramFiles").unwrap();
        let mut buf = [0u16; 260];
        // SAFETY: a zero-terminated text and a live buffer.
        let len = unsafe { GetShortPathNameW(&HSTRING::from(&real), Some(&mut buf)) } as usize;
        let short = String::from_utf16_lossy(&buf[..len]);
        let line = |p: &str| format!(r#""{p}\Zephyr\db\tern.exe" -k ~1"#);
        // Windows can be told not to make short names. Then they are the same here.
        assert_eq!(with_long_names(line(&short)), line(&real));
        assert_eq!(with_long_names(line(r"C:\GONE~1")), line(r"C:\GONE~1"));
        let (people, all) = (r"C:\Users", crate::places::folder("ProgramData").unwrap());
        if std::path::Path::new(people).join("All Users").exists() {
            let old = line(&format!(r"{people}\All Users"));
            assert_eq!(with_long_names(old), line(&all));
        }
    }
}
