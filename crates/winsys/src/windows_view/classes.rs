//! What is in a Software\Classes key: components, file types and Explorer's menu entries.

use winreg::enums::KEY_READ;
use winreg::RegKey;

use super::registry::text_value;

/// Where Explorer looks for menu entries, below Classes.
const MENUS: [&str; 6] = [
    "*",
    "AllFilesystemObjects",
    r"Directory",
    r"Directory\Background",
    "Drive",
    "Folder",
];

/// The programs that components, file types and menu entries of one Classes key start,
/// with the key's place below it. Those that start none are left out.
pub(super) fn classes_in(classes: &RegKey, flag: u32) -> Vec<(String, Vec<String>)> {
    let open = |k: &RegKey, path: &str| k.open_subkey_with_flags(path, KEY_READ | flag).ok();
    let mut out = Vec::new();
    let servers = |id: &str| -> Vec<String> {
        let Some(k) = open(classes, &format!(r"CLSID\{id}")) else {
            return Vec::new();
        };
        let mut all: Vec<String> = ["InprocServer32", "LocalServer32"]
            .iter()
            .filter_map(|n| open(&k, n))
            .map(|s| text_value(&s, ""))
            .filter(|c| !c.trim().is_empty())
            .collect();
        // Runs inside another program: there is more to it than a path.
        if open(&k, "InprocHandler32").is_some() || open(&k, "TreatAs").is_some() {
            all.clear();
        }
        all
    };
    for id in open(classes, "CLSID")
        .iter()
        .flat_map(|k| k.enum_keys().flatten())
    {
        let all = servers(&id);
        if !all.is_empty() {
            out.push((format!(r"CLSID\{id}"), all));
        }
    }
    // The command of each verb, or nothing when one of them isn't a command.
    let verbs = |shell: &RegKey| -> Vec<String> {
        let mut all = Vec::new();
        for verb in shell.enum_keys().flatten() {
            match open(shell, &format!(r"{verb}\command")).map(|c| text_value(&c, "")) {
                Some(c) if !c.trim().is_empty() => all.push(c),
                _ => return Vec::new(),
            }
        }
        all
    };
    for name in classes.enum_keys().flatten() {
        let lower = name.to_lowercase();
        if name.starts_with('.') || residue_core::protect::CLASSES_NEVER.contains(&lower.as_str()) {
            continue;
        }
        let all = open(classes, &format!(r"{name}\shell")).map_or(Vec::new(), |s| verbs(&s));
        if !all.is_empty() {
            out.push((name, all));
        }
    }
    for menu in MENUS {
        for verb in open(classes, &format!(r"{menu}\shell"))
            .iter()
            .flat_map(|k| k.enum_keys().flatten())
        {
            let place = format!(r"{menu}\shell\{verb}");
            let command = open(classes, &format!(r"{place}\command")).map(|c| text_value(&c, ""));
            if let Some(c) = command.filter(|c| !c.trim().is_empty()) {
                out.push((place, vec![c]));
            }
        }
        for name in open(classes, &format!(r"{menu}\shellex\ContextMenuHandlers"))
            .iter()
            .flat_map(|k| k.enum_keys().flatten())
        {
            let place = format!(r"{menu}\shellex\ContextMenuHandlers\{name}");
            let id = open(classes, &place).map(|k| text_value(&k, ""));
            // Its value is the component, or its name is.
            let id = id.filter(|i| i.starts_with('{')).unwrap_or(name);
            let all = servers(id.trim());
            if !all.is_empty() {
                out.push((place, all));
            }
        }
    }
    out
}
