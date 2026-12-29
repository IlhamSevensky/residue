//! A made-up machine for the scan's tests.
#![allow(dead_code)]

pub mod pc;

use std::collections::HashMap;

use residue_core::protect::ProtectedRoots;
use residue_core::system::*;
use residue_core::*;
use residue_scan::ScanConfig;

#[derive(Default, Clone)]
pub struct Fake {
    pub files: HashMap<String, PathState>,
    pub drives: HashMap<char, DriveKind>,
    pub run: Vec<RunValue>,
    pub uninstall: Vec<UninstallEntry>,
    pub services: Vec<ServiceEntry>,
    pub shortcuts: Vec<ShortcutEntry>,
    /// Parts of the shortcuts source that could not be read.
    pub shortcut_errors: Vec<String>,
    /// Folders that exist but whose contents can't be read now (folder_facts returns None).
    pub unreadable: Vec<String>,
    pub tasks: Vec<TaskEntry>,
    pub app_paths: Vec<AppPathEntry>,
    pub shared: Vec<SharedDllEntry>,
    pub open_with: Vec<OpenWithEntry>,
    pub file_types: Vec<ProgIdEntry>,
    pub fonts: Vec<FontEntry>,
    pub classes: Vec<ClassEntry>,
    /// Keys in a maker's key, by its lower-case name.
    pub vendor_keys: HashMap<String, Vec<String>>,
    pub dirs: HashMap<String, Vec<DirEntry>>,
    /// Days since a folder changed, by lower-case path.
    pub idle: HashMap<String, u32>,
    pub families: Vec<String>,
    pub store: Vec<StorePackage>,
    /// What every program that uses the network loads.
    pub network: Vec<String>,
    pub user_keys: Vec<String>,
    pub msi: Option<Vec<String>>,
    /// Files in a folder, by lower-case folder path.
    pub file_names: HashMap<String, Vec<String>>,
    /// Text files, by lower-case path.
    pub texts: HashMap<String, String>,
    pub facts: HashMap<String, FolderFacts>,
    pub running: Vec<String>,
    /// Programs with an open file, by lower-case folder path.
    pub open: HashMap<String, Vec<String>>,
    pub remembered: Vec<String>,
    /// Environment variables beyond the fixed ones in `env`.
    pub env_list: Vec<(String, String)>,
    pub sounds: Vec<SoundEntry>,
    pub firewall: Vec<FirewallRule>,
    pub msi_records: Vec<MsiRecord>,
    /// What refers to the Package Cache; `None` when it can't be read.
    pub refs: Option<Vec<String>>,
    /// Registry keys that exist, as `HKCU\\...`, lower case.
    pub keys: Vec<String>,
    /// The maker that a program names in its file, by lower-case path.
    pub makers: HashMap<String, String>,
    /// The installed apps list can't be read.
    pub no_list: bool,
    pub named: Vec<NamedFiles>,
    pub default_apps: Vec<RegisteredApp>,
    pub extensions: Vec<ExtensionEntry>,
    /// The texts in a key, by its path as in `keys`.
    pub key_texts: HashMap<String, Vec<String>>,
    /// The keys directly in a key without values.
    pub only_keys: HashMap<String, Vec<String>>,
    /// The files of Windows Installer's products, by the product's code.
    pub msi_files: Vec<(String, String)>,
}

impl Fake {
    pub fn new() -> Self {
        let mut f = Fake::default();
        f.drives.insert('c', DriveKind::Fixed);
        f.drives.insert('d', DriveKind::Fixed);
        f.drives.insert('e', DriveKind::Removable);
        f.drives.insert('n', DriveKind::Network);
        f.msi = Some(vec!["{11111111-1111-1111-1111-111111111111}".into()]);
        f
    }
    pub fn exists(mut self, p: &str) -> Self {
        self.files.insert(p.to_lowercase(), PathState::Exists);
        self
    }
    pub fn unreadable(mut self, p: &str) -> Self {
        self.files.insert(p.to_lowercase(), PathState::Unreadable);
        self
    }
    pub fn run(mut self, name: &str, cmd: &str) -> Self {
        self.run.push(RunValue {
            hive: Hive::CurrentUser,
            view: RegView::Native64,
            key: r"Software\Microsoft\Windows\CurrentVersion\Run".into(),
            name: name.into(),
            command: cmd.into(),
        });
        self
    }
}

