//! What Windows keeps about single programs and apps: compatibility settings, names in
//! Explorer, event log sources, file extensions and the list for default apps.

use residue_core::model::{Hive, RegView, Target};
use residue_core::paths::{expand_env, is_judgeable};
use residue_core::system::{ExtensionEntry, NamedFiles, RegisteredApp};
use winreg::enums::*;
use winreg::types::FromRegValue;
use winreg::RegKey;

use super::registry::{places, root, shown_path, text_value};

const LAYERS: &str = r"Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers";
const NAMES: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache";
const SOURCES: &str = r"SYSTEM\CurrentControlSet\Services\EventLog\Application";

fn env(n: &str) -> Option<String> {
    std::env::var(n).ok()
}

pub(super) fn named_files() -> Vec<NamedFiles> {
    let mut out = Vec::new();
    for (hive, key) in [
        (Hive::CurrentUser, LAYERS),
        (Hive::LocalMachine, LAYERS),
        (Hive::CurrentUser, NAMES),
    ] {
        let Ok(k) = root(hive).open_subkey_with_flags(key, KEY_READ | KEY_WOW64_64KEY) else {
            continue;
        };
        for (name, _) in k.enum_values().flatten() {
            let file = match key == NAMES {
                true => name
                    .to_lowercase()
                    .rfind(".exe")
                    .and_then(|at| name.get(..at + 4)),
                false => Some(name.as_str()),
            };
            let Some(file) = file.filter(|f| is_judgeable(f)) else {
                continue;
            };
            out.push(NamedFiles {
                files: vec![file.to_string()],
                target: Target::RegValue {
                    hive,
                    view: RegView::Native64,
                    key: shown_path(RegView::Native64, hive, key),
                    name: name.clone(),
                },
            });
        }
    }
    let Ok(all) = root(Hive::LocalMachine).open_subkey_with_flags(SOURCES, KEY_READ) else {
        return out;
    };
    for name in all.enum_keys().flatten() {
        let Ok(k) = all.open_subkey_with_flags(&name, KEY_READ) else {
            continue;
        };
        let files: Vec<String> = [
            "EventMessageFile",
            "CategoryMessageFile",
            "ParameterMessageFile",
        ]
        .iter()
        .map(|n| text_value(&k, n))
        .flat_map(|v| v.split(';').map(str::to_string).collect::<Vec<_>>())
        .map(|f| expand_env(f.trim().trim_matches('"'), &env))
        .filter(|f| !f.is_empty())
        .collect();
        if !files.is_empty() {
            out.push(NamedFiles {
                files,
                target: Target::RegKey {
                    hive: Hive::LocalMachine,
                    view: RegView::Native64,
                    key: format!(r"{SOURCES}\{name}"),
                },
            });
        }
    }
    out
}

pub(super) fn extensions() -> Vec<ExtensionEntry> {
    let mut out = Vec::new();
    for (hive, view, flag) in places() {
        // Extensions are kept once for both kinds of programs.
        if view == RegView::Wow32 {
            continue;
        }
        let Ok(classes) = root(hive).open_subkey_with_flags(r"Software\Classes", KEY_READ | flag)
        else {
            continue;
        };
        for name in classes.enum_keys().flatten().filter(|n| n.starts_with('.')) {
            let Ok(k) = classes.open_subkey_with_flags(&name, KEY_READ | flag) else {
                continue;
            };
            let mut types = Vec::new();
            let mut more = false;
            for (n, v) in k.enum_values().flatten() {
                match n.to_lowercase().as_str() {
                    "" => types.extend(String::from_reg_value(&v).ok().filter(|t| !t.is_empty())),
                    // `Content Type` too: Windows knows kinds of files that an app only
                    // made its own for a while.
                    _ => more = true,
                }
            }
            for sub in k.enum_keys().flatten() {
                match k.open_subkey_with_flags(&sub, KEY_READ | flag) {
                    Ok(s) if sub.eq_ignore_ascii_case("OpenWithProgids") => {
                        types.extend(
                            s.enum_values()
                                .flatten()
                                .map(|(n, _)| n)
                                .filter(|n| !n.is_empty()),
                        );
                        more |= s.enum_keys().next().is_some();
                    }
                    // `.zeph\Zephyrnote.Document\ShellNew`: how the type makes a new file.
                    Ok(_) if types.iter().any(|t| t.eq_ignore_ascii_case(&sub)) => {}
                    _ => more = true,
                }
            }
            out.push(ExtensionEntry {
                hive,
                view,
                key: shown_path(view, hive, &format!(r"Software\Classes\{name}")),
                types,
                more,
            });
        }
    }
    out
}

