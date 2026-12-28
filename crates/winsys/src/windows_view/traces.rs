//! What Windows keeps about single programs and apps: compatibility settings, the names that
//! Explorer remembers, sources of the event log and the list for default apps.

use crate::Listed;
use std::io;

use residue_core::model::{Hive, RegView, Target};
use residue_core::paths::{expand_env, is_judgeable, names_own_place};
use residue_core::system::{ExtensionEntry, NamedFiles, Read, RegisteredApp};
use winreg::enums::*;
use winreg::types::FromRegValue;
use winreg::RegKey;

use crate::places::variable;

use super::registry::{open, places, root, shown_path, text_value};

const LAYERS: &str = r"Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers";
const NAMES: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache";
const SOURCES: &str = r"SYSTEM\CurrentControlSet\Services\EventLog\Application";
const DEFAULTS: &str = r"Software\RegisteredApplications";

/// More texts than this aren't the settings of one app.
const MANY: usize = 5000;

pub(super) fn named_files() -> Read<NamedFiles> {
    let mut out = Read::default();
    for (hive, key) in [
        (Hive::CurrentUser, LAYERS),
        (Hive::LocalMachine, LAYERS),
        (Hive::CurrentUser, NAMES),
    ] {
        let Some(k) = open(hive, key, KEY_WOW64_64KEY, &mut out.errors) else {
            continue;
        };
        for (name, _) in k.values().flatten() {
            let Some(file) = file_in_name(&name) else {
                continue;
            };
            out.items.push(NamedFiles {
                files: vec![file.to_string()],
                target: Target::RegValue {
                    hive,
                    view: RegView::Native64,
                    key: shown_path(RegView::Native64, hive, key),
                    name,
                },
            });
        }
    }
    event_sources(&mut out);
    out
}

/// `C:\Zephyrnote\zephyrnote.exe`, or with `.FriendlyAppName` after it.
fn file_in_name(name: &str) -> Option<&str> {
    // Only letters of one byte change, so a place in one text is the same in the other.
    let end = name.to_ascii_lowercase().rfind(".exe").map(|at| at + 4);
    let file = end.map_or(name, |end| &name[..end]);
    is_judgeable(file).then_some(file)
}

fn event_sources(out: &mut Read<NamedFiles>) {
    let Some(all) = open(Hive::LocalMachine, SOURCES, 0, &mut out.errors) else {
        return;
    };
    let lists = [
        "EventMessageFile",
        "CategoryMessageFile",
        "ParameterMessageFile",
    ];
    for name in all.keys().flatten() {
        let Ok(k) = all.open_subkey_with_flags(&name, KEY_READ) else {
            continue;
        };
        let texts = lists.iter().map(|n| text_value(&k, n));
        let files: Vec<String> = texts
            .flat_map(|t| t.split(';').map(str::to_string).collect::<Vec<_>>())
            .map(|f| f.trim().trim_matches('"').to_string())
            // It is for everyone, so nobody's own folder says whether its file is there.
            .map(|f| match names_own_place(&f) {
                true => f,
                false => expand_env(&f, &variable),
            })
            .filter(|f| !f.is_empty())
            .collect();
        if !files.is_empty() {
            out.items.push(NamedFiles {
                files,
                target: Target::RegKey {
                    hive: Hive::LocalMachine,
                    view: RegView::Native64,
                    key: format!(r"{SOURCES}\{name}"),
                },
            });
        }
    }
}

pub(super) fn extensions() -> Read<ExtensionEntry> {
    const CLASSES: &str = r"Software\Classes";
    let mut out = Read::default();
    // Windows keeps them once for 64-bit and 32-bit programs.
    for (hive, view, flag) in places().into_iter().filter(|p| p.1 == RegView::Native64) {
        let Some(classes) = open(hive, CLASSES, flag, &mut out.errors) else {
            continue;
        };
        let names = classes.keys().flatten();
        for name in names.filter(|n| n.starts_with('.')) {
            let Ok(k) = classes.open_subkey_with_flags(&name, KEY_READ | flag) else {
                continue;
            };
            let (types, more) = types_in(&k, flag);
            out.items.push(ExtensionEntry {
                hive,
                view,
                key: shown_path(view, hive, &format!(r"{CLASSES}\{name}")),
                types,
                more,
            });
        }
    }
    out
}

