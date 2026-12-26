//! From "what is new" and "who made it" to app records, and what a scan makes of
//! them, on a made-up PC. They run on any OS.

use std::collections::BTreeSet;

use residue_core::app::*;
use residue_core::system::*;
use residue_core::trace::{Change, Event, Key};
use residue_core::*;
use residue_record::baseline::{self, Baseline};
use residue_record::ledger::Ledger;
use residue_record::recording::{build, Input, Interruption, Output};
use residue_scan::{recorded::still_there, scan, ScanConfig};

const PF: &str = r"C:\Program Files";
const DATA: &str = r"C:\ProgramData";
const ROAM: &str = r"C:\Users\Ann\AppData\Roaming";
const LOCAL: &str = r"C:\Users\Ann\AppData\Local";
const UNINSTALL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
const SETUP: u32 = 10;
const OTHER: u32 = 20;

/// Files by path (a folder is there when it holds something), keys, and lists.
#[derive(Default, Clone)]
struct Pc {
    files: BTreeSet<String>,
    keys: Vec<Key>,
    uninstall: Vec<UninstallEntry>,
    run: Vec<RunValue>,
    services: Vec<ServiceEntry>,
    no_startup_list: bool,
}

fn under(path: &str, dir: &str) -> bool {
    path.to_lowercase()
        .starts_with(&format!("{}\\", dir.trim_end_matches('\\').to_lowercase()))
}

