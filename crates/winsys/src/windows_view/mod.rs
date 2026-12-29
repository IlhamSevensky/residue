//! The Windows readers. Read-only.

mod classes;
mod com;
mod folders;
pub(crate) mod inbox;
mod maker;
mod packages;
mod registry;
mod shortcuts;
mod tasks;
mod traces;

use crate::Listed;
use std::cell::RefCell;
use std::collections::HashMap;
use std::io;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use residue_core::model::{Hive, RegView};
use residue_core::system::*;
use residue_core::FolderFacts;
use windows::core::{PCWSTR, PWSTR};
use winreg::enums::*;
use winreg::RegKey;

pub use folders::facts as folder_facts;
use registry::{
    describe, listed, number_value, open, places, root, shown_path, text_value, verb_commands,
};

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
pub struct WindowsView {
    ahead: Ahead,
    /// Whether each drive can be unplugged, and when that was asked: a scan asks for
    /// thousands of paths.
    unplugs: RefCell<HashMap<char, (Instant, bool)>>,
}

impl WindowsView {
    pub fn new() -> Self {
        WindowsView::default()
    }

    /// For a scan, which needs everything: starts on the sources that Windows is slow
    /// with right away, next to the others.
    pub fn for_scan() -> Self {
        WindowsView {
            ahead: Ahead {
                tasks: Early::start(tasks::read),
                shortcuts: Early::start(shortcuts::read),
                packages: Early::start(crate::store::packages),
            },
            ..Self::default()
        }
    }

    fn unplugs(&self, letter: char) -> bool {
        let mut known = self.unplugs.borrow_mut();
        let old = known.get(&letter).copied();
        if let Some((_, u)) = old.filter(|(at, _)| at.elapsed() < Duration::from_secs(5)) {
            return u;
        }
        let u = crate::drives::unplugs(letter);
        known.insert(letter, (Instant::now(), u));
        u
    }
}

/// What is being read on threads of its own.
#[derive(Debug, Default)]
struct Ahead {
    tasks: Early<Result<Read<TaskEntry>, SourceError>>,
    shortcuts: Early<Result<Read<ShortcutEntry>, SourceError>>,
    packages: Early<Result<Vec<StorePackage>, SourceError>>,
}

/// An answer that may be on its way. It is given once; who asks again wants a new one.
#[derive(Debug)]
struct Early<T>(RefCell<Option<JoinHandle<T>>>);

impl<T> Default for Early<T> {
    fn default() -> Self {
        Early(RefCell::new(None))
    }
}

impl<T: Send + 'static> Early<T> {
    fn start(read: fn() -> T) -> Self {
        // Without a thread it is read when it is asked for.
        Early(RefCell::new(std::thread::Builder::new().spawn(read).ok()))
    }

    fn or_read(&self, read: fn() -> T) -> T {
        let early = self.0.take().and_then(|t| t.join().ok());
        early.unwrap_or_else(read)
    }
}

