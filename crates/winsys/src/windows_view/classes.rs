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

/// Whether a file type's icon or name comes out of a file of Windows, given as text such as
/// `%SystemRoot%\system32\shell32.dll,-40`. Then the type is Windows' own, and an app only
/// added an entry to it.
fn is_from_windows(place: &str) -> bool {
    let p = place.trim_start_matches(['@', '"']).to_lowercase();
    let file = p.split(',').next().unwrap_or_default().trim_end();
    let bare = !file.contains('\\') && file.ends_with(".dll");
    bare || ["%systemroot%", "%windir%", r"c:\windows\"]
        .iter()
        .any(|w| file.starts_with(w))
}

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
        let icon = open(classes, &format!(r"{name}\DefaultIcon")).map(|k| text_value(&k, ""));
        let title = open(classes, &name).map(|k| text_value(&k, "FriendlyTypeName"));
        if [icon, title].iter().flatten().any(|t| is_from_windows(t)) {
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

#[cfg(test)]
mod tests {
    use super::is_from_windows;

    #[test]
    fn a_type_with_a_picture_of_windows_is_windows_own() {
        for t in [
            r"%SystemRoot%\system32\shell32.dll,-40",
            r"@%SystemRoot%\System32\shell32.dll,-10157",
            r"C:\Windows\System32\imageres.dll,-5",
            "shell32.dll,8",
        ] {
            assert!(is_from_windows(t), "{t}");
        }
        for t in [
            "",
            "%1",
            r"C:\Program Files\Harbor\Harbor.exe,0",
            r#""C:\Program Files\Harbor\types.dll",3"#,
            r"D:\Windows tools\Harbor.dll,1",
        ] {
            assert!(!is_from_windows(t), "{t}");
        }
    }
}
