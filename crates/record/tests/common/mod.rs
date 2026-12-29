//! A made-up PC, and what Windows reports while something is installed on it.
#![allow(dead_code)]

use std::collections::BTreeSet;

use residue_core::app::*;
use residue_core::system::*;
use residue_core::trace::{Change, Event, Key};
use residue_core::*;
use residue_record::baseline::{self, Baseline};
use residue_record::ledger::Ledger;
use residue_record::recording::{build, Input, Interruption, Output};

pub const PF: &str = r"C:\Program Files";
pub const DATA: &str = r"C:\ProgramData";
pub const ROAM: &str = r"C:\Users\Ann\AppData\Roaming";
pub const LOCAL: &str = r"C:\Users\Ann\AppData\Local";
pub const UNINSTALL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
pub const SETUP: u32 = 10;
pub const OTHER: u32 = 20;

/// Files by path (a folder is there when it holds something), keys, and lists.
#[derive(Default, Clone)]
pub struct Pc {
    /// When something was last written in every folder.
    pub written: Option<String>,
    /// When something was written in a key, in milliseconds since 1970.
    pub written_keys: Vec<(String, u64)>,
    /// One line of Installed apps can't be read.
    pub a_locked_line: bool,
    pub files: BTreeSet<String>,
    pub keys: Vec<Key>,
    pub uninstall: Vec<UninstallEntry>,
    pub run: Vec<RunValue>,
    pub services: Vec<ServiceEntry>,
    pub tasks: Vec<TaskEntry>,
    pub no_startup_list: bool,
    /// When folders were made, in milliseconds since 1970.
    pub made: Vec<(String, u64)>,
    /// Folders that the person can't look into.
    pub closed: Vec<String>,
}

pub fn under(path: &str, dir: &str) -> bool {
    path.to_lowercase()
        .starts_with(&format!("{}\\", dir.trim_end_matches('\\').to_lowercase()))
}

