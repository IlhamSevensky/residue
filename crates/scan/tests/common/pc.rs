//! A machine that is built one thing at a time, and the uninstall of one of its apps.
#![allow(dead_code)]

use residue_core::app::{RecordItem, RecordOrigin, RecordState};
use residue_core::history::OwnerHistory;
use residue_core::system::*;
use residue_core::*;
use residue_scan::{apps, review, scan_with_history};

use super::*;

pub const PF: &str = r"C:\Program Files";
pub const ROAMING: &str = r"C:\Users\Ann\AppData\Roaming";
pub const LOCAL: &str = r"C:\Users\Ann\AppData\Local";
pub const SHARED: &str = r"C:\ProgramData";

/// Builds a machine one thing at a time.
pub struct Pc {
    pub f: Fake,
    /// What must never be offered.
    pub traps: Vec<String>,
    /// What a recording of the app's setup saw it make.
    pub made: Vec<Target>,
}

impl Pc {
    pub fn new() -> Self {
        let mut f = Fake::new();
        // As on every PC, a variable names the folder that all programs are in.
        f.env_list = vec![("ProgramFiles".into(), PF.into())];
        f.files.insert(PF.to_lowercase(), PathState::Exists);
        Pc {
            f,
            traps: Vec::new(),
            made: Vec::new(),
        }
    }

    pub fn folder(&mut self, path: &str) -> &mut Self {
        let (up, name) = path.rsplit_once('\\').unwrap();
        self.f.files.insert(path.to_lowercase(), PathState::Exists);
        self.f.idle.insert(path.to_lowercase(), 400);
        let list = self.f.dirs.entry(up.to_lowercase()).or_default();
        if !list.iter().any(|d| d.name == name) {
            list.push(DirEntry {
                path: path.into(),
                name: name.into(),
                is_link: false,
            });
        }
        self
    }

    pub fn program(&mut self, path: &str) -> &mut Self {
        let (dir, name) = path.rsplit_once('\\').unwrap();
        self.folder(dir);
        self.f.files.insert(path.to_lowercase(), PathState::Exists);
        let names = self.f.file_names.entry(dir.to_lowercase()).or_default();
        names.push(name.into());
        self
    }