impl Pc {
    fn file(&mut self, p: &str) -> &mut Self {
        self.files.insert(p.into());
        self
    }
    fn key(&mut self, hive: Hive, path: &str) -> &mut Self {
        self.keys.push(Key {
            hive,
            path: path.into(),
        });
        self
    }
    fn app(&mut self, name: &str, version: &str, dir: &str) -> &mut Self {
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
    fn starts(&mut self, name: &str, program: &str) -> &mut Self {
        self.run.push(RunValue {
            hive: Hive::CurrentUser,
            view: RegView::Native64,
            key: r"Software\Microsoft\Windows\CurrentVersion\Run".into(),
            name: name.into(),
            command: format!("\"{program}\""),
        });
        self
    }
    fn drop_app(&mut self, name: &str) -> &mut Self {
        self.uninstall.retain(|e| e.key_name != name);
        self
    }
    fn drop_dir(&mut self, dir: &str) -> &mut Self {
        self.files.retain(|f| !under(f, dir));
        self
    }
}

impl SystemView for Pc {
    fn path_state(&self, path: &str) -> PathState {
        let hit = |f: &String| f.eq_ignore_ascii_case(path) || under(f, path);
        if self.files.iter().any(hit) {
            PathState::Exists
        } else {
            PathState::Missing
        }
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
        Ok(Read::ok(self.uninstall.clone()))
    }
    fn services(&self) -> Result<Read<ServiceEntry>, SourceError> {
        Ok(Read::ok(self.services.clone()))
    }
    fn shortcuts(&self) -> Result<Read<ShortcutEntry>, SourceError> {
        Ok(Read::default())
    }
    fn tasks(&self) -> Result<Read<TaskEntry>, SourceError> {
        Ok(Read::default())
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
                idle_days: None,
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
        let n = self.files.iter().filter(|f| under(f, path)).count() as u64;
        (n > 0).then(|| FolderFacts {
            bytes: n * 100,
            files: n,
            complete: true,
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
struct Tape {
    before: Baseline,
    pc: Pc,
    ledger: Ledger,
}

impl Tape {
    fn start(pc: Pc) -> Self {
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
    fn says(&mut self, pid: u32, change: Change) {
        self.ledger.take(Event { pid, change });
    }
    fn dir(&mut self, pid: u32, path: &str) -> &mut Self {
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
    fn key(&mut self, pid: u32, hive: Hive, path: &str) -> &mut Self {
        self.pc.key(hive, path);
        self.reg(pid, hive, path)
    }
    fn reg(&mut self, pid: u32, hive: Hive, path: &str) -> &mut Self {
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
    fn aurora(&mut self, version: &str) -> &mut Self {
        let dir = format!(r"{PF}\Aurora");
        self.pc.app("Aurora", version, &dir);
        self.dir(SETUP, &dir)
            .reg(SETUP, Hive::LocalMachine, &format!(r"{UNINSTALL}\Aurora"))
    }
    fn end(&self, heard: bool, interrupted: Option<Interruption>) -> Output {
        build(
            &self.pc,
            &Input {
                before: &self.before,
                after: &baseline::take(&self.pc),
                ledger: heard.then_some(&self.ledger),
                setup: Some("aurora-setup.exe".into()),
                setup_path: Some(r"C:\Users\Ann\Downloads\aurora-setup.exe".into()),
                setup_process: self.ledger.first_new(SETUP).filter(|_| heard),
                lost: 0,
                interrupted,
                finished_at: "2026-12-26T10:10:00Z".into(),
                own_dirs: vec![format!(r"{LOCAL}\Residue Staging")],
            },
        )
    }
}

fn names(items: &[RecordItem]) -> Vec<String> {
    items.iter().map(|i| i.target.display()).collect()
}

fn has(items: &[RecordItem], what: &str) -> bool {
    items.iter().any(|i| i.target.display().ends_with(what))
}

fn kinds(items: &[RecordItem], what: &str) -> Vec<EvidenceKind> {
    items
        .iter()
        .find(|i| i.target.display().ends_with(what))
        .unwrap_or_else(|| panic!("{what} is not in {:?}", names(items)))
        .evidence
        .iter()
        .map(|e| e.kind)
        .collect()
}

fn config(recordings: Vec<AppRecord>) -> ScanConfig {
    ScanConfig {
        windows_dir: Some(r"C:\Windows".into()),
        recordings,
        ..Default::default()
    }
}

#[test]
fn only_what_the_setup_made_is_the_apps() {
    let mut t = Tape::start(Pc::default());
    t.aurora("1.0")
        .dir(SETUP, &format!(r"{DATA}\Northlight"))
        .dir(OTHER, &format!(r"{DATA}\EditorCache"))
        .dir(SETUP, r"C:\Users\Ann\AppData\Local\Temp\is-123")
        .dir(SETUP, &format!(r"{LOCAL}\Residue Staging"))
        .key(SETUP, Hive::LocalMachine, r"Software\Northlight\Aurora")
        .key(
            SETUP,
            Hive::LocalMachine,
            r"Software\Microsoft\Tracing\Aurora",
        );
    let tray = format!(r"{PF}\Aurora\tray.exe");
    t.pc.starts("Tray", &tray)
        .starts("Editor", &format!(r"{PF}\Editor\editor.exe"));
    let out = t.end(true, None);
    assert_eq!(out.records.len(), 1);
    let r = &out.records[0];
    assert_eq!(r.app.id, "HKLM:64:Aurora");
    assert_eq!(r.origin, RecordOrigin::InstallRecording);
    assert!(r.installs[0].complete, "{:?}", r.not_read);
    let mut all = names(&r.items);
    all.sort();
    assert_eq!(all.len(), 5, "{all:#?}");
    assert_eq!(
        kinds(&r.items, "Northlight"),
        [EvidenceKind::CreatedDuringInstall]
    );
    assert!(kinds(&r.items, r"Uninstall\Aurora").contains(&EvidenceKind::UninstallEntry));
    assert!(r
        .items
        .iter()
        .any(|i| matches!(&i.target, Target::RegValue { name, .. } if name == "Tray")));
    assert!(r.unconfirmed.is_empty(), "{:?}", names(&r.unconfirmed));
    // The editor's cache and its startup entry.
    assert_eq!(out.left_out, 2);
    assert!(r.programs.iter().any(|p| p.ends_with("Aurora.exe")));
}

#[test]
fn without_permission_nothing_is_claimed_that_only_appeared() {
    let mut t = Tape::start(Pc::default());
    t.aurora("1.0")
        .dir(SETUP, &format!(r"{DATA}\Northlight"))
        .dir(OTHER, &format!(r"{DATA}\EditorCache"))
        .dir(SETUP, &format!(r"{ROAM}\Aurora"));
    let out = t.end(false, None);
    let r = &out.records[0];
    assert!(!r.installs[0].complete);
    assert_eq!(
        kinds(&r.items, r"Program Files\Aurora"),
        [EvidenceKind::InstallFolder]
    );
    // It appeared, and it has the app's name.
    assert_eq!(
        kinds(&r.items, r"Roaming\Aurora"),
        [
            EvidenceKind::AppearedDuringInstall,
            EvidenceKind::NamedAfterApp
        ]
    );
    for who in ["Northlight", "EditorCache"] {
        assert!(!has(&r.items, who));
        assert!(has(&r.unconfirmed, who));
    }
}

#[test]
fn a_restart_in_the_middle_keeps_what_was_seen_before_it() {
    let mut t = Tape::start(Pc::default());
    t.dir(SETUP, &format!(r"{DATA}\Northlight"));
    let ledger = t.ledger.clone();
    // After the restart nobody listens.
    t.aurora("1.0").dir(OTHER, &format!(r"{DATA}\EditorCache"));
    t.ledger = ledger;
    let out = t.end(true, Some(Interruption::Restart));
    let r = &out.records[0];
    assert_eq!(r.app.id, "HKLM:64:Aurora");
    assert!(r.not_read[0].contains("restarted"));
    assert!(has(&r.items, "Northlight"));
    assert!(has(&r.items, r"Program Files\Aurora"));
    assert!(has(&r.unconfirmed, "EditorCache"));
}

#[test]
fn an_update_and_the_same_version_again_belong_to_the_same_app() {
    let mut pc = Pc::default();
    pc.app("Aurora", "1.0", &format!(r"{PF}\Aurora"));
    for version in ["1.0", "2.0"] {
        let mut t = Tape::start(pc.clone());
        t.pc.app("Aurora", version, &format!(r"{PF}\Aurora"));
        t.reg(SETUP, Hive::LocalMachine, &format!(r"{UNINSTALL}\Aurora"))
            .dir(SETUP, &format!(r"{PF}\Aurora\plugins"))
            .dir(SETUP, &format!(r"{DATA}\Northlight"));
        let out = t.end(true, None);
        assert_eq!(out.records.len(), 1);
        let r = &out.records[0];
        assert_eq!(r.app.id, "HKLM:64:Aurora");
        assert_eq!(r.installs[0].version, version);
        assert!(has(&r.items, "Northlight"));
        // The folder was there before, so only its new part is recorded.
        assert!(has(&r.items, r"Aurora\plugins"));
        assert!(!has(&r.items, r"Program Files\Aurora"));
    }
}

#[test]
fn a_folder_for_many_apps_is_never_one_apps_own() {
    let mut t = Tape::start(Pc::default());
    let dir = format!(r"{LOCAL}\Programs\Aurora");
    t.pc.app("Aurora", "1.0", &dir);
    t.dir(SETUP, &format!(r"{LOCAL}\Programs"));
    t.reg(SETUP, Hive::LocalMachine, &format!(r"{UNINSTALL}\Aurora"));
    for heard in [true, false] {
        let r = &t.end(heard, None).records[0];
        assert!(has(&r.items, r"Programs\Aurora"));
        assert!(!has(&r.items, r"Local\Programs"), "{:?}", names(&r.items));
        assert!(!has(&r.unconfirmed, r"Local\Programs"));
        assert_eq!(r.installs[0].complete, heard, "{:?}", r.not_read);
    }
}

#[test]
fn two_apps_from_one_setup_get_a_record_each() {
    let mut t = Tape::start(Pc::default());
    let helper = format!(r"{PF}\Relay");
    t.pc.app("Relay Service", "3.1", &helper);
    t.dir(SETUP, &helper)
        .reg(
            SETUP,
            Hive::LocalMachine,
            &format!(r"{UNINSTALL}\Relay Service"),
        )
        .aurora("1.0")
        .dir(SETUP, &format!(r"{DATA}\Northlight"));
    let out = t.end(true, None);
    assert_eq!(out.records.len(), 2);
    // The one the setup is named after comes first.
    assert_eq!(out.records[0].app.name, "Aurora");
    assert!(has(&out.records[1].items, r"Program Files\Relay"));
    assert!(!has(&out.records[0].items, r"Program Files\Relay"));
    let shared = out.records[0]
        .items
        .iter()
        .find(|i| i.target.display().ends_with("Northlight"))
        .unwrap();
    assert_eq!(shared.used_by, ["Relay Service"]);
}

#[test]
fn an_app_without_a_line_in_installed_apps_is_known_by_its_programs() {
    let mut t = Tape::start(Pc::default());
    let dir = format!(r"{PF}\Pocketknife");
    t.pc.file(&format!(r"{dir}\knife.exe"));
    t.dir(SETUP, &dir);
    let out = t.end(true, None);
    let r = out.records[0].clone();
    assert_eq!(r.app.id, "RECORDED:Pocketknife");
    let there = |pc: &Pc| still_there(pc, &config(vec![]), std::slice::from_ref(&r))[0];
    assert_eq!(there(&t.pc), Some(true));
    t.pc.drop_dir(&dir);
    assert_eq!(there(&t.pc), Some(false));
    // No program was seen, so its absence says nothing.
    let blank = AppRecord {
        programs: vec![],
        ..r
    };
    assert_eq!(still_there(&t.pc, &config(vec![]), &[blank]), [None]);
}

#[test]
fn a_list_that_cannot_be_read_does_not_make_everything_new() {
    let mut pc = Pc::default();
    pc.starts("Editor", &format!(r"{PF}\Editor\editor.exe"));
    pc.no_startup_list = true;
    let mut t = Tape::start(pc);
    t.pc.no_startup_list = false;
    t.aurora("1.0");
    let out = t.end(true, None);
    assert_eq!(out.left_out, 0);
    assert!(!out.records[0].installs[0].complete);
}

#[test]
fn nothing_new_makes_no_record() {
    let mut t = Tape::start(Pc::default());
    t.dir(OTHER, &format!(r"{DATA}\EditorCache"));
    assert!(t.end(true, None).records.is_empty());
}

#[test]
fn a_scan_knows_the_owner_and_never_offers_a_recording_as_proof() {
    let mut t = Tape::start(Pc::default());
    t.aurora("1.0").dir(SETUP, &format!(r"{DATA}\Zq81")).key(
        SETUP,
        Hive::CurrentUser,
        r"Software\Zq82",
    );
    let recordings = vec![t.end(true, None).records[0].clone()];
    let about = |pc: &Pc, recs: &[AppRecord], what: &str| {
        scan(pc, &config(recs.to_vec()))
            .findings
            .into_iter()
            .find(|f| f.target.display().ends_with(what))
    };
    // Without the recording these look abandoned.
    for what in ["Zq81", "Zq82"] {
        let f = about(&t.pc, &[], what).expect(what);
        assert_eq!(f.class, EvidenceClass::Weak);
        assert!(about(&t.pc, &recordings, what).is_none(), "{what}");
    }
    // The app goes and leaves everything behind, even its folder.
    t.pc.drop_app("Aurora");
    let report = scan(&t.pc, &config(recordings.clone()));
    for what in ["Zq81", "Zq82", r"Program Files\Aurora"] {
        let found: Vec<&Finding> = report
            .findings
            .iter()
            .filter(|f| f.target.display().ends_with(what))
            .collect();
        assert_eq!(found.len(), 1, "{what}");
        assert_eq!(found[0].class, EvidenceClass::Strong, "{what}");
        assert!(!found[0].would_preselect);
        assert_eq!(found[0].app_guess, "Aurora");
    }
    // Another app that was recorded uses one of them.
    let mut other = recordings[0].clone();
    other.app.id = "HKLM:64:Borealis".into();
    other.app.name = "Borealis".into();
    t.pc.app("Borealis", "1", &format!(r"{PF}\Borealis"));
    let both = [recordings[0].clone(), other];
    assert!(about(&t.pc, &both, "Zq81").is_none());
}

#[test]
fn the_review_after_an_uninstall_does_not_trust_a_recording_alone() {
    let mut t = Tape::start(Pc::default());
    t.aurora("1.0").dir(SETUP, &format!(r"{DATA}\Zq81")).key(
        SETUP,
        Hive::LocalMachine,
        r"Software\Zq83",
    );
    t.pc.starts("Tray", &format!(r"{PF}\Aurora\tray.exe"));
    let mut r = t.end(true, None).records[0].clone();
    r.state = RecordState::Gone {
        without_uninstaller: false,
    };
    let left = |pc: &Pc| residue_scan::review::leftovers(pc, &config(vec![]), &r);
    assert!(left(&t.pc).is_empty(), "it is still installed");
    t.pc.drop_app("Aurora");
    let found = left(&t.pc);
    assert_eq!(found.len(), 4, "{found:#?}");
    for f in &found {
        let own = f.target.display().ends_with(r"Program Files\Aurora");
        // Its own line in Installed apps named that folder.
        let named = f
            .evidence
            .iter()
            .any(|e| e.kind == EvidenceKind::InstallFolder);
        assert!(own || !named);
        assert_eq!(f.class == EvidenceClass::Proof, named, "{f:#?}");
    }
}