pub(super) fn registered_apps() -> Vec<RegisteredApp> {
    const KEY: &str = r"Software\RegisteredApplications";
    let mut out = Vec::new();
    for (hive, view, flag) in places() {
        // One list for both kinds of programs.
        if view == RegView::Wow32 {
            continue;
        }
        let Ok(k) = root(hive).open_subkey_with_flags(KEY, KEY_READ | flag) else {
            continue;
        };
        for (name, v) in k.enum_values().flatten() {
            if let Ok(points) = String::from_reg_value(&v) {
                out.push(RegisteredApp {
                    hive,
                    view,
                    key: shown_path(view, hive, KEY),
                    name,
                    points,
                });
            }
        }
    }
    out
}

/// More than this isn't the settings of one app.
const MANY: usize = 5000;

pub(super) fn key_texts(hive: Hive, key: &str) -> Option<Vec<String>> {
    fn walk(k: &RegKey, depth: u8, out: &mut Vec<String>) -> Option<()> {
        for v in k.enum_values() {
            let (name, v) = v.ok()?;
            out.push(name);
            if matches!(v.vtype, REG_SZ | REG_EXPAND_SZ | REG_MULTI_SZ) {
                let text = String::from_reg_value(&v).unwrap_or_default();
                out.extend(text.split(['\n', ';']).map(|t| expand_env(t.trim(), &env)));
            }
            if out.len() > MANY {
                return None;
            }
        }
        for sub in k.enum_keys() {
            if depth == 0 {
                return None;
            }
            walk(
                &k.open_subkey_with_flags(sub.ok()?, KEY_READ).ok()?,
                depth - 1,
                out,
            )?;
        }
        Some(())
    }
    let k = root(hive)
        .open_subkey_with_flags(key, KEY_READ | KEY_WOW64_64KEY)
        .ok()?;
    let mut out = Vec::new();
    walk(&k, 8, &mut out)?;
    Some(out)
}

pub(super) fn value_exists(hive: Hive, key: &str, name: &str) -> Option<bool> {
    match root(hive).open_subkey_with_flags(key, KEY_READ | KEY_WOW64_64KEY) {
        Ok(k) => match k.get_raw_value(name) {
            Ok(_) => Some(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(false),
            Err(_) => None,
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(false),
        Err(_) => None,
    }
}

/// The company in a program's version information, as Explorer shows it under Details.
pub(super) fn program_maker(path: &str) -> Option<String> {
    use windows::core::{w, PCWSTR};
    use windows::Win32::Storage::FileSystem::*;
    let file: Vec<u16> = path.encode_utf16().chain([0]).collect();
    // SAFETY: the buffer has the size Windows asked for, and what VerQueryValueW returns
    // points into it for as long as it lives.
    unsafe {
        let size = GetFileVersionInfoSizeW(PCWSTR(file.as_ptr()), None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(PCWSTR(file.as_ptr()), None, size, data.as_mut_ptr().cast()).ok()?;
        let mut at = std::ptr::null_mut();
        let mut len = 0u32;
        let found = VerQueryValueW(
            data.as_ptr().cast(),
            w!(r"\VarFileInfo\Translation"),
            &mut at,
            &mut len,
        );
        if !found.as_bool() || len < 4 {
            return None;
        }
        let lang = std::slice::from_raw_parts(at as *const u16, 2);
        let name = format!(
            "\\StringFileInfo\\{:04x}{:04x}\\CompanyName\0",
            lang[0], lang[1]
        );
        let name: Vec<u16> = name.encode_utf16().collect();
        if !VerQueryValueW(
            data.as_ptr().cast(),
            PCWSTR(name.as_ptr()),
            &mut at,
            &mut len,
        )
        .as_bool()
            || len == 0
        {
            return None;
        }
        let text = std::slice::from_raw_parts(at as *const u16, len as usize);
        let text = String::from_utf16_lossy(text);
        let text = text.trim_end_matches('\0').trim().to_string();
        (!text.is_empty()).then_some(text)
    }
}