impl Pc {
    pub fn file(&mut self, p: &str) -> &mut Self {
        self.files.insert(p.into());
        self
    }
    pub fn key(&mut self, hive: Hive, path: &str) -> &mut Self {
        self.keys.push(Key {
            hive,
            path: path.into(),
        });
        self
    }
    pub fn app(&mut self, name: &str, version: &str, dir: &str) -> &mut Self {
        self.uninstall.retain(|e| e.key_name != name);
        self.uninstall.push(UninstallEntry {
            hive: Some(Hive::LocalMachine),
            view: Some(RegView::Native64),
            key: format!(r"{UNINSTALL}\{name}"),
            key_name: name.into(),
            display_name: name.into(),
            version: version.into(),
            uninstall_string: format!(r#""{dir}\uninstall.exe""#),
            install_location: dir.into(),
            ..Default::default()
        });
        self.file(&format!(r"{dir}\uninstall.exe"))
            .file(&format!(r"{dir}\{name}.exe"))
    }
    pub fn starts(&mut self, name: &str, program: &str) -> &mut Self {
        self.run.push(RunValue {
            hive: Hive::CurrentUser,
            view: RegView::Native64,
            key: r"Software\Microsoft\Windows\CurrentVersion\Run".into(),
            name: name.into(),
            command: format!("\"{program}\""),
        });
        self
    }
    pub fn drop_app(&mut self, name: &str) -> &mut Self {
        self.uninstall.retain(|e| e.key_name != name);
        self
    }
    pub fn drop_dir(&mut self, dir: &str) -> &mut Self {
        self.files.retain(|f| !under(f, dir));
        self
    }
}

impl SystemView for Pc {
    fn path_state(&self, path: &str) -> PathState {
        if self.closed.iter().any(|c| under(path, c)) {
            return PathState::Unreadable;
        }
        let hit = |f: &String| f.eq_ignore_ascii_case(path) || under(f, path);
        if self.files.contains(path) || self.files.iter().any(hit) {
            PathState::Exists
        } else {
            PathState::Missing
        }
    }
    fn made_at(&self, path: &str) -> Option<u64> {
        let hit = |m: &&(String, u64)| m.0.eq_ignore_ascii_case(path);
        self.made.iter().find(hit).map(|m| m.1)
    }
    fn drive_kind(&self, _: &str) -> DriveKind {
        DriveKind::Fixed
    }
    fn env(&self, n: &str) -> Option<String> {
        let v = match n {
            "ProgramFiles" => PF,
            "ProgramData" => DATA,
            "APPDATA" => ROAM,
            "LOCALAPPDATA" => LOCAL,
            "TEMP" => r"C:\Users\Ann\AppData\Local\Temp",
            "USERPROFILE" => r"C:\Users\Ann",
            "SystemRoot" => r"C:\Windows",
            "SystemDrive" => "C:",
            _ => return None,
        };
        Some(v.into())
    }
    fn run_values(&self) -> Result<Read<RunValue>, SourceError> {
        if self.no_startup_list {
            return Err(SourceError::new("access denied"));
        }
        Ok(Read::ok(self.run.clone()))
    }
    fn uninstall_entries(&self) -> Result<Read<UninstallEntry>, SourceError> {
        let mut read = Read::ok(self.uninstall.clone());
        if self.a_locked_line {
            read.errors.push("Locked: Access is denied.".into());
        }
        Ok(read)
    }
    fn services(&self) -> Result<Read<ServiceEntry>, SourceError> {
        Ok(Read::ok(self.services.clone()))
    }
    fn shortcuts(&self) -> Result<Read<ShortcutEntry>, SourceError> {
        Ok(Read::default())
    }
    fn tasks(&self) -> Result<Read<TaskEntry>, SourceError> {
        Ok(Read::ok(self.tasks.clone()))
    }
    fn app_paths(&self) -> Result<Read<AppPathEntry>, SourceError> {
        Ok(Read::default())
    }
    fn shared_dlls(&self) -> Result<Read<SharedDllEntry>, SourceError> {
        Ok(Read::default())
    }
    fn open_with(&self) -> Result<Read<OpenWithEntry>, SourceError> {
        Ok(Read::default())
    }
    fn user_file_types(&self) -> Result<Read<ProgIdEntry>, SourceError> {
        Ok(Read::default())
    }
    fn fonts(&self) -> Result<Read<FontEntry>, SourceError> {
        Ok(Read::default())
    }
    fn list_dirs(&self, root: &str) -> Result<Vec<DirEntry>, SourceError> {
        let root = root.trim_end_matches('\\');
        if self.path_state(root) == PathState::Missing {
            return Err(SourceError::new("not found"));
        }
        let names: BTreeSet<&str> = self
            .files
            .iter()
            .filter(|f| under(f, root))
            .filter_map(|f| f[root.len() + 1..].split_once('\\'))
            .map(|(d, _)| d)
            .collect();
        Ok(names
            .into_iter()
            .map(|name| DirEntry {
                path: format!(r"{root}\{name}"),
                name: name.into(),
                is_link: false,
            })
            .collect())
    }
    fn list_files(&self, dir: &str) -> Vec<String> {
        self.files
            .iter()
            .filter(|f| under(f, dir))
            .map(|f| f[dir.len() + 1..].to_string())
            .filter(|f| !f.contains('\\'))
            .collect()
    }
    fn folder_facts(&self, path: &str) -> Option<FolderFacts> {
        if self.files.contains(path) {
            return None;
        }
        let n = self.files.iter().filter(|f| under(f, path)).count() as u64;
        (n > 0).then(|| FolderFacts {
            bytes: n * 100,
            files: n,
            complete: true,
            written_at: self.written.clone(),
            changed_at: self.written.clone(),
            ..Default::default()
        })
    }
    fn running_programs(&self) -> Result<Vec<String>, SourceError> {
        Ok(Vec::new())
    }
    fn store_families(&self) -> Result<Vec<String>, SourceError> {
        Ok(Vec::new())
    }
    fn user_software_keys(&self) -> Result<Vec<String>, SourceError> {
        Ok(self
            .keys
            .iter()
            .filter(|k| k.hive == Hive::CurrentUser)
            .filter_map(|k| k.path.split('\\').nth(1).map(String::from))
            .collect())
    }
    fn key_exists(&self, hive: Hive, key: &str) -> Option<bool> {
        let hit =
            |k: &Key| k.hive == hive && (k.path.eq_ignore_ascii_case(key) || under(&k.path, key));
        let entry = |e: &UninstallEntry| e.hive == Some(hive) && e.key.eq_ignore_ascii_case(key);
        Some(self.keys.iter().any(hit) || self.uninstall.iter().any(entry))
    }
    fn key_written(&self, _: Hive, key: &str) -> Option<u64> {
        let mut all = self.written_keys.iter();
        all.find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|k| k.1)
    }
    fn msi_product_codes(&self) -> Result<Vec<String>, SourceError> {
        Ok(Vec::new())
    }
    fn os_description(&self) -> String {
        "test".into()
    }
    fn is_elevated(&self) -> bool {
        false
    }
}