/// The file types that an extension's key names, and whether anything else is in it. That
/// also goes for `Content Type`: Windows knows kinds of files that an app took over later.
fn types_in(extension: &RegKey, flag: u32) -> (Vec<String>, bool) {
    let mut types = Vec::new();
    let mut more = false;
    for (name, value) in extension.values().flatten() {
        if name.is_empty() {
            types.extend(
                String::from_reg_value(&value)
                    .ok()
                    .filter(|t| !t.is_empty()),
            );
        } else {
            more = true;
        }
    }
    for name in extension.keys().flatten() {
        let Ok(k) = extension.open_subkey_with_flags(&name, KEY_READ | flag) else {
            return (types, true);
        };
        if name.eq_ignore_ascii_case("OpenWithProgids") {
            let listed = k.values().flatten().map(|(n, _)| n);
            types.extend(listed.filter(|n| !n.is_empty()));
            more |= k.keys().next().is_some();
        // `.zeph\Zephyrnote.Document\ShellNew` says how that type makes a new file.
        } else if !types.iter().any(|t| t.eq_ignore_ascii_case(&name)) {
            more = true;
        }
    }
    (types, more)
}

pub(super) fn registered_apps() -> Read<RegisteredApp> {
    let mut out = Read::default();
    // Windows keeps one list for 64-bit and 32-bit programs.
    for (hive, view, flag) in places().into_iter().filter(|p| p.1 == RegView::Native64) {
        let Some(k) = open(hive, DEFAULTS, flag, &mut out.errors) else {
            continue;
        };
        for (name, value) in k.values().flatten() {
            if let Ok(points) = String::from_reg_value(&value) {
                out.items.push(RegisteredApp {
                    hive,
                    view,
                    key: shown_path(view, hive, DEFAULTS),
                    name,
                    points,
                });
            }
        }
    }
    out
}

pub(super) fn key_texts(hive: Hive, key: &str) -> Option<Vec<String>> {
    let k = root(hive)
        .open_subkey_with_flags(key, KEY_READ | KEY_WOW64_64KEY)
        .ok()?;
    let mut out = Vec::new();
    collect(&k, 8, &mut out)?;
    Some(out)
}

pub(super) fn only_keys_in(hive: Hive, key: &str) -> Option<Vec<String>> {
    let k = root(hive)
        .open_subkey_with_flags(key, KEY_READ | KEY_WOW64_64KEY)
        .ok()?;
    if k.values().next().is_some() {
        return None;
    }
    k.keys().collect::<Result<_, _>>().ok()
}

/// Adds the names and texts of all values, down to `deep` more keys. `None` when something
/// can't be read or there is more.
fn collect(k: &RegKey, deep: u8, out: &mut Vec<String>) -> Option<()> {
    for value in k.values() {
        let (name, value) = value.ok()?;
        out.push(name);
        if matches!(value.vtype, REG_SZ | REG_EXPAND_SZ | REG_MULTI_SZ) {
            let text = String::from_reg_value(&value).unwrap_or_default();
            out.extend(
                text.split(['\n', ';'])
                    .map(|t| expand_env(t.trim(), &variable)),
            );
        }
        if out.len() > MANY {
            return None;
        }
    }
    for name in k.keys() {
        let below = k.open_subkey_with_flags(name.ok()?, KEY_READ).ok()?;
        collect(&below, deep.checked_sub(1)?, out)?;
    }
    Some(())
}

pub(super) fn value_exists(hive: Hive, key: &str, name: &str) -> Option<bool> {
    let missing = |e: &io::Error| e.kind() == io::ErrorKind::NotFound;
    let k = match root(hive).open_subkey_with_flags(key, KEY_READ | KEY_WOW64_64KEY) {
        Ok(k) => k,
        Err(e) => return missing(&e).then_some(false),
    };
    match k.get_raw_value(name) {
        Ok(_) => Some(true),
        Err(e) => missing(&e).then_some(false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_a_value_is_named_after() {
        let exe = r"C:\Zephyrnote\zephyrnote.EXE";
        assert_eq!(file_in_name(exe), Some(exe));
        let shown = format!("{exe}.FriendlyAppName");
        assert_eq!(file_in_name(&shown), Some(exe));
        assert_eq!(file_in_name("LangID"), None);
        assert_eq!(file_in_name("zephyrnote.exe"), None);
        let other = r"C:\ZephyrİNote\a.exe.ApplicationCompany";
        assert_eq!(file_in_name(other), Some(r"C:\ZephyrİNote\a.exe"));
    }
}