impl SystemView for Fake {
    fn path_state(&self, path: &str) -> PathState {
        let gone = match self.drive_kind(path) {
            DriveKind::Absent if paths::is_drive_absolute(path) => PathState::Unreadable,
            _ => PathState::Missing,
        };
        *self.files.get(&path.to_lowercase()).unwrap_or(&gone)
    }
    fn drive_kind(&self, path: &str) -> DriveKind {
        let c = path.chars().next().unwrap_or('?').to_ascii_lowercase();
        *self.drives.get(&c).unwrap_or(&DriveKind::Absent)
    }
    fn env(&self, name: &str) -> Option<String> {
        if let Some((_, v)) = self.env_list.iter().find(|(n, _)| n == name) {
            return Some(v.clone());
        }
        match name.to_lowercase().as_str() {
            "programfiles" => Some(r"C:\Program Files".into()),
            "appdata" => Some(r"C:\Users\Ann\AppData\Roaming".into()),
            "localappdata" => Some(r"C:\Users\Ann\AppData\Local".into()),
            "systemroot" | "windir" => Some(r"C:\Windows".into()),
            "userprofile" => Some(r"C:\Users\Ann".into()),
            "programdata" => Some(r"C:\ProgramData".into()),
            _ => None,
        }
    }
    fn sounds(&self) -> Result<Read<SoundEntry>, SourceError> {
        Ok(Read::ok(self.sounds.clone()))
    }
    fn firewall_rules(&self) -> Result<Read<FirewallRule>, SourceError> {
        Ok(Read::ok(self.firewall.clone()))
    }
    fn msi_records(&self) -> Result<Vec<MsiRecord>, SourceError> {
        Ok(self.msi_records.clone())
    }
    fn package_refs(&self) -> Result<Vec<String>, SourceError> {
        self.refs.clone().ok_or_else(|| SourceError::new("denied"))
    }
    fn key_exists(&self, hive: Hive, key: &str) -> Option<bool> {
        let k = format!(r"{}\{key}", hive.short()).to_lowercase();
        Some(self.keys.contains(&k))
    }
    fn named_files(&self) -> Result<Read<NamedFiles>, SourceError> {
        Ok(Read::ok(self.named.clone()))
    }
    fn extensions(&self) -> Result<Read<ExtensionEntry>, SourceError> {
        Ok(Read::ok(self.extensions.clone()))
    }
    fn registered_apps(&self) -> Result<Read<RegisteredApp>, SourceError> {
        Ok(Read::ok(self.default_apps.clone()))
    }
    fn key_texts(&self, hive: Hive, key: &str) -> Option<Vec<String>> {
        let k = format!(r"{}\{key}", hive.short()).to_lowercase();
        self.key_texts.get(&k).cloned()
    }
    fn only_keys_in(&self, hive: Hive, key: &str) -> Option<Vec<String>> {
        let k = format!(r"{}\{key}", hive.short()).to_lowercase();
        self.only_keys.get(&k).cloned()
    }
    fn value_exists(&self, hive: Hive, key: &str, name: &str) -> Option<bool> {
        let is = |t: &Target| {
            let it = matches!(t, Target::RegValue { hive: h, key: k, name: n, .. }
                if *h == hive && k.eq_ignore_ascii_case(key) && n.eq_ignore_ascii_case(name));
            it
        };
        let rule = key.ends_with("FirewallRules") && self.firewall.iter().any(|r| r.id == name);
        let listed = |r: &RegisteredApp| r.hive == hive && r.key == key && r.name == name;
        let default = self.default_apps.iter().any(listed);
        Some(rule || default || self.named.iter().any(|n| is(&n.target)))
    }
    fn run_values(&self) -> Result<Read<RunValue>, SourceError> {
        Ok(Read::ok(self.run.clone()))
    }
    fn uninstall_entries(&self) -> Result<Read<UninstallEntry>, SourceError> {
        if self.no_list {
            return Err(SourceError::new("denied"));
        }
        Ok(Read::ok(self.uninstall.clone()))
    }
    fn services(&self) -> Result<Read<ServiceEntry>, SourceError> {
        Ok(Read::ok(self.services.clone()))
    }
    fn shortcuts(&self) -> Result<Read<ShortcutEntry>, SourceError> {
        Ok(Read {
            items: self.shortcuts.clone(),
            errors: self.shortcut_errors.clone(),
        })
    }
    fn tasks(&self) -> Result<Read<TaskEntry>, SourceError> {
        Ok(Read::ok(self.tasks.clone()))
    }
    fn app_paths(&self) -> Result<Read<AppPathEntry>, SourceError> {
        Ok(Read::ok(self.app_paths.clone()))
    }
    fn shared_dlls(&self) -> Result<Read<SharedDllEntry>, SourceError> {
        Ok(Read::ok(self.shared.clone()))
    }
    fn open_with(&self) -> Result<Read<OpenWithEntry>, SourceError> {
        Ok(Read::ok(self.open_with.clone()))
    }
    fn user_file_types(&self) -> Result<Read<ProgIdEntry>, SourceError> {
        Ok(Read::ok(self.file_types.clone()))
    }
    fn class_entries(&self) -> Result<Read<ClassEntry>, SourceError> {
        Ok(Read::ok(self.classes.clone()))
    }
    fn user_vendor_keys(&self, vendor: &str) -> Vec<String> {
        self.vendor_keys
            .get(&vendor.to_lowercase())
            .cloned()
            .unwrap_or_default()
    }
    fn fonts(&self) -> Result<Read<FontEntry>, SourceError> {
        Ok(Read::ok(self.fonts.clone()))
    }
    fn list_dirs(&self, root: &str) -> Result<Vec<DirEntry>, SourceError> {
        Ok(self
            .dirs
            .get(&root.to_lowercase())
            .cloned()
            .unwrap_or_default())
    }
    fn open_in(&self, path: &str) -> Vec<String> {
        self.open
            .get(&path.to_lowercase())
            .cloned()
            .unwrap_or_default()
    }
    fn idle_days(&self, path: &str) -> Option<u32> {
        self.idle.get(&path.to_lowercase()).copied()
    }
    fn folder_facts(&self, path: &str) -> Option<FolderFacts> {
        if self.unreadable.iter().any(|p| p.eq_ignore_ascii_case(path)) {
            return None;
        }
        Some(
            self.facts
                .get(&path.to_lowercase())
                .cloned()
                .unwrap_or(FolderFacts {
                    bytes: 1024,
                    files: 1,
                    complete: true,
                    ..Default::default()
                }),
        )
    }
    fn running_programs(&self) -> Result<Vec<String>, SourceError> {
        Ok(self.running.clone())
    }
    fn remembered_programs(&self) -> Vec<String> {
        self.remembered.clone()
    }
    fn store_packages(&self) -> Result<Vec<StorePackage>, SourceError> {
        Ok(self.store.clone())
    }
    fn network_parts(&self) -> Vec<String> {
        self.network.clone()
    }
    fn store_families(&self) -> Result<Vec<String>, SourceError> {
        Ok(self.families.clone())
    }
    fn user_software_keys(&self) -> Result<Vec<String>, SourceError> {
        Ok(self.user_keys.clone())
    }
    fn msi_product_codes(&self) -> Result<Vec<String>, SourceError> {
        self.msi
            .clone()
            .ok_or_else(|| SourceError::new("not readable"))
    }
    fn msi_files_in(&self, folders: &[String]) -> Vec<(String, String)> {
        let is_in = |f: &str| folders.iter().any(|d| paths::is_within(f, d));
        let all = self.msi_files.iter();
        all.filter(|(_, f)| is_in(f)).cloned().collect()
    }
    fn program_maker(&self, path: &str) -> Option<String> {
        self.makers.get(&path.to_lowercase()).cloned()
    }
    fn os_description(&self) -> String {
        "Fake".into()
    }
    fn is_elevated(&self) -> bool {
        false
    }
    fn list_files(&self, dir: &str) -> Vec<String> {
        self.file_names
            .get(&dir.to_lowercase())
            .cloned()
            .unwrap_or_default()
    }
    fn read_text(&self, path: &str) -> Option<String> {
        self.texts.get(&path.to_lowercase()).cloned()
    }
    fn env_vars(&self) -> Vec<(String, String)> {
        self.env_list.clone()
    }
}

pub fn config() -> ScanConfig {
    ScanConfig {
        roots: ProtectedRoots {
            never_inside: vec![r"C:\Windows".into()],
            never_exact: vec![r"C:\Program Files".into()],
        },
        windows_dir: Some(r"C:\Windows".into()),
        ..Default::default()
    }
}