    pub fn installed(&mut self, name: &str, maker: &str, exe: &str) -> &mut Self {
        let dir = format!(r"{PF}\{name}");
        let key_name = name.replace(' ', "");
        self.program(&format!(r"{dir}\{exe}"))
            .program(&format!(r"{dir}\uninstall.exe"));
        self.f.uninstall.push(UninstallEntry {
            hive: Some(Hive::LocalMachine),
            view: Some(RegView::Native64),
            key: format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{key_name}"),
            key_name,
            display_name: name.into(),
            publisher: maker.into(),
            install_location: dir.clone(),
            uninstall_string: format!(r#""{dir}\uninstall.exe""#),
            display_icon: format!(r"{dir}\{exe}"),
            ..Default::default()
        });
        self
    }

    pub fn settings(&mut self, key: &str) -> &mut Self {
        let (maker, app) = match key.split_once('\\') {
            Some((m, a)) => (m, Some(a)),
            None => (key, None),
        };
        if !self.f.user_keys.iter().any(|k| k == maker) {
            self.f.user_keys.push(maker.into());
        }
        if let Some(a) = app {
            let all = self.f.vendor_keys.entry(maker.to_lowercase()).or_default();
            all.push(a.into());
        }
        self
    }

    pub fn class(&mut self, key: &str, command: &str) -> &mut Self {
        let key = format!(r"SOFTWARE\Classes\{key}");
        self.f.keys.push(format!(r"HKLM\{key}").to_lowercase());
        self.f.classes.push(ClassEntry {
            hive: Hive::LocalMachine,
            view: RegView::Native64,
            key,
            commands: vec![command.into()],
        });
        self
    }

    /// Something of Windows that names files, such as a compatibility setting.
    pub fn names(&mut self, target: Target, files: &[&str]) -> &mut Self {
        if let Target::RegKey { hive, key, .. } = &target {
            let key = format!(r"{}\{key}", hive.short());
            self.f.keys.push(key.to_lowercase());
        }
        self.f.named.push(NamedFiles {
            target,
            files: files.iter().map(|f| f.to_string()).collect(),
        });
        self
    }

    /// A key for everyone with these texts in it.
    pub fn key(&mut self, key: &str, texts: &[&str]) -> &mut Self {
        let key = format!(r"HKLM\{key}").to_lowercase();
        let texts = texts.iter().map(|t| t.to_string()).collect();
        self.f.keys.push(key.clone());
        self.f.key_texts.insert(key, texts);
        self
    }

    pub fn trap(&mut self, shown: &str) -> &mut Self {
        self.traps.push(shown.into());
        self
    }

    /// Takes the app out the way its uninstaller does: the program and its line go.
    pub fn uninstall(&mut self, name: &str, exe: &str) {
        let dir = format!(r"{PF}\{name}").to_lowercase();
        self.f.uninstall.retain(|e| e.display_name != name);
        self.f.files.remove(&format!(r"{dir}\{}", exe));
        self.f.file_names.insert(dir, vec!["uninstall.exe".into()]);
    }
}

pub fn offered(all: &[Finding]) -> Vec<(String, bool, EvidenceClass)> {
    all.iter()
        .filter(|f| f.protected.is_none() && f.view_only.is_none())
        .map(|f| (f.target.display(), f.would_preselect, f.class))
        .collect()
}

pub fn has(list: &[(String, bool, EvidenceClass)], what: &str) -> bool {
    list.iter().any(|(t, ..)| t == what)
}

/// What a review offers, short and in full.
pub type Offered = (Vec<(String, bool, EvidenceClass)>, Vec<Finding>);

/// Uninstalls `app` with Residue, and outside of it, and checks both reviews. Returns
/// what is offered: right after the uninstall, and in a later scan.
pub fn after(pc: &mut Pc, app: &str, exe: &str) -> [Offered; 2] {
    let mut config = config();
    let all = apps::installed_apps(&pc.f, &config);
    let me = all
        .apps
        .iter()
        .find(|a| a.identity.name == app)
        .expect("listed");
    let mut record = apps::record_app(&pc.f, &config, me);
    assert!(matches!(record.origin, RecordOrigin::BeforeUninstall));
    // A recording holds only what the setup made.
    let mut recording = record.clone();
    recording.items.clear();
    for target in &pc.made {
        let why = "Created by the installer on 2026-12-20";
        let item = RecordItem {
            doubted: false,
            target: target.clone(),
            evidence: vec![Evidence::new(EvidenceKind::CreatedDuringInstall, why)],
            used_by: vec![],
            contents: None,
        };
        recording.add(item.clone());
        record.add(item);
    }
    // An earlier scan saw which app used which folder.
    let (_, history) = scan_with_history(&pc.f, &config);
    pc.uninstall(app, exe);
    apps::look_again(&pc.f, &config, &mut record);
    record.state = RecordState::Gone {
        without_uninstaller: false,
    };
    let review = review::leftovers(&pc.f, &config, &record);
    config.history = OwnerHistory {
        owners: history.owners,
        // Residue built this history itself, so it counts as sealed.
        trusted: true,
        ..Default::default()
    };
    // The uninstall notes whose folders these were.
    for i in &record.items {
        let loose = apps::only_begins_like(&record, i);
        if let Target::Folder { path } = &i.target {
            let now = &record.recorded_at;
            config.history.record(path, app, now, loose);
        }
    }
    if !pc.made.is_empty() {
        config.recordings = vec![recording];
    }
    let (report, _) = scan_with_history(&pc.f, &config);
    [review, report.findings].map(|found| {
        let list = offered(&found);
        for t in &pc.traps {
            assert!(!has(&list, t), "{t} isn't {app}'s: {list:#?}");
        }
        (list, found)
    })
}
