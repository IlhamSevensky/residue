//! Reading the registry: which places, and how a key that can't be read is told.

use crate::Listed;
use std::io;

use residue_core::model::{Hive, RegView};
use winreg::enums::*;
use winreg::RegKey;

use crate::short::with_long_names;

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

/// Paths in it have their long names.
pub(super) fn text_value(k: &RegKey, name: &str) -> String {
    with_long_names(k.get_value::<String, _>(name).unwrap_or_default())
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

/// What a list in the registry has. That a part of it can't be read goes into `errors`.
pub(super) fn listed<T>(
    all: impl Iterator<Item = io::Result<T>>,
    of: &str,
    errors: &mut Vec<String>,
) -> Vec<T> {
    let mut out = Vec::new();
    for one in all {
        match one {
            Ok(one) => out.push(one),
            Err(e) => errors.push(format!("{of}: {}", describe(&e))),
        }
    }
    out
}

/// The command of every verb in a `shell` key. Empty for one that can't be read or that
/// starts something without a command, so that nobody takes the others for all of them.
pub(super) fn verb_commands(shell: &RegKey, flag: u32) -> Vec<String> {
    shell
        .keys()
        .map(|verb| {
            let Ok(verb) = verb else {
                return String::new();
            };
            let command = format!(r"{verb}\command");
            let key = shell.open_subkey_with_flags(command, KEY_READ | flag);
            key.map(|c| text_value(&c, "")).unwrap_or_default()
        })
        .collect()
}