/// Whether a path goes through a link whose own place can't be reached, such as a folder on
/// a drive that is unplugged, or that is on a drive that comes and goes. What is in there is
/// not gone.
fn is_behind_a_link(view: &WindowsView, path: &str) -> bool {
    let above = std::path::Path::new(path).ancestors().skip(1);
    for dir in above {
        match std::fs::symlink_metadata(dir) {
            // A link can also be further up.
            Ok(_) => {
                let Ok(real) = std::fs::canonicalize(dir) else {
                    return true;
                };
                let real = real.to_string_lossy();
                // Another PC, not drive U.
                if real.starts_with(r"\\?\UNC\") {
                    return true;
                }
                let real = real.strip_prefix(r"\\?\").unwrap_or(&real);
                let same = real.get(..2).zip(path.get(..2));
                return same.is_none_or(|(a, b)| !a.eq_ignore_ascii_case(b))
                    && view.drive_kind(real) != DriveKind::Fixed;
            }
            Err(e) if matches!(e.raw_os_error(), Some(2 | 3)) => {}
            Err(_) => return true,
        }
    }
    // Not even the drive is there.
    residue_core::paths::is_drive_absolute(path)
}

pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Looks at files, always with the rights that the person's programs have. Any of those can
/// say where an app is, and make a link there to what another person has.
fn usual<T>(look: impl FnOnce() -> T) -> Option<T> {
    crate::rights::with_usual_rights(look).ok()
}

impl WindowsView {
    fn state_of(&self, path: &str) -> PathState {
        match std::fs::symlink_metadata(path) {
            Ok(_) => PathState::Exists,
            Err(e) => match e.raw_os_error() {
                // Only these two are about the file. Others with the same meaning for Rust
                // are about a drive or another PC that isn't there now.
                // Nor is a name that isn't text: what was read is another one then.
                Some(2 | 3)
                    if !path.contains(char::REPLACEMENT_CHARACTER)
                        && !is_behind_a_link(self, path) =>
                {
                    PathState::Missing
                }
                _ => PathState::Unreadable,
            },
        }
    }
}

impl SystemView for WindowsView {
    fn path_state(&self, path: &str) -> PathState {
        usual(|| self.state_of(path)).unwrap_or(PathState::Unreadable)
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
            // DRIVE_FIXED, which most hard disks in a USB case are too.
            3 if self.unplugs(letter.to_ascii_uppercase()) => DriveKind::Removable,
            3 => DriveKind::Fixed,
            2 => DriveKind::Removable, // DRIVE_REMOVABLE
            4 => DriveKind::Network,   // DRIVE_REMOTE
            1 => DriveKind::Absent,    // DRIVE_NO_ROOT_DIR
            _ => DriveKind::Other,
        }
    }

    fn env(&self, name: &str) -> Option<String> {
        crate::places::variable(name)
    }

    fn env_vars(&self) -> Vec<(String, String)> {
        crate::places::variables()
    }

    fn run_values(&self) -> Result<Read<RunValue>, SourceError> {
        let mut out = Read::default();
        for (hive, view, flag) in places() {
            for key in RUN_KEYS {
                let Some(k) = open(hive, key, flag, &mut out.errors) else {
                    continue;
                };
                for v in k.values() {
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
                                command: crate::short::with_long_names(command),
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
            let Some(base) = open(hive, UNINSTALL_KEY, flag, &mut out.errors) else {
                continue;
            };
            opened_any = true;
            for name in base.keys() {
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
                let release_type = text_value(&k, "ReleaseType").to_lowercase();
                out.items.push(UninstallEntry {
                    hive: Some(hive),
                    view: Some(view),
                    key: shown_path(view, hive, &format!(r"{UNINSTALL_KEY}\{name}")),
                    key_name: name.clone(),
                    display_name: text_value(&k, "DisplayName"),
                    publisher: text_value(&k, "Publisher"),
                    install_location: text_value(&k, "InstallLocation"),
                    uninstall_string: text_value(&k, "UninstallString"),
                    quiet_uninstall_string: text_value(&k, "QuietUninstallString"),
                    windows_installer: number_value(&k, "WindowsInstaller") == 1,
                    system_component: number_value(&k, "SystemComponent") == 1,
                    is_update: !text_value(&k, "ParentKeyName").is_empty()
                        || release_type.contains("update")
                        || release_type.contains("hotfix"),
                    version: text_value(&k, "DisplayVersion"),
                    estimated_kb: number_value(&k, "EstimatedSize"),
                    install_date: text_value(&k, "InstallDate"),
                    no_remove: number_value(&k, "NoRemove") == 1,
                    display_icon: text_value(&k, "DisplayIcon"),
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
        for name in listed(base.keys(), SERVICES_KEY, &mut out.errors) {
            let k = match base.open_subkey_with_flags(&name, KEY_READ) {
                Ok(k) => k,
                Err(e) => {
                    out.errors.push(format!("{name}: {}", describe(&e)));
                    continue;
                }
            };
            let kind = match k.get_value::<u32, _>("Type") {
                Ok(kind) => kind,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => {
                    out.errors.push(format!("{name}: {}", describe(&e)));
                    continue;
                }
            };
            let image_path = text_value(&k, "ImagePath");
            if image_path.is_empty() {
                continue;
            }
            let service_dll = k
                .open_subkey_with_flags("Parameters", KEY_READ)
                .ok()
                .map(|p| text_value(&p, "ServiceDll"))
                .unwrap_or_default();
            out.items.push(ServiceEntry {
                name: name.clone(),
                display_name: text_value(&k, "DisplayName"),
                image_path: image_path.trim_start_matches(r"\??\").to_string(),
                service_dll,
                // SERVICE_KERNEL_DRIVER 1, FILE_SYSTEM_DRIVER 2, ADAPTER 4, RECOGNIZER_DRIVER 8
                is_driver: kind & 0x0F != 0,
            });
        }
        Ok(out)
    }

    fn shortcuts(&self) -> Result<Read<ShortcutEntry>, SourceError> {
        self.ahead.shortcuts.or_read(shortcuts::read)
    }

    fn tasks(&self) -> Result<Read<TaskEntry>, SourceError> {
        self.ahead.tasks.or_read(tasks::read)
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
            let Some(k) = open(hive, APP_PATHS_KEY, flag, &mut out.errors) else {
                continue;
            };
            for name in listed(k.keys(), APP_PATHS_KEY, &mut out.errors) {
                match k.open_subkey_with_flags(&name, KEY_READ | flag) {
                    Ok(sub) => {
                        let full = format!("{APP_PATHS_KEY}\\{name}");
                        out.items.push(AppPathEntry {
                            hive,
                            view,
                            key: shown_path(view, hive, &full),
                            exe_name: name,
                            path: text_value(&sub, ""),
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
            let Some(k) = open(hive, SHARED_DLLS_KEY, flag, &mut out.errors) else {
                continue;
            };
            for (name, _) in listed(k.values(), SHARED_DLLS_KEY, &mut out.errors) {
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
            // 32-bit programs see the very same key here.
            if view == RegView::Wow32 {
                continue;
            }
            let Some(k) = open(hive, KEY, flag, &mut out.errors) else {
                continue;
            };
            for name in listed(k.keys(), KEY, &mut out.errors) {
                let Ok(shell) = k.open_subkey_with_flags(format!(r"{name}\shell"), KEY_READ | flag)
                else {
                    continue;
                };
                let commands = verb_commands(&shell, flag);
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
        for name in listed(classes.keys(), KEY, &mut out.errors) {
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
            let commands = verb_commands(&shell, 0);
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
            let mut found = classes::classes_in(&classes, flag);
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
            let Some(k) = open(hive, KEY, KEY_WOW64_64KEY, &mut out.errors) else {
                continue;
            };
            for (name, value) in k.values().flatten() {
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
        for app in all.keys().flatten() {
            let Ok(events) = all.open_subkey_with_flags(&app, KEY_READ) else {
                out.errors.push(format!("{app}: could not be read"));
                continue;
            };
            for event in events.keys().flatten() {
                let current = format!(r"{event}\.Current");
                let Ok(k) = events.open_subkey_with_flags(&current, KEY_READ) else {
                    continue;
                };
                out.items.push(SoundEntry {
                    key: format!(r"{KEY}\{app}\{current}"),
                    app: app.clone(),
                    event,
                    file: text_value(&k, ""),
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
        for v in k.values() {
            match v {
                Ok((id, value)) => {
                    let text = <String as winreg::types::FromRegValue>::from_reg_value(&value);
                    if let Ok(text) = text.map(crate::short::with_long_names) {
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
        for packed in k.keys().flatten() {
            let Some(code) = crate::unpack_code(&packed) else {
                continue;
            };
            let name = k
                .open_subkey_with_flags(format!(r"{packed}\InstallProperties"), KEY_READ)
                .map(|p| text_value(&p, "DisplayName"))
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
        packages::references().map_err(|e| {
            SourceError::new(format!(
                "What refers to the Package Cache could not be read in full: {}",
                describe(&e)
            ))
        })
    }

    fn list_dirs(&self, root: &str) -> Result<Vec<DirEntry>, SourceError> {
        let no = || {
            Err(SourceError::new(
                "Windows did not say which rights Residue has",
            ))
        };
        usual(|| folders::list(root)).unwrap_or_else(no)
    }

    fn idle_days(&self, path: &str) -> Option<u32> {
        usual(|| folders::idle_days(path))?
    }

    fn folder_facts(&self, path: &str) -> Option<FolderFacts> {
        usual(|| folders::facts(path))?
    }

    fn made_at(&self, path: &str) -> Option<u64> {
        let about = usual(|| std::fs::symlink_metadata(path).ok())??;
        let made = about.created().ok()?;
        let since = made.duration_since(std::time::UNIX_EPOCH).ok()?;
        Some(since.as_millis() as u64)
    }

    fn open_in(&self, path: &str) -> Vec<String> {
        // Enough to meet the files that a running app keeps open, and quick.
        const MOST: usize = 1_000;
        crate::who_has_open(std::path::Path::new(path), MOST, true)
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
        let files = || {
            let all = std::fs::read_dir(dir).into_iter().flatten().flatten();
            all.filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
                .filter_map(|e| e.file_name().into_string().ok())
                .collect()
        };
        usual(files).unwrap_or_default()
    }

    fn read_text(&self, path: &str) -> Option<String> {
        usual(|| {
            // Launcher manifests are small; anything big is not one.
            let meta = std::fs::metadata(path).ok()?;
            if !meta.is_file() || meta.len() > 2 * 1024 * 1024 {
                return None;
            }
            std::fs::read_to_string(path).ok()
        })?
    }

    fn key_exists(&self, hive: Hive, key: &str) -> Option<bool> {
        // The path is the real one, WOW6432Node included, so no other view.
        match root(hive).open_subkey_with_flags(key, KEY_QUERY_VALUE | KEY_WOW64_64KEY) {
            Ok(_) => Some(true),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Some(false),
            Err(_) => None,
        }
    }

    fn key_written(&self, hive: Hive, key: &str) -> Option<u64> {
        let key = root(hive).open_subkey_with_flags(key, KEY_QUERY_VALUE | KEY_WOW64_64KEY);
        crate::trace::written(&key.ok()?)
    }

    fn named_files(&self) -> Result<Read<NamedFiles>, SourceError> {
        Ok(traces::named_files())
    }

    fn extensions(&self) -> Result<Read<ExtensionEntry>, SourceError> {
        Ok(traces::extensions())
    }

    fn registered_apps(&self) -> Result<Read<RegisteredApp>, SourceError> {
        Ok(traces::registered_apps())
    }

    fn key_texts(&self, hive: Hive, key: &str) -> Option<Vec<String>> {
        traces::key_texts(hive, key)
    }

    fn only_keys_in(&self, hive: Hive, key: &str) -> Option<Vec<String>> {
        traces::only_keys_in(hive, key)
    }

    fn value_exists(&self, hive: Hive, key: &str, name: &str) -> Option<bool> {
        traces::value_exists(hive, key, name)
    }

    fn store_families(&self) -> Result<Vec<String>, SourceError> {
        let repo = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository";
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        // A subkey that is not there means no entries of that kind, which is not a failure. Any
        // other read error means the list could be short, and a short list would make a Store
        // app that is still installed look uninstalled, so the whole source is left unknown.
        let open = |sub: &str| -> Result<Option<Vec<std::io::Result<String>>>, SourceError> {
            match hkcu.open_subkey_with_flags(format!(r"{repo}\{sub}"), KEY_READ) {
                Ok(k) => Ok(Some(k.keys().collect())),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(_) => Err(SourceError::new("The Store app list could not be read")),
            }
        };
        fold_store_families(open("Families")?, open("Packages")?)
    }

    fn network_parts(&self) -> Vec<String> {
        crate::store::network_parts()
    }

    fn store_packages(&self) -> Result<Vec<StorePackage>, SourceError> {
        self.ahead.packages.or_read(crate::store::packages)
    }

    fn user_vendor_keys(&self, vendor: &str) -> Vec<String> {
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(format!(r"Software\{vendor}"), KEY_READ)
            .map(|k| k.keys().flatten().collect())
            .unwrap_or_default()
    }

    fn msi_product_files(&self, code: &str) -> Vec<String> {
        crate::store::msi_files(code)
    }

    fn msi_files_in(&self, folders: &[String]) -> Vec<(String, String)> {
        crate::store::msi_files_in(folders)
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
        Ok(k.keys().flatten().collect())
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
        // That is what everyone and this person have. A line for everyone can also be about
        // what someone else has. If that per-person list could not be read in full, a product
        // that is still installed would look unregistered, so the whole source backs off
        // (the scan then treats MSI as unknown rather than complete-but-short).
        match crate::store::msi_products_of_people() {
            Some(more) => out.extend(more),
            None => {
                return Err(SourceError::new(
                    "Could not read every person's installed products",
                ))
            }
        }
        Ok(out)
    }

    fn program_maker(&self, path: &str) -> Option<String> {
        usual(|| maker::of_program(path))?
    }
    fn os_description(&self) -> String {
        let k = RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
        let Ok(k) = k else { return "Windows".into() };
        let build: u32 = text_value(&k, "CurrentBuildNumber").parse().unwrap_or(0);
        let display = text_value(&k, "DisplayVersion");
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
        crate::rights::is_elevated().unwrap_or(false)
    }
}

/// Builds the Store family list from the two `Repository` subkeys. `None` for a subkey that is
/// not there (no entries of that kind, not a failure); `Some(names)` holds that subkey's keys,
/// each a read that may have failed. Any failed read makes the whole list unknown (`Err`),
/// because a short list would make a Store app that is still installed look uninstalled.
fn fold_store_families(
    families: Option<Vec<std::io::Result<String>>>,
    packages: Option<Vec<std::io::Result<String>>>,
) -> Result<Vec<String>, SourceError> {
    let err = || SourceError::new("The Store app list could not be read");
    let mut out = Vec::new();
    for name in families.into_iter().flatten() {
        out.push(name.map_err(|_| err())?);
    }
    // Full package names are Name_Version_Arch_ResourceId_PublisherHash; the family name is
    // Name_PublisherHash.
    for full in packages.into_iter().flatten() {
        let full = full.map_err(|_| err())?;
        let parts: Vec<&str> = full.split('_').collect();
        if parts.len() >= 5 {
            out.push(format!("{}_{}", parts[0], parts[parts.len() - 1]));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::fold_store_families;
    use std::io::{Error, ErrorKind};

    #[test]
    fn a_partial_store_read_is_unknown_not_short() {
        let ok = |s: &str| Ok(s.to_string());
        // Neither subkey present: no Store apps, not a failure.
        assert_eq!(
            fold_store_families(None, None).unwrap(),
            Vec::<String>::new()
        );
        // A full read derives the family name from each full package name.
        let fams = fold_store_families(
            Some(vec![ok("Contoso.App_abc123")]),
            Some(vec![ok("Contoso.App_1.0.0.0_x64__abc123")]),
        )
        .unwrap();
        assert_eq!(
            fams,
            vec![
                "Contoso.App_abc123".to_string(),
                "Contoso.App_abc123".to_string()
            ]
        );
        // One key that could not be read leaves the whole list unknown, so an installed app
        // can't be made to look uninstalled.
        assert!(fold_store_families(
            Some(vec![
                ok("Contoso.App_abc123"),
                Err(Error::from(ErrorKind::PermissionDenied))
            ]),
            None,
        )
        .is_err());
    }
}
