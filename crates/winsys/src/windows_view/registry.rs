//! Reading the registry: which places, and how a key that can't be read is told.

use std::io;

use residue_core::model::{Hive, RegView};
use winreg::enums::*;
use winreg::RegKey;

/// The registry places to read, with the view flag. HKCU\Software is shared
/// between views on 64-bit Windows, so it is read once.
pub(super) fn places() -> [(Hive, RegView, u32); 3] {
    [
        (Hive::LocalMachine, RegView::Native64, KEY_WOW64_64KEY),
        (Hive::LocalMachine, RegView::Wow32, KEY_WOW64_32KEY),
        (Hive::CurrentUser, RegView::Native64, KEY_WOW64_64KEY),
    ]
}

pub(super) fn root(h: Hive) -> RegKey {
    match h {
        Hive::LocalMachine => RegKey::predef(HKEY_LOCAL_MACHINE),
        Hive::CurrentUser => RegKey::predef(HKEY_CURRENT_USER),
    }
}

/// Key path as it appears in regedit, so a person can find it.
pub(super) fn shown_path(view: RegView, hive: Hive, path: &str) -> String {
    match (hive, view) {
        (Hive::LocalMachine, RegView::Wow32) => {
            path.replacen("Software\\", "SOFTWARE\\WOW6432Node\\", 1)
        }
        (Hive::LocalMachine, _) => path.replacen("Software\\", "SOFTWARE\\", 1),
        _ => path.to_string(),
    }
}

pub(super) fn text_value(k: &RegKey, name: &str) -> String {
    k.get_value::<String, _>(name).unwrap_or_default()
}

pub(super) fn number_value(k: &RegKey, name: &str) -> u32 {
    k.get_value::<u32, _>(name).unwrap_or(0)
}

pub(super) fn describe(e: &io::Error) -> String {
    match e.kind() {
        io::ErrorKind::PermissionDenied => "access denied".into(),
        _ => e.to_string(),
    }
}

/// Opens a key for reading. A key that isn't there holds nothing; why another one can't
/// be opened goes into `errors`.
pub(super) fn open(hive: Hive, key: &str, flag: u32, errors: &mut Vec<String>) -> Option<RegKey> {
    match root(hive).open_subkey_with_flags(key, KEY_READ | flag) {
        Ok(k) => Some(k),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => {
            errors.push(format!("{}\\{key}: {}", hive.short(), describe(&e)));
            None
        }
    }
}

/// The command of every verb in a `shell` key.
pub(super) fn verb_commands(shell: &RegKey, flag: u32) -> Vec<String> {
    shell
        .enum_keys()
        .flatten()
        .filter_map(|verb| {
            let command = format!(r"{verb}\command");
            shell.open_subkey_with_flags(command, KEY_READ | flag).ok()
        })
        .map(|c| text_value(&c, ""))
        .filter(|c| !c.trim().is_empty())
        .collect()
}
