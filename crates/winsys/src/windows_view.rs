//! The Windows readers. Read-only.

use std::io;

use residue_core::model::{Hive, RegView};
use residue_core::system::*;
use residue_core::FolderFacts;
use windows::core::{PCWSTR, PWSTR};
use winreg::enums::*;
use winreg::RegKey;

const RUN_KEYS: [&str; 2] = [
    r"Software\Microsoft\Windows\CurrentVersion\Run",
    r"Software\Microsoft\Windows\CurrentVersion\RunOnce",
];
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
const SERVICES_KEY: &str = r"SYSTEM\CurrentControlSet\Services";
const APP_PATHS_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\App Paths";
const SHARED_DLLS_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\SharedDLLs";

/// The real machine, read-only.
#[derive(Debug, Default)]
pub struct WindowsView;

impl WindowsView {
    pub fn new() -> Self {
        WindowsView
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The registry places to read, with the view flag. HKCU\Software is shared
/// between views on 64-bit Windows, so it is read once.
fn places() -> [(Hive, RegView, u32); 3] {
    [
        (Hive::LocalMachine, RegView::Native64, KEY_WOW64_64KEY),
        (Hive::LocalMachine, RegView::Wow32, KEY_WOW64_32KEY),
        (Hive::CurrentUser, RegView::Native64, KEY_WOW64_64KEY),
    ]
}

fn root(h: Hive) -> RegKey {
    match h {
        Hive::LocalMachine => RegKey::predef(HKEY_LOCAL_MACHINE),
        Hive::CurrentUser => RegKey::predef(HKEY_CURRENT_USER),
    }
}

/// Key path as it appears in regedit, so a person can find it.
fn shown_path(view: RegView, hive: Hive, path: &str) -> String {
    match (hive, view) {
        (Hive::LocalMachine, RegView::Wow32) => {
            path.replacen("Software\\", "SOFTWARE\\WOW6432Node\\", 1)
        }
        (Hive::LocalMachine, _) => path.replacen("Software\\", "SOFTWARE\\", 1),
        _ => path.to_string(),
    }
}

fn get_string(k: &RegKey, name: &str) -> String {
    k.get_value::<String, _>(name).unwrap_or_default()
}

fn get_u32(k: &RegKey, name: &str) -> u32 {
    k.get_value::<u32, _>(name).unwrap_or(0)
}

fn describe(e: &io::Error) -> String {
    match e.kind() {
        io::ErrorKind::PermissionDenied => "access denied".into(),
        _ => e.to_string(),
    }
}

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
fn classes_in(classes: &RegKey, flag: u32) -> Vec<(String, Vec<String>)> {
    let open = |k: &RegKey, path: &str| k.open_subkey_with_flags(path, KEY_READ | flag).ok();
    let mut out = Vec::new();
    let servers = |id: &str| -> Vec<String> {
        let Some(k) = open(classes, &format!(r"CLSID\{id}")) else {
            return Vec::new();
        };
        let mut all: Vec<String> = ["InprocServer32", "LocalServer32"]
            .iter()
            .filter_map(|n| open(&k, n))
            .map(|s| get_string(&s, ""))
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
            match open(shell, &format!(r"{verb}\command")).map(|c| get_string(&c, "")) {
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
            let command = open(classes, &format!(r"{place}\command")).map(|c| get_string(&c, ""));
            if let Some(c) = command.filter(|c| !c.trim().is_empty()) {
                out.push((place, vec![c]));
            }
        }
        for name in open(classes, &format!(r"{menu}\shellex\ContextMenuHandlers"))
            .iter()
            .flat_map(|k| k.enum_keys().flatten())
        {
            let place = format!(r"{menu}\shellex\ContextMenuHandlers\{name}");
            let id = open(classes, &place).map(|k| get_string(&k, ""));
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

/// Every code and folder that setups and Windows Installer keep, for everyone and
/// for each user it has records of. Stops at the first thing that can't be read.
fn package_refs() -> io::Result<Vec<String>> {
    let open = |hive: Hive, key: &str| -> io::Result<Option<RegKey>> {
        match root(hive).open_subkey_with_flags(key, KEY_READ | KEY_WOW64_64KEY) {
            Ok(k) => Ok(Some(k)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    };
    let sub = |k: &RegKey, name: &str| -> io::Result<Option<RegKey>> {
        match k.open_subkey_with_flags(name, KEY_READ | KEY_WOW64_64KEY) {
            Ok(k) => Ok(Some(k)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    };
    let mut out = Vec::new();
    let text = |k: &RegKey, name: &str| match k.get_value::<String, _>(name) {
        Ok(v) => Ok(v),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e),
    };
    // Setups made with WiX: each thing they share, and who depends on it.
    for (hive, key) in [
        (
            Hive::LocalMachine,
            r"SOFTWARE\Classes\Installer\Dependencies",
        ),
        (
            Hive::LocalMachine,
            r"SOFTWARE\WOW6432Node\Classes\Installer\Dependencies",
        ),
        (
            Hive::CurrentUser,
            r"Software\Classes\Installer\Dependencies",
        ),
    ] {
        let Some(all) = open(hive, key)? else {
            continue;
        };
        for name in all.enum_keys() {
            let name = name?;
            if let Some(k) = sub(&all, &name)? {
                out.push(text(&k, "")?);
                if let Some(d) = sub(&k, "Dependents")? {
                    for by in d.enum_keys() {
                        out.push(by?);
                    }
                }
            }
            out.push(name);
        }
    }
    // Windows Installer: products and patches of everyone and of each user, and the
    // folders they were installed from.
    let codes = |out: &mut Vec<String>, all: &RegKey, source: bool| -> io::Result<()> {
        for packed in all.enum_keys() {
            let packed = packed?;
            out.extend(crate::unpack_code(&packed));
            if source {
                if let Some(k) = sub(all, &format!(r"{packed}\SourceList"))? {
                    out.push(text(&k, "LastUsedSource")?);
                }
            }
        }
        Ok(())
    };
    for (hive, key) in [
        (Hive::LocalMachine, r"SOFTWARE\Classes\Installer"),
        (Hive::CurrentUser, r"Software\Microsoft\Installer"),
    ] {
        for part in ["Products", "Patches"] {
            if let Some(all) = open(hive, &format!(r"{key}\{part}"))? {
                codes(&mut out, &all, true)?;
            }
        }
    }
    let users = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Installer\UserData";
    if let Some(all) = open(Hive::LocalMachine, users)? {
        for sid in all.enum_keys() {
            let sid = sid?;
            for part in ["Products", "Patches"] {
                let Some(list) = sub(&all, &format!(r"{sid}\{part}"))? else {
                    continue;
                };
                codes(&mut out, &list, false)?;
                for packed in list.enum_keys() {
                    let packed = packed?;
                    if let Some(k) = sub(&list, &format!(r"{packed}\InstallProperties"))? {
                        out.push(text(&k, "InstallSource")?);
                        out.push(text(&k, "UninstallString")?);
                    }
                }
            }
        }
    }
    // What setups of this kind write into Installed apps besides the usual values.
    for (hive, _, flag) in places() {
        let base = match root(hive).open_subkey_with_flags(UNINSTALL_KEY, KEY_READ | flag) {
            Ok(k) => k,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        for name in base.enum_keys() {
            let k = base.open_subkey_with_flags(name?, KEY_READ | flag)?;
            for value in [
                "BundleCachePath",
                "BundleProviderKey",
                "ModifyPath",
                "InstallSource",
            ] {
                out.push(text(&k, value)?);
            }
        }
    }
    out.retain(|s| !s.is_empty());
    Ok(out)
}

impl SystemView for WindowsView {
    fn path_state(&self, path: &str) -> PathState {
        match std::fs::symlink_metadata(path) {
            Ok(_) => PathState::Exists,
            Err(e) if e.kind() == io::ErrorKind::NotFound => PathState::Missing,
            Err(_) => PathState::Unreadable,
        }
    }

    fn drive_kind(&self, path: &str) -> DriveKind {
        let Some(letter) = path.chars().next().filter(|c| c.is_ascii_alphabetic()) else {
            return DriveKind::Other;
        };
        let root = wide(&format!("{letter}:\\"));
        // SAFETY: `root` is a valid, NUL-terminated UTF-16 string that outlives the call.
        let t =
            unsafe { windows::Win32::Storage::FileSystem::GetDriveTypeW(PCWSTR(root.as_ptr())) };
        match t {
            3 => DriveKind::Fixed,     // DRIVE_FIXED
            2 => DriveKind::Removable, // DRIVE_REMOVABLE
            4 => DriveKind::Network,   // DRIVE_REMOTE
            1 => DriveKind::Absent,    // DRIVE_NO_ROOT_DIR
            _ => DriveKind::Other,
        }
    }

    fn env(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }

    fn env_vars(&self) -> Vec<(String, String)> {
        std::env::vars_os()
            .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
            .collect()
    }

    fn run_values(&self) -> Result<Read<RunValue>, SourceError> {
        let mut out = Read::default();
        for (hive, view, flag) in places() {
            for key in RUN_KEYS {
                let k = match root(hive).open_subkey_with_flags(key, KEY_READ | flag) {
                    Ok(k) => k,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                    Err(e) => {
                        out.errors
                            .push(format!("{}\\{key}: {}", hive.short(), describe(&e)));
                        continue;
                    }
                };
                for v in k.enum_values() {
                    match v {
                        Ok((name, value)) => {
                            let Ok(command) =
                                <String as winreg::types::FromRegValue>::from_reg_value(&value)
                            else {
                                continue;
                            };
                            out.items.push(RunValue {
                                hive,
                                view,
                                key: shown_path(view, hive, key),
                                name,
                                command,
                            });
                        }
                        Err(e) => {
                            out.errors
                                .push(format!("{}\\{key}: {}", hive.short(), describe(&e)))
                        }
                    }
                }
            }
        }
        Ok(out)
    }

    fn uninstall_entries(&self) -> Result<Read<UninstallEntry>, SourceError> {
        let mut out = Read::default();
        let mut opened_any = false;
        for (hive, view, flag) in places() {
            let base = match root(hive).open_subkey_with_flags(UNINSTALL_KEY, KEY_READ | flag) {
                Ok(k) => k,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => {
                    out.errors.push(format!(
                        "{}\\{UNINSTALL_KEY}: {}",
                        hive.short(),
                        describe(&e)
                    ));
                    continue;
                }
            };
            opened_any = true;
            for name in base.enum_keys() {
                let name = match name {
                    Ok(n) => n,
                    Err(e) => {
                        out.errors.push(describe(&e));
                        continue;
                    }
                };
                let k = match base.open_subkey_with_flags(&name, KEY_READ | flag) {
                    Ok(k) => k,
                    Err(e) => {
                        out.errors.push(format!("{name}: {}", describe(&e)));
                        continue;
                    }
                };
                let release_type = get_string(&k, "ReleaseType").to_lowercase();
                out.items.push(UninstallEntry {
                    hive: Some(hive),
                    view: Some(view),
                    key: shown_path(view, hive, &format!(r"{UNINSTALL_KEY}\{name}")),
                    key_name: name.clone(),
                    display_name: get_string(&k, "DisplayName"),
                    publisher: get_string(&k, "Publisher"),
                    install_location: get_string(&k, "InstallLocation"),
                    uninstall_string: get_string(&k, "UninstallString"),
                    quiet_uninstall_string: get_string(&k, "QuietUninstallString"),
                    windows_installer: get_u32(&k, "WindowsInstaller") == 1,
                    system_component: get_u32(&k, "SystemComponent") == 1,
                    is_update: !get_string(&k, "ParentKeyName").is_empty()
                        || release_type.contains("update")
                        || release_type.contains("hotfix"),
                    version: get_string(&k, "DisplayVersion"),
                    estimated_kb: get_u32(&k, "EstimatedSize"),
                    install_date: get_string(&k, "InstallDate"),
                    no_remove: get_u32(&k, "NoRemove") == 1,
                    display_icon: get_string(&k, "DisplayIcon"),
                });
            }
        }
        // An empty list must never read as "nothing installed".
        if !opened_any {
            return Err(SourceError::new("no Uninstall key could be opened"));
        }
        Ok(out)
    }

    fn services(&self) -> Result<Read<ServiceEntry>, SourceError> {
        let base = RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey_with_flags(SERVICES_KEY, KEY_READ)
            .map_err(|e| SourceError::new(describe(&e)))?;
        let mut out = Read::default();
        for name in base.enum_keys() {
            let Ok(name) = name else { continue };
            let k = match base.open_subkey_with_flags(&name, KEY_READ) {
                Ok(k) => k,
                Err(e) => {
                    out.errors.push(format!("{name}: {}", describe(&e)));
                    continue;
                }
            };
            let Ok(kind) = k.get_value::<u32, _>("Type") else {
                continue;
            };
            let image_path = get_string(&k, "ImagePath");
            if image_path.is_empty() {
                continue;
            }
            let service_dll = k
                .open_subkey_with_flags("Parameters", KEY_READ)
                .ok()
                .map(|p| get_string(&p, "ServiceDll"))
                .unwrap_or_default();
            out.items.push(ServiceEntry {
                name: name.clone(),
                display_name: get_string(&k, "DisplayName"),
                image_path: image_path.trim_start_matches(r"\??\").to_string(),
                service_dll,
                // SERVICE_KERNEL_DRIVER 1, FILE_SYSTEM_DRIVER 2, ADAPTER 4, RECOGNIZER_DRIVER 8
                is_driver: kind & 0x0F != 0,
            });
        }
        Ok(out)
    }

    fn shortcuts(&self) -> Result<Read<ShortcutEntry>, SourceError> {
        shortcuts::read()
    }

    fn tasks(&self) -> Result<Read<TaskEntry>, SourceError> {
        tasks::read()
    }

    fn app_paths(&self) -> Result<Read<AppPathEntry>, SourceError> {
        let mut out = Read::default();
        for (hive, view, flag) in places() {
            // App Paths is a shared key since Windows 7: the 32-bit view shows
            // the same entries again, so it is read once.
            // https://learn.microsoft.com/windows/win32/winprog64/shared-registry-keys
            if view == RegView::Wow32 {
                continue;
            }
            let k = match root(hive).open_subkey_with_flags(APP_PATHS_KEY, KEY_READ | flag) {
                Ok(k) => k,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => {
                    out.errors.push(format!(
                        "{}\\{APP_PATHS_KEY}: {}",
                        hive.short(),
                        describe(&e)
                    ));
                    continue;
                }
            };
            for name in k.enum_keys().flatten() {
                match k.open_subkey_with_flags(&name, KEY_READ | flag) {
                    Ok(sub) => {
                        let full = format!("{APP_PATHS_KEY}\\{name}");
                        out.items.push(AppPathEntry {
                            hive,
                            view,
                            key: shown_path(view, hive, &full),
                            exe_name: name,
                            path: get_string(&sub, ""),
                        });
                    }
                    Err(e) => out.errors.push(format!(
                        "{}\\{APP_PATHS_KEY}\\{name}: {}",
                        hive.short(),
                        describe(&e)
                    )),
                }
            }
        }
        Ok(out)
    }

    fn shared_dlls(&self) -> Result<Read<SharedDllEntry>, SourceError> {
        let mut out = Read::default();
        // SharedDLLs lives under HKLM only.
        for (hive, view, flag) in places() {
            if hive != Hive::LocalMachine {
                continue;
            }
            let k = match root(hive).open_subkey_with_flags(SHARED_DLLS_KEY, KEY_READ | flag) {
                Ok(k) => k,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => {
                    out.errors.push(format!(
                        "{}\\{SHARED_DLLS_KEY}: {}",
                        hive.short(),
                        describe(&e)
                    ));
                    continue;
                }
            };
            for (name, _) in k.enum_values().flatten() {
                out.items.push(SharedDllEntry {
                    hive,
                    view,
                    key: shown_path(view, hive, SHARED_DLLS_KEY),
                    path: name,
                });
            }
        }
        Ok(out)
    }

    fn open_with(&self) -> Result<Read<OpenWithEntry>, SourceError> {
        const KEY: &str = r"Software\Classes\Applications";
        let mut out = Read::default();
        for (hive, view, flag) in places() {
            let k = match root(hive).open_subkey_with_flags(KEY, KEY_READ | flag) {
                Ok(k) => k,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => {
                    out.errors
                        .push(format!("{}\\{KEY}: {}", hive.short(), describe(&e)));
                    continue;
                }
            };
            for name in k.enum_keys().flatten() {
                let Ok(shell) = k.open_subkey_with_flags(format!(r"{name}\shell"), KEY_READ | flag)
                else {
                    continue;
                };
                let mut commands = Vec::new();
                for verb in shell.enum_keys().flatten() {
                    if let Ok(c) =
                        shell.open_subkey_with_flags(format!(r"{verb}\command"), KEY_READ | flag)
                    {
                        let cmd = get_string(&c, "");
                        if !cmd.trim().is_empty() {
                            commands.push(cmd);
                        }
                    }
                }
                out.items.push(OpenWithEntry {
                    hive,
                    view,
                    key: shown_path(view, hive, &format!(r"{KEY}\{name}")),
                    exe_name: name,
                    commands,
                });
            }
        }
        Ok(out)
    }

    fn user_file_types(&self) -> Result<Read<ProgIdEntry>, SourceError> {
        const KEY: &str = r"Software\Classes";
        let classes = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(KEY, KEY_READ)
            .map_err(|e| SourceError::new(format!(r"HKCU\{KEY}: {}", describe(&e))))?;
        let mut out = Read::default();
        for name in classes.enum_keys().flatten() {
            let lower = name.to_lowercase();
            if name.starts_with('.')
                || residue_core::protect::CLASSES_NEVER.contains(&lower.as_str())
            {
                continue;
            }
            let Ok(shell) = classes.open_subkey_with_flags(format!(r"{name}\shell"), KEY_READ)
            else {
                continue;
            };
            let mut commands = Vec::new();
            for verb in shell.enum_keys().flatten() {
                if let Ok(c) = shell.open_subkey_with_flags(format!(r"{verb}\command"), KEY_READ) {
                    let cmd = get_string(&c, "");
                    if !cmd.trim().is_empty() {
                        commands.push(cmd);
                    }
                }
            }
            if commands.is_empty() {
                continue;
            }
            out.items.push(ProgIdEntry {
                key: format!(r"{KEY}\{name}"),
                name,
                commands,
            });
        }
        Ok(out)
    }

    fn class_entries(&self) -> Result<Read<ClassEntry>, SourceError> {
        let mut out = Read::default();
        for (hive, view, flag) in places() {
            let Ok(classes) =
                root(hive).open_subkey_with_flags(r"Software\Classes", KEY_READ | flag)
            else {
                continue;
            };
            let mut found = classes_in(&classes, flag);
            if view == RegView::Wow32 {
                // Only components are kept twice; the rest was read already.
                found.retain(|(k, _)| k.starts_with("CLSID\\"));
            }
            out.items
                .extend(found.into_iter().map(|(k, commands)| ClassEntry {
                    hive,
                    view,
                    key: shown_path(view, hive, &format!(r"Software\Classes\{k}")),
                    commands,
                }));
        }
        Ok(out)
    }

    fn fonts(&self) -> Result<Read<FontEntry>, SourceError> {
        const KEY: &str = r"Software\Microsoft\Windows NT\CurrentVersion\Fonts";
        let mut out = Read::default();
        for (hive, view) in [
            (Hive::LocalMachine, RegView::Native64),
            (Hive::CurrentUser, RegView::Native64),
        ] {
            let k = match root(hive).open_subkey_with_flags(KEY, KEY_READ | KEY_WOW64_64KEY) {
                Ok(k) => k,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => {
                    out.errors
                        .push(format!("{}\\{KEY}: {}", hive.short(), describe(&e)));
                    continue;
                }
            };
            for (name, value) in k.enum_values().flatten() {
                let Ok(file) = <String as winreg::types::FromRegValue>::from_reg_value(&value)
                else {
                    continue;
                };
                out.items.push(FontEntry {
                    hive,
                    view,
                    key: shown_path(view, hive, KEY),
                    name,
                    file,
                });
            }
        }
        Ok(out)
    }

    fn sounds(&self) -> Result<Read<SoundEntry>, SourceError> {
        const KEY: &str = r"AppEvents\Schemes\Apps";
        let mut out = Read::default();
        let all = match root(Hive::CurrentUser).open_subkey_with_flags(KEY, KEY_READ) {
            Ok(k) => k,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(out),
            Err(e) => return Err(SourceError::new(format!("HKCU\\{KEY}: {}", describe(&e)))),
        };
        for app in all.enum_keys().flatten() {
            let Ok(events) = all.open_subkey_with_flags(&app, KEY_READ) else {
                out.errors.push(format!("{app}: could not be read"));
                continue;
            };
            for event in events.enum_keys().flatten() {
                let current = format!(r"{event}\.Current");
                let Ok(k) = events.open_subkey_with_flags(&current, KEY_READ) else {
                    continue;
                };
                out.items.push(SoundEntry {
                    key: format!(r"{KEY}\{app}\{current}"),
                    app: app.clone(),
                    event,
                    file: get_string(&k, ""),
                });
            }
        }
        Ok(out)
    }

    fn firewall_rules(&self) -> Result<Read<FirewallRule>, SourceError> {
        use residue_core::protect::FIREWALL_RULES;
        let k = root(Hive::LocalMachine)
            .open_subkey_with_flags(FIREWALL_RULES, KEY_READ | KEY_WOW64_64KEY)
            .map_err(|e| SourceError::new(format!("Firewall rules: {}", describe(&e))))?;
        let mut out = Read::default();
        for v in k.enum_values() {
            match v {
                Ok((id, value)) => {
                    let text = <String as winreg::types::FromRegValue>::from_reg_value(&value);
                    if let Ok(text) = text {
                        out.items.push(FirewallRule { id, text });
                    }
                }
                Err(e) => out.errors.push(describe(&e)),
            }
        }
        Ok(out)
    }

    fn msi_records(&self) -> Result<Vec<MsiRecord>, SourceError> {
        const KEY: &str =
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Installer\UserData\S-1-5-18\Products";
        let k = match root(Hive::LocalMachine)
            .open_subkey_with_flags(KEY, KEY_READ | KEY_WOW64_64KEY)
        {
            Ok(k) => k,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => {
                return Err(SourceError::new(format!(
                    "Windows Installer: {}",
                    describe(&e)
                )))
            }
        };
        let mut out = Vec::new();
        for packed in k.enum_keys().flatten() {
            let Some(code) = crate::unpack_code(&packed) else {
                continue;
            };
            let name = k
                .open_subkey_with_flags(format!(r"{packed}\InstallProperties"), KEY_READ)
                .map(|p| get_string(&p, "DisplayName"))
                .unwrap_or_default();
            out.push(MsiRecord {
                key: format!(r"{KEY}\{packed}"),
                code,
                name,
            });
        }
        Ok(out)
    }

    fn package_refs(&self) -> Result<Vec<String>, SourceError> {
        package_refs().map_err(|e| {
            SourceError::new(format!(
                "What refers to the Package Cache could not be read in full: {}",
                describe(&e)
            ))
        })
    }

    fn list_dirs(&self, root: &str) -> Result<Vec<DirEntry>, SourceError> {
        folders::list(root)
    }

    fn folder_facts(&self, path: &str) -> Option<FolderFacts> {
        folders::facts(path)
    }

    fn running_programs(&self) -> Result<Vec<String>, SourceError> {
        let all = crate::programs::running();
        // There is always at least this program; none means Windows said no.
        if all.is_empty() {
            return Err(SourceError::new("could not list the running programs"));
        }
        // Residue itself running says nothing about the folders it looks at.
        let me = std::env::current_exe()
            .map(|p| p.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        Ok(all.into_iter().filter(|p| p.to_lowercase() != me).collect())
    }

    fn remembered_programs(&self) -> Vec<String> {
        crate::programs::remembered()
    }

    fn list_files(&self, dir: &str) -> Vec<String> {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        rd.flatten()
            .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
            .filter_map(|e| e.file_name().into_string().ok())
            .collect()
    }

    fn read_text(&self, path: &str) -> Option<String> {
        // Launcher manifests are small; anything big is not one.
        let meta = std::fs::metadata(path).ok()?;
        if !meta.is_file() || meta.len() > 2 * 1024 * 1024 {
            return None;
        }
        std::fs::read_to_string(path).ok()
    }

    fn key_exists(&self, hive: Hive, key: &str) -> Option<bool> {
        // The path is the real one, WOW6432Node included, so no other view.
        match root(hive).open_subkey_with_flags(key, KEY_QUERY_VALUE | KEY_WOW64_64KEY) {
            Ok(_) => Some(true),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Some(false),
            Err(_) => None,
        }
    }

    fn store_families(&self) -> Result<Vec<String>, SourceError> {
        let repo = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository";
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let mut out = Vec::new();
        let mut read_any = false;
        if let Ok(k) = hkcu.open_subkey_with_flags(format!(r"{repo}\Families"), KEY_READ) {
            read_any = true;
            out.extend(k.enum_keys().flatten());
        }
        // Full package names are Name_Version_Arch_ResourceId_PublisherHash;
        // the family name is Name_PublisherHash.
        if let Ok(k) = hkcu.open_subkey_with_flags(format!(r"{repo}\Packages"), KEY_READ) {
            read_any = true;
            for full in k.enum_keys().flatten() {
                let parts: Vec<&str> = full.split('_').collect();
                if parts.len() >= 5 {
                    out.push(format!("{}_{}", parts[0], parts[parts.len() - 1]));
                }
            }
        }
        if !read_any {
            return Err(SourceError::new("The Store app list could not be read"));
        }
        Ok(out)
    }

    fn store_packages(&self) -> Result<Vec<StorePackage>, SourceError> {
        crate::store::packages()
    }

    fn user_vendor_keys(&self, vendor: &str) -> Vec<String> {
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(format!(r"Software\{vendor}"), KEY_READ)
            .map(|k| k.enum_keys().flatten().collect())
            .unwrap_or_default()
    }

    fn msi_product_files(&self, code: &str) -> Vec<String> {
        crate::store::msi_files(code)
    }

    fn restart_changes(&self) -> Vec<String> {
        // Pairs of from and to, each with a \??\ in front; an empty "to" means delete.
        RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey_with_flags(
                r"SYSTEM\CurrentControlSet\Control\Session Manager",
                KEY_READ,
            )
            .and_then(|k| k.get_raw_value("PendingFileRenameOperations"))
            .map(|v| {
                let units: Vec<u16> = v
                    .bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|b| u16::from_le_bytes(*b))
                    .collect();
                units
                    .split(|c| *c == 0)
                    .map(String::from_utf16_lossy)
                    .map(|p| {
                        p.trim_start_matches(['!', '*', '1', '2'])
                            .trim_start_matches(r"\??\")
                            .to_string()
                    })
                    .filter(|p| !p.is_empty())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn user_software_keys(&self) -> Result<Vec<String>, SourceError> {
        let k = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags("Software", KEY_READ)
            .map_err(|e| SourceError::new(format!(r"HKCU\Software: {}", describe(&e))))?;
        Ok(k.enum_keys().flatten().collect())
    }

    fn msi_product_codes(&self) -> Result<Vec<String>, SourceError> {
        use windows::Win32::System::ApplicationInstallationAndServicing::MsiEnumProductsW;
        let mut out = Vec::new();
        let mut index = 0u32;
        loop {
            let mut buf = [0u16; 39];
            // SAFETY: the buffer holds 39 UTF-16 units, the size a product code needs.
            let r = unsafe { MsiEnumProductsW(index, PWSTR(buf.as_mut_ptr())) };
            match r {
                0 => {
                    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                    out.push(String::from_utf16_lossy(&buf[..len]).to_uppercase());
                    index += 1;
                }
                259 => break, // ERROR_NO_MORE_ITEMS
                e => return Err(SourceError::new(format!("Windows Installer error {e}"))),
            }
        }
        Ok(out)
    }

    fn os_description(&self) -> String {
        let k = RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
        let Ok(k) = k else { return "Windows".into() };
        let build: u32 = get_string(&k, "CurrentBuildNumber").parse().unwrap_or(0);
        let display = get_string(&k, "DisplayVersion");
        let name = if build >= 22000 {
            "Windows 11"
        } else {
            "Windows 10"
        };
        if display.is_empty() {
            format!("{name} (build {build})")
        } else {
            format!("{name} {display} (build {build})")
        }
    }

    fn is_elevated(&self) -> bool {
        use windows::Win32::Foundation::{CloseHandle, HANDLE};
        use windows::Win32::Security::{
            GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
        };
        use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
        let mut token = HANDLE::default();
        // SAFETY: standard token query on our own process; the handle is closed below.
        unsafe {
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
                return false;
            }
            let mut elevation = TOKEN_ELEVATION::default();
            let mut len = 0u32;
            let ok = GetTokenInformation(
                token,
                TokenElevation,
                Some(&mut elevation as *mut _ as *mut core::ffi::c_void),
                core::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut len,
            )
            .is_ok();
            let _ = CloseHandle(token);
            ok && elevation.TokenIsElevated != 0
        }
    }
}

mod shortcuts {
    //! Shortcuts in the Start menu, on the desktop and in Startup folders, for the
    //! current user and for all users. Read with the shell's own link reader, and
    //! Windows Installer for advertised shortcuts. Links and junctions inside the
    //! folders are not followed.

    use std::path::{Path, PathBuf};

    use residue_core::paths::is_within;
    use residue_core::system::*;
    use windows::core::{Interface, GUID, PCWSTR, PWSTR};
    use windows::Win32::System::ApplicationInstallationAndServicing::MsiGetShortcutTargetW;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile,
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, STGM_READ,
    };
    use windows::Win32::UI::Shell::{
        FOLDERID_CommonPrograms, FOLDERID_CommonStartup, FOLDERID_Desktop, FOLDERID_Programs,
        FOLDERID_PublicDesktop, FOLDERID_Startup, IShellLinkW, SHGetKnownFolderPath, ShellLink,
        KF_FLAG_DONT_VERIFY, SLGP_RAWPATH,
    };

    use super::wide;

    /// How deep to look inside a Start menu folder.
    const MAX_DEPTH: usize = 6;

    fn known(id: &GUID) -> Option<String> {
        unsafe {
            let p = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None).ok()?;
            let s = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as *const _));
            s.filter(|s| !s.is_empty())
        }
    }

    /// COM for this thread while it lives. S_OK and S_FALSE both need a matching
    /// CoUninitialize; a thread already in another mode still works.
    pub(super) struct Com(bool);
    impl Com {
        pub(super) fn init() -> Self {
            Com(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
        }
    }
    impl Drop for Com {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    pub fn read() -> Result<Read<ShortcutEntry>, SourceError> {
        let _com = Com::init();

        let startup: Vec<String> = [&FOLDERID_Startup, &FOLDERID_CommonStartup]
            .into_iter()
            .filter_map(known)
            .collect();
        let roots = [
            (&FOLDERID_Programs, ShortcutPlace::StartMenu),
            (&FOLDERID_CommonPrograms, ShortcutPlace::StartMenu),
            (&FOLDERID_Startup, ShortcutPlace::Startup),
            (&FOLDERID_CommonStartup, ShortcutPlace::Startup),
            (&FOLDERID_Desktop, ShortcutPlace::Desktop),
            (&FOLDERID_PublicDesktop, ShortcutPlace::Desktop),
        ];
        let mut out = Read::default();
        let mut seen = std::collections::HashSet::new();
        let mut any_root = false;
        for (id, place) in roots {
            let Some(root) = known(id) else {
                out.errors
                    .push(format!("A {place:?} folder could not be located"));
                continue;
            };
            any_root = true;
            let mut files = Vec::new();
            walk(Path::new(&root), 0, &mut files, &mut out.errors);
            for f in files {
                let path = f.to_string_lossy().to_string();
                if !seen.insert(path.to_lowercase()) {
                    continue;
                }
                // The Start menu walk also passes through the Startup folders.
                let place = if place == ShortcutPlace::StartMenu
                    && startup.iter().any(|s| is_within(&path, s))
                {
                    ShortcutPlace::Startup
                } else {
                    place
                };
                match read_link(&path) {
                    Ok((target, msi_product)) => out.items.push(ShortcutEntry {
                        path,
                        place,
                        target,
                        msi_product,
                    }),
                    Err(e) => out.errors.push(format!("{path}: {e}")),
                }
            }
        }
        if !any_root {
            return Err(SourceError::new("No shortcut folders could be located"));
        }
        Ok(out)
    }

    fn walk(dir: &Path, depth: usize, files: &mut Vec<PathBuf>, errors: &mut Vec<String>) {
        let entries = match std::fs::read_dir(dir) {
            Ok(e) => e,
            Err(e) => {
                if depth == 0 && e.kind() == std::io::ErrorKind::NotFound {
                    return;
                }
                errors.push(format!("{}: {}", dir.display(), e));
                return;
            }
        };
        for e in entries.flatten() {
            let Ok(t) = e.file_type() else { continue };
            // file_type does not follow links: a symlink or junction is skipped.
            if t.is_symlink() {
                continue;
            }
            let p = e.path();
            if t.is_dir() {
                if depth < MAX_DEPTH {
                    walk(&p, depth + 1, files, errors);
                }
            } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) {
                files.push(p);
            }
        }
    }

    /// Returns the raw target (unexpanded, empty if not a file) and, for an
    /// advertised shortcut, its Windows Installer product code.
    fn read_link(path: &str) -> Result<(String, Option<String>), String> {
        let w = wide(path);
        unsafe {
            let mut product = [0u16; 39];
            let r = MsiGetShortcutTargetW(
                PCWSTR(w.as_ptr()),
                Some(PWSTR(product.as_mut_ptr())),
                None,
                None,
            );
            if r == 0 {
                let len = product
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(product.len());
                let code = String::from_utf16_lossy(&product[..len]);
                if !code.is_empty() {
                    return Ok((String::new(), Some(code)));
                }
            }
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| e.message())?;
            let file: IPersistFile = link.cast().map_err(|e| e.message())?;
            file.Load(PCWSTR(w.as_ptr()), STGM_READ)
                .map_err(|e| e.message())?;
            let mut buf = vec![0u16; 1024];
            link.GetPath(&mut buf, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)
                .map_err(|e| e.message())?;
            let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            Ok((String::from_utf16_lossy(&buf[..len]), None))
        }
    }
}

mod tasks {
    //! Scheduled tasks through the Task Scheduler service. Without administrator
    //! rights only the tasks this user may read are returned; folders that can't
    //! be read are listed in the coverage.

    use residue_core::system::*;
    use windows::core::{Interface, BSTR};
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::System::TaskScheduler::{
        IExecAction, ITaskFolder, ITaskService, TaskScheduler, TASK_ACTION_EXEC, TASK_ACTION_TYPE,
        TASK_ENUM_HIDDEN,
    };
    use windows::Win32::System::Variant::VARIANT;

    use super::shortcuts::Com;

    const MAX_DEPTH: usize = 12;

    pub fn read() -> Result<Read<TaskEntry>, SourceError> {
        let _com = Com::init();
        let root = unsafe {
            let svc: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| SourceError::new(format!("Task Scheduler: {}", e.message())))?;
            let none = VARIANT::default();
            svc.Connect(&none, &none, &none, &none)
                .map_err(|e| SourceError::new(format!("Task Scheduler: {}", e.message())))?;
            svc.GetFolder(&BSTR::from("\\"))
                .map_err(|e| SourceError::new(format!("Task Scheduler: {}", e.message())))?
        };
        let mut out = Read::default();
        folder(&root, 0, &mut out);
        Ok(out)
    }

    fn folder(f: &ITaskFolder, depth: usize, out: &mut Read<TaskEntry>) {
        let name = unsafe { f.Path() }
            .map(|b| String::from_utf16_lossy(&b))
            .unwrap_or_default();
        match unsafe { f.GetTasks(TASK_ENUM_HIDDEN.0) } {
            Ok(tasks) => {
                let n = unsafe { tasks.Count() }.unwrap_or(0);
                for i in 1..=n {
                    match unsafe { tasks.get_Item(&VARIANT::from(i)) }.and_then(|t| entry(&t)) {
                        Ok(e) => out.items.push(e),
                        Err(e) => out.errors.push(format!("{name} task {i}: {}", e.message())),
                    }
                }
            }
            Err(e) => out.errors.push(format!("{name}: {}", e.message())),
        }
        if depth >= MAX_DEPTH {
            return;
        }
        match unsafe { f.GetFolders(0) } {
            Ok(subs) => {
                let n = unsafe { subs.Count() }.unwrap_or(0);
                for i in 1..=n {
                    if let Ok(sub) = unsafe { subs.get_Item(&VARIANT::from(i)) } {
                        folder(&sub, depth + 1, out);
                    }
                }
            }
            Err(e) => out
                .errors
                .push(format!("{name} subfolders: {}", e.message())),
        }
    }

    fn entry(
        t: &windows::Win32::System::TaskScheduler::IRegisteredTask,
    ) -> windows::core::Result<TaskEntry> {
        unsafe {
            let path = String::from_utf16_lossy(&t.Path()?);
            let actions = t.Definition()?.Actions()?;
            let mut count = 0i32;
            actions.Count(&mut count)?;
            let mut programs = Vec::new();
            let mut other_actions = 0;
            // Action collections are 1-based.
            for i in 1..=count {
                let a = actions.get_Item(i)?;
                let mut kind = TASK_ACTION_TYPE::default();
                a.Type(&mut kind)?;
                if kind == TASK_ACTION_EXEC {
                    let exec: IExecAction = a.cast()?;
                    let mut p = BSTR::new();
                    exec.Path(&mut p)?;
                    programs.push(String::from_utf16_lossy(&p));
                } else {
                    other_actions += 1;
                }
            }
            Ok(TaskEntry {
                path,
                programs,
                other_actions,
            })
        }
    }
}

mod folders {
    //! Folder listing and sizes for the leftover-folder check. Junctions,
    //! symbolic links and cloud placeholders are never followed or offered.

    use std::os::windows::fs::MetadataExt;
    use std::time::SystemTime;

    use residue_core::inside::{self, CacheFolder, Kind};
    use residue_core::system::*;
    use residue_core::FolderFacts;

    const REPARSE_POINT: u32 = 0x400;
    const OFFLINE: u32 = 0x1000;
    const RECALL_ON_OPEN: u32 = 0x40000;
    const RECALL_ON_DATA_ACCESS: u32 = 0x400000;
    const NOT_LOCAL: u32 = REPARSE_POINT | OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS;

    /// Stop measuring a folder after this many entries; the size is then unknown.
    const MAX_ENTRIES: usize = 200_000;
    /// The same for a developer tool's cache, which holds many small files.
    const MAX_CACHE_ENTRIES: usize = 3_000_000;

    fn days_since(t: SystemTime) -> Option<u32> {
        SystemTime::now()
            .duration_since(t)
            .ok()
            .map(|d| (d.as_secs() / 86_400) as u32)
    }

    pub fn list(root: &str) -> Result<Vec<DirEntry>, SourceError> {
        let entries = std::fs::read_dir(root).map_err(|e| SourceError::new(e.to_string()))?;
        let mut out = Vec::new();
        for e in entries.flatten() {
            let Ok(md) = std::fs::symlink_metadata(e.path()) else {
                continue;
            };
            if !md.is_dir() && md.file_attributes() & REPARSE_POINT == 0 {
                continue;
            }
            let is_link = md.file_attributes() & NOT_LOCAL != 0;
            if !is_link && !md.is_dir() {
                continue;
            }
            // Newest change of the folder or anything directly in it.
            let mut newest = md.modified().ok();
            if !is_link {
                if let Ok(children) = std::fs::read_dir(e.path()) {
                    for c in children.flatten().take(5_000) {
                        if let Ok(t) = c.metadata().and_then(|m| m.modified()) {
                            newest = Some(newest.map_or(t, |n| n.max(t)));
                        }
                    }
                }
            }
            out.push(DirEntry {
                path: e.path().to_string_lossy().to_string(),
                name: e.file_name().to_string_lossy().to_string(),
                idle_days: newest.and_then(days_since),
                is_link,
            });
        }
        Ok(out)
    }

    /// Where in the folder the walk is.
    #[derive(Clone, Copy, PartialEq)]
    enum Within {
        App,
        /// In the cache folder with this number.
        Cache(usize),
        Settings,
    }

    #[derive(Default)]
    struct Part {
        path: String,
        bytes: u64,
        files: u64,
        newest: Option<SystemTime>,
        /// Something is in it that a cache doesn't have, so it isn't taken for one.
        doubt: bool,
    }

    fn later(a: Option<SystemTime>, b: SystemTime) -> SystemTime {
        a.map_or(b, |a| a.max(b))
    }

    pub fn facts(path: &str) -> Option<FolderFacts> {
        let first = std::fs::read_dir(path).ok()?;
        let cache = residue_core::caches::at(path, &|n| std::env::var(n).ok()).is_some();
        let limit = if cache {
            MAX_CACHE_ENTRIES
        } else {
            MAX_ENTRIES
        };
        let mut out = FolderFacts {
            complete: true,
            ..Default::default()
        };
        let mut newest = std::fs::symlink_metadata(path)
            .ok()
            .and_then(|m| m.modified().ok());
        let mut seen = 0usize;
        let mut parts: Vec<Part> = Vec::new();
        let mut open = Some((first, Within::App));
        let mut stack: Vec<(std::path::PathBuf, Within)> = Vec::new();
        while let Some((entries, within)) = open {
            let part = match within {
                Within::Cache(i) => Some(i),
                _ => None,
            };
            for e in entries {
                seen += 1;
                if seen > limit {
                    out.complete = false;
                    break;
                }
                // What the folder itself says about a file is much faster to read than
                // the file, and good enough for a cache.
                let of = |e: &std::fs::DirEntry| match cache {
                    true => e.metadata(),
                    false => std::fs::symlink_metadata(e.path()),
                };
                let Some((e, md)) = e.ok().and_then(|e| of(&e).ok().map(|m| (e, m))) else {
                    out.complete = false;
                    if let Some(i) = part {
                        parts[i].doubt = true;
                    }
                    continue;
                };
                if let Ok(t) = md.modified() {
                    newest = Some(later(newest, t));
                    if let Some(i) = part {
                        parts[i].newest = Some(later(parts[i].newest, t));
                    }
                }
                let attrs = md.file_attributes();
                if attrs & NOT_LOCAL != 0 {
                    if let Some(i) = part {
                        parts[i].doubt = true;
                    }
                    // A junction or symbolic link is only a pointer; the rest is
                    // a file that has to be downloaded first.
                    if !md.is_symlink() {
                        out.cloud += 1;
                    }
                } else if md.is_dir() {
                    let here = e.path().to_string_lossy().into_owned();
                    let there = |p: &str| std::path::Path::new(p).is_dir();
                    let deeper = match within {
                        Within::App if cache => Within::App,
                        Within::App if inside::is_cache(&here, &there) => {
                            parts.push(Part {
                                path: here,
                                newest: md.modified().ok(),
                                ..Default::default()
                            });
                            Within::Cache(parts.len() - 1)
                        }
                        Within::App
                            if inside::is_settings_folder(&e.file_name().to_string_lossy()) =>
                        {
                            Within::Settings
                        }
                        same => same,
                    };
                    stack.push((e.path(), deeper));
                } else {
                    out.files += 1;
                    out.bytes += md.len();
                    let kind = inside::kind_of_file(&e.file_name().to_string_lossy());
                    if kind == Kind::Personal {
                        out.personal += 1;
                        out.inside.personal += md.len();
                    } else if let Some(i) = part {
                        parts[i].bytes += md.len();
                    } else if within == Within::Settings || (kind == Kind::Settings && !cache) {
                        out.inside.settings += md.len();
                    }
                    if let Some(i) = part {
                        parts[i].files += 1;
                        parts[i].doubt |= kind == Kind::Personal;
                    }
                }
            }
            open = None;
            if seen > limit {
                break;
            }
            while let Some((dir, w)) = stack.pop() {
                match std::fs::read_dir(&dir) {
                    Ok(r) => {
                        open = Some((r, w));
                        break;
                    }
                    Err(_) => {
                        out.complete = false;
                        if let Within::Cache(i) = w {
                            parts[i].doubt = true;
                        }
                    }
                }
            }
        }
        // A folder that wasn't read to its end may hold something else as well.
        parts.retain(|p| !p.doubt && p.bytes > 0 && out.complete);
        parts.sort_by_key(|p| p.path.to_lowercase());
        out.inside.cache = parts.iter().map(|p| p.bytes).sum();
        out.inside.cache_folders = parts
            .into_iter()
            .map(|p| CacheFolder {
                path: p.path,
                bytes: p.bytes,
                files: p.files,
                changed_at: p.newest.map(residue_core::time::rfc3339),
            })
            .collect();
        out.changed_at = newest.map(residue_core::time::rfc3339);
        Some(out)
    }
}

/// What is inside a folder right now.
pub fn folder_facts(path: &str) -> Option<FolderFacts> {
    folders::facts(path)
}