/// A PC on which someone started `aurora-setup.exe` while another program runs.
pub struct Tape {
    pub before: Baseline,
    pub pc: Pc,
    pub ledger: Ledger,
}

impl Tape {
    pub fn start(pc: Pc) -> Self {
        let running = [
            (1, 0, r"C:\Windows\explorer.exe".to_string()),
            (OTHER, 1, format!(r"{PF}\Editor\editor.exe")),
        ];
        let mut t = Tape {
            before: baseline::take(&pc),
            pc,
            ledger: Ledger::new(&running),
        };
        t.says(
            SETUP,
            Change::Started {
                parent: 1,
                image: r"C:\Users\Ann\Downloads\aurora-setup.exe".into(),
            },
        );
        t
    }
    pub fn says(&mut self, pid: u32, change: Change) {
        self.ledger.take(Event::new(pid, change));
    }
    pub fn dir(&mut self, pid: u32, path: &str) -> &mut Self {
        self.pc.file(&format!(r"{path}\a.dat"));
        self.says(
            pid,
            Change::Created {
                path: path.into(),
                folder: true,
            },
        );
        self
    }
    pub fn key(&mut self, pid: u32, hive: Hive, path: &str) -> &mut Self {
        self.pc.key(hive, path);
        self.reg(pid, hive, path)
    }
    pub fn reg(&mut self, pid: u32, hive: Hive, path: &str) -> &mut Self {
        let path = path.into();
        self.says(
            pid,
            Change::KeyCreated {
                key: Key { hive, path },
            },
        );
        self
    }
    /// The app itself, with its line in Installed apps.
    pub fn aurora(&mut self, version: &str) -> &mut Self {
        let dir = format!(r"{PF}\Aurora");
        self.pc.app("Aurora", version, &dir);
        self.dir(SETUP, &dir)
            .reg(SETUP, Hive::LocalMachine, &format!(r"{UNINSTALL}\Aurora"))
    }
    pub fn end(&self, heard: bool, interrupted: Option<Interruption>) -> Output {
        build(
            &self.pc,
            &Input {
                before: &self.before,
                after: &baseline::take(&self.pc),
                ledger: heard.then_some(&self.ledger),
                setup: Some("aurora-setup.exe".into()),
                setup_path: Some(r"C:\Users\Ann\Downloads\aurora-setup.exe".into()),
                setup_process: self.ledger.last_new(SETUP).filter(|_| heard),
                lost: 0,
                interrupted,
                finished_at: "2026-12-26T10:10:00Z".into(),
                own_dirs: vec![format!(r"{LOCAL}\Residue Staging")],
                auto: None,
            },
        )
    }
}

pub fn names(items: &[RecordItem]) -> Vec<String> {
    items.iter().map(|i| i.target.display()).collect()
}

pub fn has(items: &[RecordItem], what: &str) -> bool {
    items.iter().any(|i| i.target.display().ends_with(what))
}

pub fn kinds(items: &[RecordItem], what: &str) -> Vec<EvidenceKind> {
    items
        .iter()
        .find(|i| i.target.display().ends_with(what))
        .unwrap_or_else(|| panic!("{what} is not in {:?}", names(items)))
        .evidence
        .iter()
        .map(|e| e.kind)
        .collect()
}
