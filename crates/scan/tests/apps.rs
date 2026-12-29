//! The list of apps, the record of one, and what it left behind, on a made-up
//! machine. They run on any OS.

use std::collections::HashMap;

use residue_core::app::*;
use residue_core::protect::ProtectedRoots;
use residue_core::system::*;
use residue_core::*;
use residue_scan::apps::{installed_apps, look_again, others, record_app, still_installed, Others};
use residue_scan::review::{freed, leftovers};
use residue_scan::ScanConfig;

const PF: &str = r"C:\Program Files";
const ROAM: &str = r"C:\Users\Ann\AppData\Roaming";
const LOCAL: &str = r"C:\Users\Ann\AppData\Local";
const MSI: &str = "{11111111-1111-1111-1111-111111111111}";

/// Folders and files are given by path; a folder holds what is under it.
#[derive(Default, Clone)]
struct Pc {
    files: Vec<String>,
    texts: HashMap<String, String>,
    uninstall: Vec<UninstallEntry>,
    list_fails: bool,
    services_fail: bool,
    run: Vec<RunValue>,
    services: Vec<ServiceEntry>,
    shortcuts: Vec<ShortcutEntry>,
    tasks: Vec<TaskEntry>,
    file_types: Vec<ProgIdEntry>,
    store: Vec<StorePackage>,
    keys: Vec<(String, Vec<String>)>,
    running: Vec<String>,
    msi_files: HashMap<String, Vec<String>>,
    /// Folders with nothing in them.
    empty: Vec<String>,
    /// Programs that were started before.
    remembered: Vec<String>,
    machine_keys: Vec<String>,
    /// When something in every folder was last written.
    written_at: Option<String>,
    /// Programs that have a file open, everywhere.
    open: Vec<String>,
    makers: HashMap<String, String>,
    /// When a file was made, by lower-case path.
    made: HashMap<String, u64>,
    /// A part of every folder can't be read.
    closed: bool,
}

fn under(path: &str, dir: &str) -> bool {
    path.to_lowercase()
        .starts_with(&format!("{}\\", dir.to_lowercase()))
}

impl Pc {
    fn file(mut self, p: &str) -> Self {
        self.files.push(p.into());
        self
    }
    fn app(mut self, name: &str, dir: &str) -> Self {
        self = self
            .file(&format!(r"{dir}\unins000.exe"))
            .file(&format!(r"{dir}\{}.exe", name.replace(' ', "")));
        self.uninstall.push(UninstallEntry {
            hive: Some(Hive::LocalMachine),
            view: Some(RegView::Native64),
            key: format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{name}_is1"),
            key_name: format!("{name}_is1"),
            display_name: name.into(),
            publisher: "Pinecone Studio".into(),
            version: "2.0".into(),
            estimated_kb: 2048,
            install_date: "20261103".into(),
            uninstall_string: format!(r#""{dir}\unins000.exe""#),
            install_location: format!(r"{dir}\"),
            ..Default::default()
        });
        self
    }
    fn remove_dir(&mut self, dir: &str) {
        self.files.retain(|f| !under(f, dir));
    }
    fn remove_entry(&mut self, name: &str) {
        self.uninstall.retain(|e| e.display_name != name);
    }
}

impl SystemView for Pc {
    fn made_at(&self, path: &str) -> Option<u64> {
        self.made.get(&path.to_lowercase()).copied()
    }
    fn path_state(&self, path: &str) -> PathState {
        let p = path.trim_end_matches('\\');
        let there = self
            .files
            .iter()
            .chain(&self.empty)
            .any(|f| f.eq_ignore_ascii_case(p) || under(f, p));
        if there {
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
            "ProgramFiles(x86)" => r"C:\Program Files (x86)",
            "ProgramData" => r"C:\ProgramData",
            "APPDATA" => ROAM,
            "LOCALAPPDATA" => LOCAL,
            "USERPROFILE" => r"C:\Users\Ann",
            _ => return None,
        };
        Some(v.into())
    }
    fn run_values(&self) -> Result<Read<RunValue>, SourceError> {
        Ok(Read::ok(self.run.clone()))
    }
    fn uninstall_entries(&self) -> Result<Read<UninstallEntry>, SourceError> {
        if self.list_fails {
            return Err(SourceError::new("access denied"));
        }
        Ok(Read::ok(self.uninstall.clone()))
    }
    fn services(&self) -> Result<Read<ServiceEntry>, SourceError> {
        if self.services_fail {
            return Err(SourceError::new("no answer"));
        }
        Ok(Read::ok(self.services.clone()))
    }
    fn shortcuts(&self) -> Result<Read<ShortcutEntry>, SourceError> {
        Ok(Read::ok(self.shortcuts.clone()))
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
        Ok(Read::ok(self.file_types.clone()))
    }
    fn fonts(&self) -> Result<Read<FontEntry>, SourceError> {
        Ok(Read::default())
    }
    fn list_dirs(&self, root: &str) -> Result<Vec<DirEntry>, SourceError> {
        let mut names: Vec<String> = self
            .files
            .iter()
            .filter(|f| under(f, root))
            .filter_map(|f| f[root.len() + 1..].split_once('\\'))
            .map(|(d, _)| d.to_string())
            .collect();
        let inside = self.empty.iter().filter(|e| under(e, root));
        names.extend(inside.filter_map(|e| {
            let rest = &e[root.len() + 1..];
            rest.split('\\').next().map(str::to_string)
        }));
        names.sort();
        names.dedup();
        Ok(names
            .into_iter()
            .map(|name| DirEntry {
                path: format!(r"{root}\{name}"),
                name,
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
    fn read_text(&self, path: &str) -> Option<String> {
        self.texts.get(path).cloned()
    }
    fn open_in(&self, _: &str) -> Vec<String> {
        self.open.clone()
    }
    fn folder_facts(&self, path: &str) -> Option<FolderFacts> {
        let n = self.files.iter().filter(|f| under(f, path)).count() as u64;
        let own = self
            .files
            .iter()
            .filter(|f| under(f, path) && f.ends_with(".sav"))
            .count() as u64;
        (n > 0 || self.empty.iter().any(|e| e == path)).then(|| FolderFacts {
            bytes: n * 100,
            files: n,
            personal: own,
            complete: !self.closed,
            written_at: self.written_at.clone(),
            ..Default::default()
        })
    }
    fn running_programs(&self) -> Result<Vec<String>, SourceError> {
        Ok(self.running.clone())
    }
    fn store_families(&self) -> Result<Vec<String>, SourceError> {
        Ok(self.store.iter().map(|p| p.family.clone()).collect())
    }
    fn store_packages(&self) -> Result<Vec<StorePackage>, SourceError> {
        Ok(self.store.clone())
    }
    fn user_software_keys(&self) -> Result<Vec<String>, SourceError> {
        Ok(self.keys.iter().map(|(k, _)| k.clone()).collect())
    }
    fn user_vendor_keys(&self, vendor: &str) -> Vec<String> {
        self.keys
            .iter()
            .filter(|(k, _)| k == vendor)
            .flat_map(|(_, s)| s.clone())
            .collect()
    }
    fn msi_product_codes(&self) -> Result<Vec<String>, SourceError> {
        Ok(vec![MSI.into(), SECOND.into()])
    }
    fn msi_files_in(&self, folders: &[String]) -> Vec<(String, String)> {
        let all = self.msi_files.iter();
        let all = all.flat_map(|(code, files)| files.iter().map(|f| (code.clone(), f.clone())));
        all.filter(|(_, f)| folders.iter().any(|d| under(f, d)))
            .collect()
    }
    fn msi_product_files(&self, code: &str) -> Vec<String> {
        self.msi_files.get(code).cloned().unwrap_or_default()
    }
    fn program_maker(&self, path: &str) -> Option<String> {
        self.makers.get(&path.to_lowercase()).cloned()
    }
    fn remembered_programs(&self) -> Vec<String> {
        self.remembered.clone()
    }
    fn key_exists(&self, hive: Hive, key: &str) -> Option<bool> {
        let mut keys = self.machine_keys.iter();
        Some(hive == Hive::LocalMachine && keys.any(|k| k.eq_ignore_ascii_case(key)))
    }
    fn os_description(&self) -> String {
        "test".into()
    }
    fn is_elevated(&self) -> bool {
        false
    }
}

fn config() -> ScanConfig {
    let exact = [
        PF,
        r"C:\Program Files (x86)",
        r"C:\ProgramData",
        ROAM,
        LOCAL,
    ];
    ScanConfig {
        roots: ProtectedRoots {
            never_inside: vec![r"C:\Windows".into()],
            never_exact: exact.map(String::from).to_vec(),
        },
        windows_dir: Some(r"C:\Windows".into()),
        ..Default::default()
    }
}

fn find(pc: &Pc, name: &str) -> InstalledApp {
    installed_apps(pc, &config())
        .apps
        .into_iter()
        .find(|a| a.identity.name == name)
        .unwrap_or_else(|| panic!("{name} is not listed"))
}

fn gone(mut r: AppRecord) -> AppRecord {
    r.state = RecordState::Gone {
        without_uninstaller: false,
    };
    r
}

fn shown(f: &[Finding]) -> Vec<(String, EvidenceClass, Option<String>)> {
    f.iter()
        .map(|f| (f.target.display(), f.class, f.protected.clone()))
        .collect()
}

/// One app with everything Residue records.
fn orbitcast() -> Pc {
    let dir = format!(r"{PF}\Orbitcast");
    let mut pc = Pc::default()
        .app("Orbitcast Recorder", &dir)
        .file(&format!(r"{ROAM}\Orbitcast Recorder\settings.json"))
        .file(&format!(r"{LOCAL}\Pinecone Studio\Orbitcast\cache.bin"))
        .file(&format!(r"{LOCAL}\Unrelated\x.bin"))
        .file(r"C:\Start\Orbitcast.lnk");
    pc.run.push(RunValue {
        hive: Hive::CurrentUser,
        view: RegView::Native64,
        key: r"Software\Microsoft\Windows\CurrentVersion\Run".into(),
        name: "OrbitTray".into(),
        command: format!(r#""{dir}\tray.exe" /min"#),
    });
    pc.services.push(ServiceEntry {
        name: "OrbitSvc".into(),
        image_path: format!(r#""{dir}\svc.exe""#),
        ..Default::default()
    });
    pc.tasks.push(TaskEntry {
        mine: true,
        path: r"\Orbitcast\Update".into(),
        programs: vec![format!(r"{dir}\up.exe")],
        other_actions: 0,
        theirs: false,
    });
    pc.shortcuts.push(ShortcutEntry {
        path: r"C:\Start\Orbitcast.lnk".into(),
        place: ShortcutPlace::StartMenu,
        target: format!(r"{dir}\OrbitcastRecorder.exe"),
        msi_product: None,
        given: Vec::new(),
        folder: String::new(),
    });
    pc.keys = vec![
        ("Pinecone Studio".into(), vec!["Orbitcast".into()]),
        ("Unrelated".into(), vec![]),
    ];
    pc
}

#[test]
fn the_list_names_each_app_once_and_says_how_it_goes() {
    let mut pc = Pc::default().app("Orbitcast Recorder", &format!(r"{PF}\Orbitcast"));
    let mut twin = pc.uninstall[0].clone();
    twin.view = Some(RegView::Wow32);
    let mut update = twin.clone();
    update.is_update = true;
    update.display_name = "Update for Orbitcast".into();
    let mut hidden = twin.clone();
    hidden.system_component = true;
    hidden.display_name = "Orbitcast Core".into();
    let mut msi = UninstallEntry {
        hive: Some(Hive::LocalMachine),
        view: Some(RegView::Native64),
        key_name: MSI.into(),
        display_name: "Quillmark".into(),
        windows_installer: true,
        ..Default::default()
    };
    let known = msi.clone();
    msi.key_name = "{22222222-2222-2222-2222-222222222222}".into();
    msi.display_name = "Lost Installer".into();
    let mut broken = twin.clone();
    broken.display_name = "Bluefin".into();
    broken.uninstall_string = r"C:\Program Files\Bluefin\uninstall.exe /x".into();
    let mut fixed = known.clone();
    fixed.display_name = "Company Agent".into();
    fixed.no_remove = true;
    let mut runtime = known.clone();
    runtime.display_name = "Microsoft Visual C++ 2015-2022 Redistributable (x64)".into();
    pc.uninstall
        .extend([twin, update, hidden, msi, known, broken, fixed, runtime]);
    let package = |family: &str, name: &str| StorePackage {
        family: family.into(),
        full_name: format!("{family}_1"),
        name: name.into(),
        ..Default::default()
    };
    pc.store = vec![
        package("Tiny.Clock_a1", "Mica Clock"),
        StorePackage {
            is_system: true,
            ..package("Win.Shell_b2", "Shell Part")
        },
        StorePackage {
            is_framework: true,
            ..package("Lib_c3", "Library")
        },
    ];
    let list = installed_apps(&pc, &config());
    assert!(list.not_read.is_empty());
    let names: Vec<_> = list
        .apps
        .iter()
        .map(|a| (a.identity.name.as_str(), a.refused.is_some()))
        .collect();
    assert_eq!(
        names,
        [
            ("Bluefin", false),
            ("Company Agent", true),
            ("Lost Installer", false),
            ("Mica Clock", false),
            ("Microsoft Visual C++ 2015-2022 Redistributable (x64)", true),
            ("Orbitcast Recorder", false),
            ("Quillmark", false),
        ]
    );
    let way = |n: &str| find(&pc, n).way;
    assert_eq!(way("Bluefin"), UninstallWay::Missing);
    assert_eq!(way("Lost Installer"), UninstallWay::Missing);
    assert_eq!(way("Quillmark"), UninstallWay::Msi(MSI.into()));
    assert_eq!(
        way("Mica Clock"),
        UninstallWay::Package("Tiny.Clock_a1_1".into())
    );
    let o = find(&pc, "Orbitcast Recorder");
    assert_eq!(o.identity.id, "HKLM:64:Orbitcast Recorder_is1");
    assert_eq!(o.size_bytes, Some(2 * 1024 * 1024));
    assert_eq!(o.installed_on.as_deref(), Some("2026-11-03"));
    // The command goes to Windows exactly as the app wrote it.
    assert_eq!(
        o.way,
        UninstallWay::Command(r#""C:\Program Files\Orbitcast\unins000.exe""#.into())
    );
}

#[test]
fn games_come_from_their_launchers_once() {
    let lib = r"C:\Program Files (x86)\Steam\steamapps";
    let manifests = r"C:\ProgramData\Epic\EpicGamesLauncher\Data\Manifests";
    let mut pc = Pc::default()
        .file(&format!(r"{lib}\appmanifest_77.acf"))
        .file(&format!(r"{lib}\common\Lumen\lumen.exe"))
        .file(&format!(r"{manifests}\a.item"))
        .file(&format!(r"{manifests}\b.item"));
    pc.texts.insert(
        format!(r"{lib}\appmanifest_77.acf"),
        r#""AppState" { "appid" "77" "name" "Lumen Racing" "installdir" "Lumen" "SizeOnDisk" "900" }"#
            .into(),
    );
    pc.texts.insert(
        format!(r"{manifests}\a.item"),
        r#"{"AppName":"Sky","MainGameAppName":"Sky","DisplayName":"Skyward","InstallLocation":"C:\\Games\\Sky","InstallSize":5}"#.into(),
    );
    pc.texts.insert(
        format!(r"{manifests}\b.item"),
        r#"{"AppName":"SkyMap","MainGameAppName":"Sky","DisplayName":"Skyward Map","InstallLocation":"C:\\Games\\Sky"}"#.into(),
    );
    pc.uninstall.push(UninstallEntry {
        hive: Some(Hive::LocalMachine),
        view: Some(RegView::Native64),
        key: "K".into(),
        key_name: "Steam App 77".into(),
        display_name: "Lumen Racing".into(),
        uninstall_string: r#""C:\x\steam.exe" steam://uninstall/77"#.into(),
        ..Default::default()
    });
    let list = installed_apps(&pc, &config()).apps;
    assert_eq!(list.len(), 2, "{list:#?}");
    let steam = find(&pc, "Lumen Racing");
    assert_eq!(steam.way, UninstallWay::Steam("77".into()));
    assert_eq!(steam.size_bytes, Some(900));
    assert_eq!(find(&pc, "Skyward").way, UninstallWay::EpicLauncher);
    // The library folder stays the launcher's.
    let r = record_app(&pc, &config(), &steam);
    assert!(!r.has(&Target::Folder {
        path: format!(r"{lib}\common\Lumen")
    }));
    // Listed by either source means still installed.
    pc.uninstall.clear();
    assert_eq!(still_installed(&pc, &config(), &steam.identity), Some(true));
    pc.files.clear();
    assert_eq!(
        still_installed(&pc, &config(), &steam.identity),
        Some(false)
    );
    // Its library is on a drive that isn't there now: that is not "gone".
    pc = pc.file(&format!(r"{lib}\libraryfolders.vdf"));
    pc.texts.insert(
        format!(r"{lib}\libraryfolders.vdf"),
        r#""libraryfolders" { "1" { "path" "E:\\Games" "apps" { "77" "900" } } }"#.into(),
    );
    assert_eq!(still_installed(&pc, &config(), &steam.identity), None);
    // Steam's own list is damaged, so nobody knows where else its games are.
    for list in ["", r#""libraryfolders" { "#] {
        pc.texts
            .insert(format!(r"{lib}\libraryfolders.vdf"), list.into());
        assert_eq!(still_installed(&pc, &config(), &steam.identity), None);
    }
}

/// A person can keep a program of their own in the folder of an app.
#[test]
fn a_program_of_someone_else_in_the_apps_folder_is_not_ticked_with_it() {
    let dir = format!(r"{PF}\Orbitcast");
    // It was there before the uninstall, right next to the app's own programs.
    let other = format!(r"{dir}\zephyr.exe");
    let mut pc = orbitcast().file(&other);
    let r = gone(record_app(&pc, &config(), &find(&pc, "Orbitcast Recorder")));
    pc.remove_entry("Orbitcast Recorder");
    pc.remove_dir(&dir);
    pc = pc.file(&other);
    let folder = |pc: &Pc| {
        let all = leftovers(pc, &config(), &r);
        let mut all = all.into_iter();
        all.find(|f| f.target.display() == dir).expect("offered")
    };
    assert_eq!(folder(&pc).class, EvidenceClass::Proof);
    pc.remembered = vec![other.clone()];
    let f = folder(&pc);
    assert_eq!(f.class, EvidenceClass::Strong);
    assert!(
        !f.would_preselect && f.verdict.contains("zephyr.exe"),
        "{f:#?}"
    );
    // It says who made it.
    let maker = r.app.publisher.clone();
    pc.makers.insert(other.to_lowercase(), maker);
    assert_eq!(folder(&pc).class, EvidenceClass::Proof);
    pc.makers.insert(other.to_lowercase(), "Zephyr Labs".into());
    assert_eq!(folder(&pc).class, EvidenceClass::Strong);
}

/// An uninstaller of a server leaves what people put into it.
#[test]
fn data_that_an_uninstaller_left_is_not_ticked() {
    for (kept, ticked) in [
        (r"data\base.dat", false),
        (r"16\data\base.dat", false),
        (r"logs\orbitcast.log", true),
        ("unins000.dat", true),
        ("config.json", true),
        // The database of a server, and what a person made with a tool or keeps next to it.
        ("dump.rdb", false),
        ("world.dat", false),
        ("backup.bat", false),
        ("tasks.yaml", false),
        ("vault", false),
    ] {
        let mut pc = orbitcast();
        let dir = format!(r"{PF}\Orbitcast");
        let mut r = gone(record_app(&pc, &config(), &find(&pc, "Orbitcast Recorder")));
        pc.remove_entry("Orbitcast Recorder");
        pc.remove_dir(&dir);
        pc = pc.file(&format!(r"{dir}\{kept}"));
        let folder = |pc: &Pc, r: &AppRecord| {
            let mut all = leftovers(pc, &config(), r).into_iter();
            all.find(|f| f.target.display() == dir).expect("offered")
        };
        let f = folder(&pc, &r);
        assert_eq!(f.would_preselect, ticked, "{kept}: {f:#?}");
        // Nobody knows what else is in it.
        let closed = Pc {
            closed: true,
            ..pc.clone()
        };
        assert!(!folder(&closed, &r).would_preselect);
        // Without an uninstaller nobody chose to leave it.
        r.state = RecordState::Gone {
            without_uninstaller: true,
        };
        assert!(folder(&pc, &r).would_preselect);
    }
}

/// Plug-ins often say that they are in the folder where those of all makers are.
#[test]
fn a_folder_that_apps_share_is_not_ticked_with_one_of_them() {
    let shared = r"C:\Program Files\Common Files\VST3".to_string();
    let host = format!(r"{PF}\Orbitcast\plugins");
    let ways = [false, true].map(|a| [false, true].map(|b| (a, b)));
    for (dir, protected) in [(shared, false), (host, true)] {
        for (without_uninstaller, recorded) in ways.into_iter().flatten() {
            let mut pc = orbitcast().app("Zephyr Reverb", &dir);
            let app = find(&pc, "Zephyr Reverb");
            let mut config = config();
            if recorded {
                // Its setup also put a program there whose name begins like the folder's.
                let mut seen = gone(record_app(&pc, &config, &app));
                seen.programs = ["VST3Scan", "Plugins_Scan"]
                    .map(|n| format!(r"{PF}\Zephyr\{n}.exe"))
                    .to_vec();
                seen.names = vec!["vst3scan".into(), "pluginsscan".into()];
                config.recordings = vec![seen];
            }
            let mut r = record_app(&pc, &config, &app);
            r.state = RecordState::Gone {
                without_uninstaller,
            };
            pc.remove_entry("Zephyr Reverb");
            let all = leftovers(&pc, &config, &r);
            let f = all.iter().find(|f| f.target.display() == dir).unwrap();
            assert!(!f.would_preselect, "{f:#?}");
            assert_eq!(f.protected.is_some(), protected, "{f:#?}");
        }
    }
}

/// Without the list nobody knows which other app is in a folder.
#[test]
fn nothing_is_removed_without_an_uninstaller_while_the_list_cannot_be_read() {
    let mut pc = orbitcast();
    let mut r = record_app(&pc, &config(), &find(&pc, "Orbitcast Recorder"));
    r.state = RecordState::Gone {
        without_uninstaller: true,
    };
    assert!(!leftovers(&pc, &config(), &r).is_empty());
    pc.list_fails = true;
    assert!(leftovers(&pc, &config(), &r).is_empty());
}

/// Without the services nobody knows what else starts a program in a folder.
#[test]
fn nothing_is_ticked_while_the_services_cannot_be_read() {
    let mut pc = orbitcast();
    let mut r = record_app(&pc, &config(), &find(&pc, "Orbitcast Recorder"));
    r.state = RecordState::Gone {
        without_uninstaller: false,
    };
    pc.remove_entry("Orbitcast Recorder");
    let ticked = |pc: &Pc| {
        let all = leftovers(pc, &config(), &r);
        all.iter().filter(|f| f.would_preselect).count()
    };
    assert!(ticked(&pc) > 0);
    pc.services_fail = true;
    assert_eq!(ticked(&pc), 0);
}

#[test]
fn a_record_holds_what_is_the_apps_and_nothing_else() {
    let pc = orbitcast();
    let r = record_app(&pc, &config(), &find(&pc, "Orbitcast Recorder"));
    let mut got: Vec<String> = r.items.iter().map(|i| i.target.display()).collect();
    got.sort();
    let mut want = vec![
        r"C:\Program Files\Orbitcast".to_string(),
        format!(r"{ROAM}\Orbitcast Recorder"),
        format!(r"{LOCAL}\Pinecone Studio\Orbitcast"),
        r"C:\Start\Orbitcast.lnk".into(),
        r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run : OrbitTray".into(),
        r"HKCU\Software\Pinecone Studio\Orbitcast".into(),
        r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Orbitcast Recorder_is1".into(),
        "Service OrbitSvc".into(),
        r"Task \Orbitcast\Update".into(),
    ];
    want.sort();
    assert_eq!(got, want);
    assert!(r.items.iter().all(|i| i.used_by.is_empty()), "{r:#?}");
    assert_eq!(r.origin, RecordOrigin::BeforeUninstall);
}

#[test]
fn nothing_is_offered_until_the_app_is_surely_gone() {
    let mut pc = orbitcast();
    let r = record_app(&pc, &config(), &find(&pc, "Orbitcast Recorder"));
    // Not said to be gone, then said so while it is still listed.
    assert!(leftovers(&pc, &config(), &r).is_empty());
    assert!(leftovers(&pc, &config(), &gone(r.clone())).is_empty());
    // The list can't be read: that is not "gone".
    pc.remove_entry("Orbitcast Recorder");
    pc.list_fails = true;
    assert_eq!(still_installed(&pc, &config(), &r.app), None);
    assert!(leftovers(&pc, &config(), &gone(r.clone())).is_empty());
    pc.list_fails = false;
    assert!(!leftovers(&pc, &config(), &gone(r)).is_empty());
}

#[test]
fn what_is_left_gets_the_right_label() {
    use EvidenceClass::*;
    let mut pc = orbitcast();
    let r = gone(record_app(&pc, &config(), &find(&pc, "Orbitcast Recorder")));
    // The uninstaller took its entry, the startup value and most files.
    pc.remove_entry("Orbitcast Recorder");
    pc.run.clear();
    pc.remove_dir(&format!(r"{PF}\Orbitcast"));
    pc = pc.file(&format!(r"{PF}\Orbitcast\old.log"));
    let f = leftovers(&pc, &config(), &r);
    let got = shown(&f);
    let has = |name: &str, class| {
        assert!(
            got.contains(&(name.to_string(), class, None)),
            "{name}: {got:#?}"
        )
    };
    has(r"C:\Program Files\Orbitcast", Proof);
    has("Service OrbitSvc", Proof);
    has(r"Task \Orbitcast\Update", Proof);
    has(r"C:\Start\Orbitcast.lnk", Proof);
    // Settings and data are never selected for the user.
    has(&format!(r"{ROAM}\Orbitcast Recorder"), Strong);
    has(&format!(r"{LOCAL}\Pinecone Studio\Orbitcast"), Strong);
    has(r"HKCU\Software\Pinecone Studio\Orbitcast", Strong);
    assert_eq!(f.len(), 7);
    assert!(f.iter().all(|f| f.would_preselect == (f.class == Proof)));
    let (then, now) = freed(&pc, &r);
    assert_eq!((then, now), (400, 300));

    // A saved game in the install folder: look before it goes.
    pc = pc.file(&format!(r"{PF}\Orbitcast\slot1.sav"));
    let f = leftovers(&pc, &config(), &r);
    let folder = f
        .iter()
        .find(|f| f.target.display() == r"C:\Program Files\Orbitcast")
        .unwrap();
    assert_eq!(folder.class, Strong);
    assert!(!folder.would_preselect);
}

/// Two editions of a game, one uninstalled: their shared data stays protected.
#[test]
fn a_folder_that_another_edition_uses_is_protected() {
    let std_dir = format!(r"{PF}\Lumen Standard");
    let lite_dir = format!(r"{PF}\Lumen Lite");
    let mut pc = Pc::default()
        .app("Lumen Racing", &std_dir)
        .app("Lumen Racing Lite", &lite_dir)
        .file(&format!(r"{LOCAL}\Lumen Racing\slot1.sav"))
        .file(&format!(r"{LOCAL}\zzengine\cache.bin"));
    pc.keys = vec![("Lumen Racing".into(), vec![])];
    let r = record_app(&pc, &config(), &find(&pc, "Lumen Racing"));
    let data = format!(r"{LOCAL}\Lumen Racing");
    let item = r.items.iter().find(|i| i.target.display() == data).unwrap();
    assert_eq!(item.used_by, ["Lumen Racing Lite"]);
    // A folder no name leads to is left out rather than guessed at.
    assert!(!r
        .items
        .iter()
        .any(|i| i.target.display().contains("zzengine")));

    pc.remove_entry("Lumen Racing");
    pc.remove_dir(&std_dir);
    let r = gone(r);
    let f = leftovers(&pc, &config(), &r);
    assert_eq!(f.len(), 2, "{:#?}", shown(&f));
    for i in &f {
        assert_eq!(i.protected.as_deref(), Some("Used by Lumen Racing Lite"));
        assert!(!i.would_preselect);
    }
    // Once the other edition is gone too, the data can go.
    pc.remove_entry("Lumen Racing Lite");
    pc.remove_dir(&lite_dir);
    let f = leftovers(&pc, &config(), &r);
    assert!(f.iter().all(|i| i.protected.is_none()), "{:#?}", shown(&f));
}

/// An app installed inside another app's folder keeps that folder in place.
#[test]
fn a_folder_that_holds_another_app_is_protected() {
    let dir = format!(r"{PF}\Suite");
    let mut pc = Pc::default()
        .app("Suite Writer", &dir)
        .app("Zebra Tool", &format!(r"{dir}\zebra"));
    let r = gone(record_app(&pc, &config(), &find(&pc, "Suite Writer")));
    pc.remove_entry("Suite Writer");
    let f = leftovers(&pc, &config(), &r);
    assert_eq!(f[0].protected.as_deref(), Some("Used by Zebra Tool"));
}

#[test]
fn without_an_uninstaller_its_own_line_goes_too() {
    let mut pc = orbitcast();
    pc.files.retain(|f| !f.ends_with("unins000.exe"));
    let app = find(&pc, "Orbitcast Recorder");
    assert_eq!(app.way, UninstallWay::Missing);
    let mut r = record_app(&pc, &config(), &app);
    r.state = RecordState::Gone {
        without_uninstaller: true,
    };
    let f = leftovers(&pc, &config(), &r);
    assert_eq!(f.len(), 9, "{:#?}", shown(&f));
    assert!(f.iter().any(|f| f.target.display().contains("Uninstall")
        && f.would_preselect
        && f.protected.is_none()));
    // Its own running program is no reason to call the folder someone else's.
    pc.running = vec![format!(r"{PF}\Orbitcast\tray.exe")];
    assert_eq!(shown(&leftovers(&pc, &config(), &r)), shown(&f));
}

#[test]
fn an_install_folder_is_only_taken_from_sure_sources() {
    let folder = |pc: &Pc, n: &str| {
        record_app(pc, &config(), &find(pc, n))
            .items
            .into_iter()
            .find(|i| {
                i.evidence
                    .iter()
                    .any(|e| e.kind == EvidenceKind::InstallFolder)
            })
            .map(|i| i.target.display())
    };
    // No location given: the uninstaller's folder, when it has the app's name.
    let mut pc = Pc::default().app("Quillmark", &format!(r"{PF}\Quillmark"));
    pc.uninstall[0].install_location.clear();
    assert_eq!(folder(&pc, "Quillmark"), Some(format!(r"{PF}\Quillmark")));
    // An uninstaller in a shared place says nothing.
    let mut pc = Pc::default().app("Quillmark", &format!(r"{PF}\Setup Cache"));
    pc.uninstall[0].install_location.clear();
    assert_eq!(folder(&pc, "Quillmark"), None);
    // A location that is a whole Program Files folder, or one above it.
    for bad in [PF, r"C:\", r"C:\Users"] {
        let mut pc = Pc::default().app("Quillmark", &format!(r"{PF}\Setup Cache"));
        pc.uninstall[0].install_location = bad.into();
        assert_eq!(folder(&pc, "Quillmark"), None, "{bad}");
    }
    // Windows Installer knows where it put the files.
    let mut pc = Pc::default()
        .file(&format!(r"{PF}\Quill\app\q.exe"))
        .file(&format!(r"{PF}\Quill\lib\q.dll"));
    let mut placed = pc.files.clone();
    placed.push(r"C:\Windows\System32\q.dll".into());
    pc.msi_files.insert(MSI.into(), placed);
    pc.uninstall.push(UninstallEntry {
        hive: Some(Hive::LocalMachine),
        view: Some(RegView::Native64),
        key: "K".into(),
        key_name: MSI.into(),
        display_name: "Quillmark".into(),
        windows_installer: true,
        ..Default::default()
    });
    assert_eq!(folder(&pc, "Quillmark"), Some(format!(r"{PF}\Quill")));
}

/// Some classic installers add such a package for their Explorer menu.
fn with_menu_package(mut pc: Pc, dir: &str) -> Pc {
    pc.store.push(StorePackage {
        family: "Harbor_a1".into(),
        full_name: "Harbor_1.0_a1".into(),
        name: "Harbor Merge".into(),
        external: Some(dir.into()),
        ..Default::default()
    });
    pc
}

#[test]
fn a_menu_package_is_a_part_of_its_app() {
    let dir = format!(r"{PF}\Harbor");
    let mut pc = with_menu_package(Pc::default().app("Harbor Merge x64", &dir), &dir);
    pc = pc.file(&format!(r"{ROAM}\Harbor Merge\settings.ini"));
    let names = |pc: &Pc| -> Vec<String> {
        let apps = installed_apps(pc, &config()).apps;
        apps.into_iter().map(|a| a.identity.name).collect()
    };
    assert_eq!(names(&pc), ["Harbor Merge x64"]);
    // Also when the entry doesn't say where the app is.
    pc.uninstall[0].install_location = String::new();
    assert_eq!(names(&pc), ["Harbor Merge x64"]);
    // A record of the package alone is still about something installed.
    let alone = AppIdentity {
        id: "STORE:Harbor_a1".into(),
        source: AppSource::Store,
        ..find(&pc, "Harbor Merge x64").identity
    };
    assert_eq!(still_installed(&pc, &config(), &alone), Some(true));

    let r = record_app(&pc, &config(), &find(&pc, "Harbor Merge x64"));
    assert!(r.items.iter().all(|i| i.used_by.is_empty()), "{r:#?}");
    // Its uninstaller left the package: the app is not gone, and nothing is offered.
    pc.uninstall.clear();
    assert_eq!(names(&pc), ["Harbor Merge"], "now it can be uninstalled");
    let o = others(&pc, &config(), &r);
    assert_eq!(o.same, ["Harbor Merge (Store)"]);
    assert!(leftovers(&pc, &config(), &gone(r.clone())).is_empty());
    pc.store.clear();
    assert_eq!(others(&pc, &config(), &r), Others::default());
    assert_eq!(leftovers(&pc, &config(), &gone(r)).len(), 2);
}

#[test]
fn the_same_app_from_two_places_is_not_gone_after_one() {
    let mut pc = Pc::default()
        .app("Tide Winds", &format!(r"{PF}\Tide Winds"))
        .file(&format!(r"{LOCAL}\Tide Winds\save.sav"));
    pc.store.push(StorePackage {
        family: "Tide_b2".into(),
        full_name: "Tide_1_b2".into(),
        name: "Tide Winds".into(),
        ..Default::default()
    });
    let list = installed_apps(&pc, &config()).apps;
    assert_eq!(list.len(), 2, "two that can be uninstalled one by one");
    for a in list {
        let mut after = pc.clone();
        match a.identity.source {
            AppSource::Store => after.store.clear(),
            _ => after.uninstall.clear(),
        }
        let r = record_app(&pc, &config(), &a);
        assert_eq!(others(&after, &config(), &r).same.len(), 1);
        assert!(leftovers(&after, &config(), &gone(r)).is_empty());
    }
    // Another version in a folder of its own is told, but doesn't keep the
    // review back.
    let mut pc = Pc::default()
        .app("Tide Winds 1.0", &format!(r"{PF}\Tide1"))
        .app("Tide Winds 2.0", &format!(r"{PF}\Tide2"));
    let r = record_app(&pc, &config(), &find(&pc, "Tide Winds 1.0"));
    pc.remove_entry("Tide Winds 1.0");
    let o = others(&pc, &config(), &r);
    assert!(o.same.is_empty());
    assert_eq!(o.beside, ["Tide Winds 2.0 (Windows)"]);
    assert_eq!(leftovers(&pc, &config(), &gone(r)).len(), 1);
}

#[test]
fn an_empty_folder_of_the_maker_goes_too() {
    let up = format!(r"{PF}\Pinecone Studio");
    let dir = format!(r"{up}\Reel");
    let mut pc = Pc::default()
        .app("Reel Player", &dir)
        .file(&format!(r"{PF}\Common Tools\x.dll"));
    let r = gone(record_app(&pc, &config(), &find(&pc, "Reel Player")));
    let left = |pc: &Pc| -> Vec<(String, bool)> {
        leftovers(pc, &config(), &r)
            .iter()
            .map(|f| (f.target.display(), f.would_preselect))
            .collect()
    };
    // The app's own folder is still in it.
    pc.remove_entry("Reel Player");
    assert_eq!(left(&pc), [(dir.clone(), true)]);
    pc.remove_dir(&dir);
    pc.empty = vec![up.clone()];
    assert_eq!(left(&pc), [(up.clone(), true)]);
    // Something else is in it, even an empty folder.
    pc.empty = vec![format!(r"{up}\Other")];
    assert!(left(&pc).is_empty());
    // Another app of the same maker is installed elsewhere.
    pc.empty = vec![up.clone()];
    let other = pc.clone().app("Quillmark", &format!(r"{PF}\Quillmark"));
    assert!(left(&other).is_empty());
    // A folder that only happens to hold the app is not its maker's.
    let shared = format!(r"{PF}\Portable Things");
    let mut pc = Pc::default().app("Reel Player", &format!(r"{shared}\Reel"));
    let r = gone(record_app(&pc, &config(), &find(&pc, "Reel Player")));
    pc.uninstall.clear();
    pc.files.clear();
    pc.empty = vec![shared];
    assert!(leftovers(&pc, &config(), &r).is_empty());
}

fn recorded(target: Target) -> RecordItem {
    RecordItem {
        doubted: false,
        target,
        evidence: vec![Evidence::new(
            EvidenceKind::CreatedDuringInstall,
            "Created by the installer",
        )],
        used_by: vec![],
        contents: None,
    }
}

fn why(f: &[Finding], shown: &str) -> Option<String> {
    let f = f.iter().find(|f| f.target.display() == shown);
    f.unwrap_or_else(|| panic!("{shown} is not shown"))
        .protected
        .clone()
}

/// Any program of the person can write a record of an app that never was. It offers nothing
/// of Windows, of other apps or of other people.
#[test]
fn a_record_that_anyone_can_have_written_claims_no_service_of_others() {
    let mut pc = orbitcast();
    let service = |name: &str, image: &str| ServiceEntry {
        name: name.into(),
        image_path: image.into(),
        ..Default::default()
    };
    let others = [
        service("Spooler", r"C:\Windows\System32\spoolsv.exe"),
        service("Tcpip", r"System32\drivers\tcpip.sys"),
        service("NoImage", ""),
        service("PadSvc", &format!("\"{PF}\\Padlink\\padlink.exe\"")),
    ];
    pc.services = others.to_vec();
    pc = pc.file(r"C:\Windows\System32\spoolsv.exe");
    pc = pc.file(&format!(r"{PF}\Padlink\padlink.exe"));
    let secret = r"C:\Users\Bob\Documents\Secret";
    pc = pc.file(&format!(r"{secret}\letter.txt"));
    let mut r = gone(record_app(&pc, &config(), &find(&pc, "Orbitcast Recorder")));
    pc.remove_entry("Orbitcast Recorder");
    let more = [
        EvidenceKind::CreatedDuringInstall,
        EvidenceKind::StartsAppProgram,
    ];
    for kind in more {
        r.items.clear();
        let targets = others.iter().map(|s| Target::Service {
            name: s.name.clone(),
        });
        let home = Target::Folder {
            path: r"C:\Windows\System32".into(),
        };
        let folder = Target::Folder {
            path: secret.into(),
        };
        for t in targets.chain([home, folder]) {
            let mut i = recorded(t);
            i.doubted = true;
            i.evidence = vec![Evidence::new(
                kind,
                r"Starts C:\Windows\System32\spoolsv.exe",
            )];
            r.items.push(i);
        }
        let all = leftovers(&pc, &config(), &r);
        for f in &all {
            assert!(f.protected.is_some(), "{f:#?}");
        }
        assert!(all.iter().any(|f| f.target.display() == secret));
    }
}

#[test]
fn parts_of_another_app_from_the_same_setup_stay() {
    let own = format!(r"{PF}\Harbor");
    let drv = format!(r"{PF}\Padlink");
    let mut pc = Pc::default()
        .app("Harbor Launcher", &own)
        .file(&format!(r"{drv}\padlink.exe"));
    // It only has a Windows Installer line, which says nothing about its folder.
    let line = UninstallEntry {
        hive: Some(Hive::LocalMachine),
        view: Some(RegView::Native64),
        key: format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{MSI}"),
        key_name: MSI.into(),
        display_name: "Padlink".into(),
        windows_installer: true,
        uninstall_string: format!("MsiExec.exe /X{MSI}"),
        ..Default::default()
    };
    pc.msi_files
        .insert(MSI.into(), vec![format!(r"{drv}\padlink.exe")]);
    pc.uninstall.push(line.clone());
    let service = |name: &str, p: String| ServiceEntry {
        name: name.into(),
        image_path: format!("\"{p}\""),
        ..Default::default()
    };
    pc.services = vec![
        service("PadSvc", format!(r"{drv}\padlink.exe")),
        service("HarborSvc", format!(r"{own}\svc.exe")),
    ];
    pc.tasks.push(TaskEntry {
        mine: true,
        path: r"\Pad\Check".into(),
        programs: vec![format!(r"{drv}\padlink.exe")],
        other_actions: 0,
        theirs: false,
    });
    let mut r = record_app(&pc, &config(), &find(&pc, "Harbor Launcher"));
    let key = Target::RegKey {
        hive: Hive::LocalMachine,
        view: RegView::Native64,
        key: line.key.clone(),
    };
    for t in [
        key.clone(),
        Target::Folder { path: drv.clone() },
        Target::Service {
            name: "PadSvc".into(),
        },
        Target::Task {
            path: r"\Pad\Check".into(),
        },
    ] {
        r.add(recorded(t));
    }
    let r = gone(r);
    pc.remove_entry("Harbor Launcher");
    pc.remove_dir(&own);
    let left = leftovers(&pc, &config(), &r);
    let part = Some("Part of Padlink, which is installed".to_string());
    for t in [&key.display(), &drv, "Service PadSvc", r"Task \Pad\Check"] {
        assert_eq!(why(&left, t), part, "{t}");
    }
    assert_eq!(why(&left, "Service HarborSvc"), None, "the app's own");
    assert!(left
        .iter()
        .all(|f| f.protected.is_none() || !f.would_preselect));

    // Once that app is gone as well, its things are only what the setup left.
    pc.uninstall.clear();
    pc.msi_files.clear();
    let left = leftovers(&pc, &config(), &r);
    assert_eq!(why(&left, "Service PadSvc"), None);
    assert_eq!(why(&left, &drv), None);
}

#[test]
fn what_starts_a_program_in_a_folder_that_stays_does_too() {
    let own = format!(r"{PF}\Harbor");
    let shared = format!(r"{PF}\Pinecone Updater");
    let mut pc = Pc::default()
        .app("Harbor", &own)
        .app("Quillmark", &format!(r"{shared}\Quillmark"))
        .file(&format!(r"{shared}\up.exe"));
    pc.tasks.push(TaskEntry {
        mine: true,
        path: r"\Pinecone\Up".into(),
        programs: vec![format!(r"{shared}\up.exe")],
        other_actions: 0,
        theirs: false,
    });
    let mut r = record_app(&pc, &config(), &find(&pc, "Harbor"));
    r.add(recorded(Target::Folder {
        path: shared.clone(),
    }));
    r.add(recorded(Target::Task {
        path: r"\Pinecone\Up".into(),
    }));
    pc.remove_entry("Harbor");
    let left = leftovers(&pc, &config(), &gone(r.clone()));
    assert_eq!(why(&left, &shared), Some("Used by Quillmark".into()));
    assert_eq!(
        why(&left, r"Task \Pinecone\Up"),
        Some(format!("Starts a program in {shared}, which stays"))
    );
    // With nobody else there, both can go.
    pc.remove_entry("Quillmark");
    let left = leftovers(&pc, &config(), &gone(r));
    assert_eq!(why(&left, r"Task \Pinecone\Up"), None);
}

/// Betterbird keeps its mail in Thunderbird's folder.
#[test]
fn a_data_folder_that_another_app_uses_too() {
    let (own, other) = (format!(r"{PF}\Harbor Mail"), format!(r"{PF}\Betterquay"));
    let mail = format!(r"{ROAM}\Harbor Mail");
    let mut pc = Pc::default()
        .app("Harbor Mail", &own)
        .app("Betterquay", &other)
        .file(&format!(r"{mail}\inbox.db"));
    let r = record_app(&pc, &config(), &find(&pc, "Harbor Mail"));
    pc.remove_entry("Harbor Mail");
    pc.remove_dir(&own);
    let r = gone(r);
    let mail_of = |pc: &Pc| {
        let left = leftovers(pc, &config(), &r);
        let f = left.into_iter().find(|f| f.target.display() == mail);
        f.expect("the mail is listed")
    };
    let f = mail_of(&pc);
    assert_eq!((f.class, f.protected), (EvidenceClass::Strong, None));

    // Its own settings say so.
    let ini = "[App]\nVendor=Betterquay Project\nName=Betterquay\nProfile=Harbor Mail\n\n[Gecko]\nProfile=X";
    let at = format!(r"{other}\application.ini").to_lowercase();
    pc.texts.insert(at.clone(), ini.into());
    let f = mail_of(&pc);
    assert_eq!(f.protected.as_deref(), Some("Used by Betterquay"));
    pc.texts.remove(&at);

    // It is open right now.
    let ago = |hours: u64| {
        let t = std::time::SystemTime::now() - std::time::Duration::from_secs(hours * 3600);
        residue_core::time::rfc3339(t)
    };
    pc.written_at = Some(ago(0));
    pc.open = vec!["Betterquay".into()];
    let f = mail_of(&pc);
    assert_eq!((f.class, f.protected), (EvidenceClass::Weak, None));
    let said = |f: &Finding, what: &str| f.evidence.iter().any(|e| e.detail.contains(what));
    assert!(mail_of(&pc)
        .evidence
        .iter()
        .any(|e| e.detail == "Betterquay has files in it open"));
    pc.open.clear();

    // Written just now, by the uninstaller perhaps.
    assert_eq!(mail_of(&pc).class, EvidenceClass::Strong);
    // But not two days after it.
    let mut old = r.clone();
    old.recorded_at = ago(48);
    let left = leftovers(&pc, &config(), &old);
    let f = left.iter().find(|f| f.target.display() == mail).unwrap();
    assert_eq!(f.class, EvidenceClass::Weak);
    assert!(
        said(f, "after Harbor Mail was last seen installed"),
        "{f:#?}"
    );
}

#[test]
fn a_record_cant_offer_what_starts_another_app() {
    let own = format!(r"{PF}\Harbor");
    let guard = format!(r"{PF}\Quillmark");
    let mut pc = Pc::default()
        .app("Harbor", &own)
        .app("Quillmark", &guard)
        .file(&format!(r"{guard}\svc.exe"));
    pc.services = vec![ServiceEntry {
        name: "QuillSvc".into(),
        image_path: format!("\"{guard}\\svc.exe\""),
        ..Default::default()
    }];
    let mut r = record_app(&pc, &config(), &find(&pc, "Harbor"));
    r.add(recorded(Target::Service {
        name: "QuillSvc".into(),
    }));
    pc.remove_entry("Harbor");
    let left = leftovers(&pc, &config(), &gone(r.clone()));
    let theirs = "Starts a program of Quillmark, which is installed";
    assert_eq!(why(&left, "Service QuillSvc"), Some(theirs.into()));
    // Once that app is gone too, nothing holds it.
    pc.remove_entry("Quillmark");
    let left = leftovers(&pc, &config(), &gone(r));
    assert_eq!(why(&left, "Service QuillSvc"), None);
}

#[test]
fn names_that_many_apps_share_are_nobodys_leftovers() {
    let own = format!(r"{PF}\Harbor");
    let squirrel = format!(r"{LOCAL}\SquirrelTemp");
    let mut pc = Pc::default()
        .app("Harbor", &own)
        .file(&format!(r"{squirrel}\setup.log"));
    let class = |n: &str| ProgIdEntry {
        name: n.into(),
        key: format!(r"Software\Classes\{n}"),
        commands: vec![format!(r#""{own}\Harbor.exe" "%1""#)],
    };
    pc.file_types = vec![class("mailto"), class("tel"), class("HarborCall")];
    let mut r = record_app(&pc, &config(), &find(&pc, "Harbor"));
    r.add(recorded(Target::Folder {
        path: squirrel.clone(),
    }));
    for n in ["mailto", "tel", "HarborCall"] {
        r.add(recorded(Target::RegKey {
            hive: Hive::CurrentUser,
            view: RegView::Native64,
            key: format!(r"Software\Classes\{n}"),
        }));
    }
    pc.remove_entry("Harbor");
    pc.remove_dir(&own);
    let left = leftovers(&pc, &config(), &gone(r));
    assert!(why(&left, &squirrel).is_some());
    assert!(why(&left, r"HKCU\Software\Classes\mailto").is_some());
    assert!(why(&left, r"HKCU\Software\Classes\tel").is_some());
    assert_eq!(why(&left, r"HKCU\Software\Classes\HarborCall"), None);
    // A normal scan says the same.
    let scan = residue_scan::scan(&pc, &config()).findings;
    assert!(why(&scan, r"HKCU\Software\Classes\mailto").is_some());
    assert_eq!(why(&scan, r"HKCU\Software\Classes\HarborCall"), None);
}

#[test]
fn a_setup_file_is_not_an_app_that_uses_the_folders() {
    let down = r"C:\Users\Ann\Downloads";
    let setup = format!(r"{down}\Harbor_2.0_x64.exe");
    let data = format!(r"{ROAM}\Harbor");
    let mut pc = Pc::default()
        .app("Harbor", &format!(r"{PF}\Harbor"))
        .file(&format!(r"{data}\settings.ini"))
        .file(&setup);
    pc.remembered = vec![setup.clone()];
    let r = gone(record_app(&pc, &config(), &find(&pc, "Harbor")));
    pc.uninstall.clear();
    pc.remove_dir(&format!(r"{PF}\Harbor"));

    // Nobody knows what the file is, so it holds the folder, and is named.
    let said = why(&leftovers(&pc, &config(), &r), &data).unwrap();
    assert!(said.contains("Harbor_2.0_x64.exe in Downloads"), "{said}");

    // A recording knows that very file as the setup.
    let mut known = r.clone();
    known.installs = vec![InstallNote {
        started_at: String::new(),
        finished_at: String::new(),
        setup: Some("Harbor_2.0_x64.exe".into()),
        setup_path: Some(setup.to_uppercase()),
        version: "2.0".into(),
        complete: true,
        automatic: false,
    }];
    assert_eq!(why(&leftovers(&pc, &config(), &known), &data), None);
    // Kept elsewhere it can be an app of its own that also installed something.
    let desk = r"C:\Users\Ann\Desktop\Harbor\harbor.exe";
    let mut other = pc.clone().file(desk);
    other.remembered = vec![desk.into()];
    let mut by_app = known.clone();
    by_app.installs[0].setup_path = Some(desk.into());
    assert!(why(&leftovers(&other, &config(), &by_app), &data).is_some());

    // Another program there can be a portable copy.
    let portable = format!(r"{down}\Harbor Portable\Harbor.exe");
    pc = pc.file(&portable);
    pc.remembered.push(portable);
    assert!(why(&leftovers(&pc, &config(), &known), &data).is_some());
    // One elsewhere is simply another app.
    let usb = r"C:\Tools\Harbor.exe";
    pc = pc.file(usb);
    pc.remembered = vec![usb.into()];
    assert_eq!(
        why(&leftovers(&pc, &config(), &known), &data),
        Some("Used by Harbor.exe, a program you opened before".into())
    );
}

#[test]
fn data_named_after_its_program_is_found() {
    // Installed in a folder that begins with a name Windows uses.
    let dir = format!(r"{LOCAL}\Programs\Microsoft Quill");
    let mut pc = Pc::default()
        .app("Microsoft Quill Studio", &dir)
        .file(&format!(r"{dir}\Inkpot.exe"))
        .file(&format!(r"{ROAM}\Inkpot\settings.json"));
    let r = record_app(&pc, &config(), &find(&pc, "Microsoft Quill Studio"));
    pc.uninstall.clear();
    pc.remove_dir(&dir);
    let left = shown(&leftovers(&pc, &config(), &gone(r)));
    let data = format!(r"{ROAM}\Inkpot");
    assert_eq!(left, [(data, EvidenceClass::Strong, None)]);
}

#[test]
fn a_second_look_finds_what_came_later() {
    let dir = format!(r"{PF}\Harbor");
    let mut pc = Pc::default().app("Harbor Workplace", &dir);
    pc.keys = vec![("Pinecone Studio".into(), vec!["Harbor".into()])];
    pc.machine_keys = vec![
        r"SOFTWARE\Pinecone Studio\Harbor".into(),
        r"SOFTWARE\WOW6432Node\Pinecone Studio\Harbor".into(),
        r"SOFTWARE\WOW6432Node\Unrelated".into(),
    ];
    let mut r = record_app(&pc, &config(), &find(&pc, "Harbor Workplace"));
    let before = r.items.len();
    // Its uninstaller writes a last setting under another name of the app.
    pc.uninstall.clear();
    pc.remove_dir(&dir);
    pc.keys.push(("Harbor".into(), vec![]));
    pc.keys.push(("Somebody".into(), vec![]));
    look_again(&pc, &config(), &mut r);
    let new: Vec<String> = r.items[before..]
        .iter()
        .map(|i| i.target.display())
        .collect();
    assert_eq!(
        new,
        [
            r"HKCU\Software\Harbor",
            r"HKLM\SOFTWARE\Pinecone Studio\Harbor",
            r"HKLM\SOFTWARE\WOW6432Node\Pinecone Studio\Harbor",
        ]
    );
    let left = leftovers(&pc, &config(), &gone(r.clone()));
    assert!(left.iter().all(|f| !f.would_preselect), "{left:#?}");
    // Looking twice adds nothing.
    let n = r.items.len();
    look_again(&pc, &config(), &mut r);
    assert_eq!(r.items.len(), n);
}

/// Settings for all users that no recording knows of are at least mentioned.
#[test]
fn settings_for_everyone_are_mentioned() {
    let dir = format!(r"{PF}\Reel");
    let mut pc = Pc::default().app("Pinecone Reel", &dir);
    pc.uninstall[0].publisher = "Pinecone LLC".into();
    let ours = [
        r"SOFTWARE\Pinecone Reel",
        r"SOFTWARE\WOW6432Node\Pinecone\Reel",
    ];
    let others = [
        r"SOFTWARE\Pinecone\Other",
        r"SOFTWARE\Reel",
        r"SOFTWARE\Pinecone",
    ];
    pc.machine_keys = ours.iter().chain(&others).map(|k| k.to_string()).collect();
    let mut r = record_app(&pc, &config(), &find(&pc, "Pinecone Reel"));
    pc.uninstall.clear();
    pc.remove_dir(&dir);
    look_again(&pc, &config(), &mut r);
    let left = leftovers(&pc, &config(), &gone(r));
    let mut shown: Vec<String> = left.iter().map(|f| f.target.display()).collect();
    shown.sort();
    assert_eq!(shown, ours.map(|k| format!(r"HKLM\{k}")));
    assert!(left.iter().all(|f| !f.would_preselect), "{left:#?}");
}

/// A folder that stays names who it stays for.
#[test]
fn the_reason_names_who_holds_a_folder() {
    let data = format!(r"{ROAM}\Pinecone Reel");
    let mut pc = Pc::default()
        .app("Pinecone Reel", &format!(r"{PF}\Pinecone Reel"))
        .app("Lumen", &format!(r"{PF}\Lumen"))
        .file(&format!(r"{data}\settings.ini"));
    pc.uninstall[0].publisher = "Pinecone, Inc.".into();
    pc.uninstall[1].publisher = "Pinecone, Inc.".into();
    let r = gone(record_app(&pc, &config(), &find(&pc, "Pinecone Reel")));
    pc.remove_entry("Pinecone Reel");
    pc.remove_dir(&format!(r"{PF}\Pinecone Reel"));
    // Another app of the maker is still there. The folder has the name of the app that is
    // gone, which Lumen has no use for.
    assert_eq!(why(&leftovers(&pc, &config(), &r), &data), None);
    // Unless the name is the maker's own.
    let maker = format!(r"{ROAM}\Pinecone");
    let mut of_both = r.clone();
    of_both.add(recorded(Target::Folder {
        path: maker.clone(),
    }));
    let both = pc.clone().file(&format!(r"{maker}\shared.ini"));
    assert_eq!(
        why(&leftovers(&both, &config(), &of_both), &maker).as_deref(),
        Some("May be used by Lumen, which has the same maker")
    );
    // A service in the folder surely uses it.
    let mut busy = pc.clone();
    busy.services = vec![ServiceEntry {
        name: "PineSync".into(),
        display_name: "Pinecone Sync".into(),
        image_path: format!(r"{data}\sync.exe"),
        ..Default::default()
    }];
    assert_eq!(
        why(&leftovers(&busy, &config(), &r), &data).as_deref(),
        Some("Used by the service Pinecone Sync")
    );
    // With nobody left it is offered.
    pc.remove_entry("Lumen");
    pc.remove_dir(&format!(r"{PF}\Lumen"));
    assert_eq!(why(&leftovers(&pc, &config(), &r), &data), None);
}

/// Windows can still list a small package after its app was deleted by hand.
#[test]
fn a_package_without_its_folder_holds_nothing() {
    let dir = format!(r"{PF}\Harbor");
    let menu = format!(r"{ROAM}\Microsoft\Windows\Start Menu\Programs");
    let pc = Pc::default().file(&format!(r"{dir}\Harbor.exe"));
    let mut pc = with_menu_package(pc, &dir);
    pc.empty = vec![format!(r"{menu}\Harbor Merge")];
    let listed = |pc: &Pc| {
        let r = residue_scan::scan(pc, &config());
        let it = r.findings.into_iter().find(
            |f| matches!(&f.target, Target::Folder { path } if *path == format!(r"{menu}\Harbor Merge")),
        );
        it.map(|f| f.would_preselect)
    };
    assert_eq!(listed(&pc), None, "its programs are there");
    pc.remove_dir(&dir);
    assert_eq!(listed(&pc), Some(false));
}

#[test]
fn the_empty_start_menu_folder_of_its_shortcuts_goes_too() {
    let menu = r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs";
    let dir = format!(r"{PF}\Harbor");
    let mut pc = Pc::default().app("Harbor", &dir);
    for (folder, name) in [("Harbor Tools", "Harbor"), ("Accessories", "Harbor Pad")] {
        let path = format!(r"{menu}\{folder}\{name}.lnk");
        pc.shortcuts.push(ShortcutEntry {
            path: path.clone(),
            place: ShortcutPlace::StartMenu,
            target: format!(r"{dir}\Harbor.exe"),
            msi_product: None,
            given: Vec::new(),
            folder: String::new(),
        });
        pc = pc.file(&path);
    }
    let r = gone(record_app(&pc, &config(), &find(&pc, "Harbor")));
    pc.uninstall.clear();
    pc.remove_dir(&dir);
    pc.remove_dir(menu);
    pc.shortcuts.clear();
    let own = format!(r"{menu}\Harbor Tools");
    pc.empty = vec![own.clone(), format!(r"{menu}\Accessories")];
    let left = leftovers(&pc, &config(), &r);
    assert_eq!(
        shown(&left),
        [(own.clone(), EvidenceClass::Proof, None)],
        "not Windows' own folder"
    );
    // Something is in it again.
    pc = pc.file(&format!(r"{own}\Other.lnk"));
    assert!(leftovers(&pc, &config(), &r).is_empty());
}

/// Any program can write a line in the person's own list of apps, about any folder, and
/// change what Residue noted down about an app. Neither may tick something of everyone's.
#[test]
fn what_any_program_could_have_written_is_never_sure() {
    let dir = format!(r"{PF}\Zephyr");
    let ticked = |hive: Hive, doubted: bool, dir: &str| {
        let mut pc = Pc::default().app("Zephyr", dir);
        pc.uninstall[0].hive = Some(hive);
        let app = installed_apps(&pc, &ScanConfig::default()).apps.remove(0);
        let mut rec = record_app(&pc, &ScanConfig::default(), &app);
        if doubted {
            rec.doubt();
        }
        pc.remove_entry("Zephyr");
        pc.files.retain(|f| !f.ends_with(".exe"));
        pc.files.push(format!(r"{dir}\log.txt"));
        rec.state = RecordState::Gone {
            without_uninstaller: false,
        };
        let left = leftovers(&pc, &ScanConfig::default(), &rec);
        let folder = left.iter().find(
            |f| matches!(&f.target, Target::Folder { path } if path.eq_ignore_ascii_case(dir)),
        );
        folder.expect("it is offered").would_preselect
    };
    assert!(ticked(Hive::LocalMachine, false, &dir));
    assert!(!ticked(Hive::LocalMachine, true, &dir));
    assert!(!ticked(Hive::CurrentUser, false, &dir));
    let own = format!(r"{LOCAL}\Zephyr");
    assert!(ticked(Hive::CurrentUser, false, &own));
}

const SECOND: &str = "{33333333-3333-3333-3333-333333333333}";

/// An app of Windows Installer that doesn't say where it is, as many of them.
fn placed(name: &str, code: &str) -> UninstallEntry {
    UninstallEntry {
        hive: Some(Hive::LocalMachine),
        view: Some(RegView::Native64),
        key: format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{code}"),
        key_name: code.into(),
        display_name: name.into(),
        publisher: "Quillmark".into(),
        windows_installer: true,
        uninstall_string: format!("MsiExec.exe /X{code}"),
        ..Default::default()
    }
}

#[test]
fn a_folder_with_files_that_windows_installer_put_there_for_another_app_stays() {
    let dir = format!(r"{PF}\Cast");
    let folder_of = |pc: &Pc, rec: AppRecord| {
        let all = leftovers(pc, &config(), &gone(rec));
        let mut all = all.into_iter();
        let of = |f: &Finding| matches!(&f.target, Target::Folder { path } if *path == dir);
        all.find(of).and_then(|f| f.protected)
    };
    // A codec in the folder of the app it is for.
    let mut pc = Pc::default()
        .file(&format!(r"{dir}\cast.exe"))
        .file(&format!(r"{dir}\plugins\tern.dll"))
        .file(&format!(r"{dir}\tern.ini"));
    pc.uninstall.push(placed("Tern Codec", MSI));
    pc.uninstall.push(placed("Orbit Broadcaster", SECOND));
    let tern = [r"plugins\tern.dll", "tern.ini"].map(|f| format!(r"{dir}\{f}"));
    pc.msi_files.insert(MSI.into(), tern.to_vec());
    pc.msi_files
        .insert(SECOND.into(), vec![format!(r"{dir}\cast.exe")]);
    let rec = record_app(&pc, &config(), &find(&pc, "Tern Codec"));
    pc.remove_entry("Tern Codec");
    pc.files.retain(|f| !f.contains("tern"));
    let why = folder_of(&pc, rec);
    assert_eq!(
        why.as_deref(),
        Some("Part of Orbit Broadcaster, which is installed")
    );

    // The app is uninstalled and the codec stays.
    let mut pc = Pc::default()
        .app("Cast", &dir)
        .file(&format!(r"{dir}\plugins\tern.dll"));
    pc.uninstall.push(placed("Tern Codec", SECOND));
    pc.msi_files
        .insert(SECOND.into(), vec![format!(r"{dir}\plugins\tern.dll")]);
    let rec = record_app(&pc, &config(), &find(&pc, "Cast"));
    pc.remove_entry("Cast");
    pc.files.retain(|f| f.contains("plugins"));
    let why = folder_of(&pc, rec);
    assert_eq!(
        why.as_deref(),
        Some("Part of Tern Codec, which is installed")
    );
}

fn sync(command: &str) -> RunValue {
    RunValue {
        hive: Hive::CurrentUser,
        view: RegView::Native64,
        key: r"Software\Microsoft\Windows\CurrentVersion\Run".into(),
        name: "Sync".into(),
        command: command.into(),
    }
}

#[test]
fn an_entry_that_starts_something_else_by_now_is_not_the_apps() {
    let dir = format!(r"{PF}\Orbitcast");
    let mut pc = Pc::default()
        .app("Orbitcast", &dir)
        .file(&format!(r"{dir}\sync.exe"))
        .file(r"C:\Tools\mine.exe");
    pc.run.push(sync(&format!(r"{dir}\sync.exe")));
    let rec = gone(record_app(&pc, &config(), &find(&pc, "Orbitcast")));
    pc.remove_entry("Orbitcast");
    pc.remove_dir(&dir);
    let left = shown(&leftovers(&pc, &config(), &rec));
    assert_eq!((left[0].1, &left[0].2), (EvidenceClass::Proof, &None));
    pc.run = vec![sync(r"C:\Tools\mine.exe")];
    let left = shown(&leftovers(&pc, &config(), &rec));
    let why = r"It starts C:\Tools\mine.exe now, which isn't the app's";
    assert_eq!(left[0].2.as_deref(), Some(why));
    // Nobody can tell what a script starts, and it can be another app's by now.
    pc.run = vec![sync(r#"wscript.exe "C:\Program Files\Orbit 2\start.vbs""#)];
    let left = shown(&leftovers(&pc, &config(), &rec));
    let why = "Residue can't tell what it starts now";
    assert_eq!(left[0].2.as_deref(), Some(why));
    pc.run = vec![sync(&format!(r#"wscript.exe "{dir}\start.vbs""#))];
    let left = shown(&leftovers(&pc, &config(), &rec));
    assert_eq!((left[0].1, &left[0].2), (EvidenceClass::Strong, &None));
}

/// The app was in another folder once, which holds the person's own things by now.
#[test]
fn where_an_app_was_before_is_not_its_folder() {
    let old = r"D:\Shelf";
    let mut pc = Pc::default().app("Orbit", old).file(r"D:\Shelf\sync.exe");
    pc.run.push(sync(r"D:\Shelf\sync.exe"));
    let mut first = record_app(&pc, &config(), &find(&pc, "Orbit"));
    pc.remove_entry("Orbit");
    pc.remove_dir(old);
    let new = format!(r"{PF}\Orbit");
    pc = pc.file(r"D:\Shelf\list.txt").app("Orbit", &new);
    pc.run = vec![sync(r"D:\Mine\sync.exe")];
    let mut now = record_app(&pc, &config(), &find(&pc, "Orbit"));
    first.only_seen();
    now.take_over(first);
    pc.remove_entry("Orbit");
    pc.remove_dir(&new);
    assert!(leftovers(&pc, &config(), &gone(now)).is_empty());
}

/// A setup file can make a record of an app that nobody recorded. What only that says is
/// never reason enough to tick something, an empty folder included.
#[test]
fn a_doubted_record_ticks_no_empty_folder() {
    let menu = r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs";
    let dir = format!(r"{PF}\Harbor");
    for (kind, doubted) in [
        (EvidenceKind::CreatedDuringInstall, true),
        (EvidenceKind::CreatedDuringInstall, false),
        (EvidenceKind::LinkedDuringInstall, false),
        (EvidenceKind::AppearedDuringInstall, false),
        (EvidenceKind::StartsAppProgram, false),
    ] {
        let sure = kind == EvidenceKind::StartsAppProgram;
        let mut pc = Pc::default().app("Harbor", &dir);
        let mut r = gone(record_app(&pc, &config(), &find(&pc, "Harbor")));
        for target in [
            Target::Shortcut {
                path: format!(r"{menu}\Company Tools\x.lnk"),
            },
            Target::Folder {
                path: format!(r"{PF}\Harbor Tools\sub"),
            },
        ] {
            r.items.push(RecordItem {
                doubted,
                target,
                evidence: vec![Evidence::new(kind, "x")],
                used_by: vec![],
                contents: None,
            });
        }
        pc.uninstall.clear();
        pc.remove_dir(&dir);
        pc.empty = vec![
            format!(r"{menu}\Company Tools"),
            format!(r"{PF}\Harbor Tools"),
        ];
        let found = leftovers(&pc, &config(), &r);
        assert_eq!(found.len(), 2, "{found:?}");
        for f in found {
            assert_eq!(f.would_preselect, sure, "{f:?}");
        }
    }
}

/// A tool that a setup brought along, without a line of its own, and that the person uses.
#[test]
fn a_tool_that_came_with_an_app_and_is_used_stays() {
    for tool in [
        r"C:\ProgramData\Quill",
        r"C:\Users\Ann\AppData\Local\Programs\Quill",
    ] {
        let home = format!(r"{PF}\Aurora");
        let program = format!(r"{tool}\quill.exe");
        for used in [true, false] {
            let mut pc = Pc::default().app("Aurora", &home).file(&program);
            if used {
                pc.remembered = vec![program.clone()];
            }
            let mut r = record_app(&pc, &config(), &find(&pc, "Aurora"));
            let why = Evidence::new(
                EvidenceKind::CreatedDuringInstall,
                "Created by the installer",
            );
            r.add(RecordItem {
                target: Target::Folder { path: tool.into() },
                evidence: vec![why],
                doubted: false,
                used_by: vec![],
                contents: None,
            });
            r.programs.push(program.clone());
            pc.remove_entry("Aurora");
            pc.remove_dir(&home);
            let all = leftovers(&pc, &config(), &gone(r));
            let is = |f: &&Finding| matches!(&f.target, Target::Folder { path } if path == tool);
            let f = all.iter().find(is).unwrap();
            assert_eq!(f.protected.is_some(), used, "{f:#?}");
            assert!(used || f.class == EvidenceClass::Weak, "{f:#?}");
        }
    }
}

/// An app of its maker, whose name begins like the maker's, says less than another that has
/// something in the maker's folder.
#[test]
fn the_makers_folder_stays_while_another_app_of_the_maker_is_there() {
    let roaming = r"C:\Users\Ann\AppData\Roaming\Harbor";
    for more in [&["Harbor"][..], &["Harbor Mail Pro", "Quill Chat"]] {
        let mut pc = Pc::default().file(&format!(r"{roaming}\Harbor Mail\mail.db"));
        for name in ["Harbor Mail"].iter().chain(more) {
            pc = pc.app(name, &format!(r"{PF}\{name}"));
        }
        pc.uninstall
            .iter_mut()
            .for_each(|e| e.publisher = "Harbor".into());
        if more.len() > 1 {
            pc = pc
                .file(&format!(r"{roaming}\Quill Chat\chat.db"))
                .file(r"C:\Users\Ann\AppData\Local\Harbor Mail Pro\a.db");
        }
        let r = gone(record_app(&pc, &config(), &find(&pc, "Harbor Mail")));
        pc.remove_entry("Harbor Mail");
        pc.remove_dir(&format!(r"{PF}\Harbor Mail"));
        for f in leftovers(&pc, &config(), &r) {
            let is_all = f.target.display().eq_ignore_ascii_case(roaming);
            assert!(!is_all || f.protected.is_some(), "{more:?}: {f:#?}");
        }
    }
}

/// Only Windows' own folder of that name is one where each app has its own.
#[test]
fn a_folder_called_packages_is_like_any_other() {
    for up in [r"C:\Program Files\Packages", r"D:\Tools"] {
        let home = format!(r"{up}\Zephyrnote");
        let inner = format!(r"{home}\Orbit");
        let mut pc = Pc::default()
            .app("Zephyrnote", &home)
            .app("Orbit", &inner)
            .file(&format!(r"{inner}\orbit.exe"));
        let r = gone(record_app(&pc, &config(), &find(&pc, "Zephyrnote")));
        pc.remove_entry("Zephyrnote");
        let all = leftovers(&pc, &config(), &r);
        let f = all.iter().find(|f| f.target.display() == home);
        assert!(f.is_none_or(|f| f.protected.is_some()), "{f:#?}");
    }
}

/// Any program can give a service of its own such a name.
#[test]
fn a_name_in_a_reason_shows_what_it_is() {
    let dir = r"C:\Users\Ann\AppData\Roaming\Orbitcast";
    let mut pc = orbitcast()
        .file(&format!(r"{dir}\a.txt"))
        .file(&format!(r"{dir}\svc.exe"));
    pc.services.push(ServiceEntry {
        name: "x".into(),
        display_name: "\u{202e}Zephyr\n  f-0001 Safe to remove".into(),
        image_path: format!(r"{dir}\svc.exe"),
        ..Default::default()
    });
    let r = gone(record_app(&pc, &config(), &find(&pc, "Orbitcast Recorder")));
    pc.remove_entry("Orbitcast Recorder");
    let all = leftovers(&pc, &config(), &r);
    let reasons: Vec<_> = all.iter().filter_map(|f| f.protected.as_ref()).collect();
    assert!(reasons.iter().any(|r| r.contains("Zephyr")), "{all:#?}");
    assert!(reasons.iter().all(|r| !r.contains(['\n', '\u{202e}'])));
}

/// What another program in the app's own folder is, and whether its folder stays then.
#[test]
fn another_program_in_the_apps_folder_keeps_it() {
    let dir = format!(r"{PF}\Orbitcast");
    let start = r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Tide.lnk";
    let after = |exe: &str, maker: &str, listed: Option<&str>| {
        let tide = format!(r"{dir}\Tide\{exe}");
        let mut pc = orbitcast().file(&tide).file(start);
        pc.makers.insert(tide.to_lowercase(), maker.into());
        pc.shortcuts.push(ShortcutEntry {
            path: start.into(),
            place: ShortcutPlace::StartMenu,
            target: tide.clone(),
            msi_product: None,
            given: Vec::new(),
            folder: String::new(),
        });
        if let Some(by) = listed {
            let elsewhere =
                r"C:\Program Files\InstallShield Installation Information\{A}\setup.exe";
            pc = pc.file(elsewhere);
            pc.uninstall.push(UninstallEntry {
                publisher: by.into(),
                uninstall_string: format!("\"{elsewhere}\" -runfromtemp"),
                windows_installer: false,
                ..placed("Tide", "{A}")
            });
        }
        let r = gone(record_app(&pc, &config(), &find(&pc, "Orbitcast Recorder")));
        pc.remove_entry("Orbitcast Recorder");
        pc.files.retain(|f| !under(f, &dir) || *f == tide);
        let mut all = leftovers(&pc, &config(), &r);
        all.retain(|f| [&*dir, start].contains(&&*f.target.display()));
        assert_eq!(all.len(), 2, "{all:#?}");
        all
    };
    let own = "Pinecone Studio";
    for exe in ["tide.exe", "launcher.exe", "main.exe", "TideUpdater.exe"] {
        for f in after(exe, "Tidemark", None) {
            assert!(!f.would_preselect, "{exe}: {f:#?}");
        }
        for maker in ["Tidemark", own] {
            for f in after(exe, maker, Some(maker)) {
                assert!(f.protected.is_some(), "{exe} by {maker}: {f:#?}");
            }
        }
    }
    // Its name only begins with the same letters.
    let all = after("orbitcaster.exe", "Tidemark", None);
    assert!(all.iter().all(|f| !f.would_preselect), "{all:#?}");
    // The app's own.
    let all = after("launcher.exe", own, None);
    assert!(all.iter().any(|f| f.would_preselect), "{all:#?}");
}

/// The folder that a program is in says nothing about one that is called `launcher.exe`.
#[test]
fn a_program_of_someone_else_with_a_name_that_says_nothing() {
    let dir = format!(r"{PF}\Orbitcast");
    let ticked = |exe: &str, maker: &str| {
        let tool = format!(r"{dir}\{exe}");
        let mut pc = orbitcast().file(&tool);
        pc.makers.insert(tool.to_lowercase(), maker.into());
        pc.remembered.push(tool.clone());
        let r = gone(record_app(&pc, &config(), &find(&pc, "Orbitcast Recorder")));
        pc.remove_entry("Orbitcast Recorder");
        pc.files.retain(|f| !under(f, &dir) || *f == tool);
        let mut all = leftovers(&pc, &config(), &r).into_iter();
        let home = all.find(|f| f.target.display() == dir).unwrap();
        home.would_preselect
    };
    for exe in ["launcher.exe", "start.exe", "update.exe", r"bin\host.exe"] {
        assert!(!ticked(exe, "Tidemark"), "{exe}");
        assert!(ticked(exe, "Pinecone Studio"), "{exe}");
    }
    assert!(!ticked("launcher.exe", ""), "nobody says whose it is");
    assert!(ticked("update.exe", ""));
}

/// Setups join a folder and a name, and Windows takes two of the marks for one.
#[test]
fn a_place_that_is_written_with_two_marks_is_the_same_place() {
    let dir = format!(r"{PF}\Orbitcast");
    for (place, icon) in [
        (r"C:\Program Files\\Orbitcast\Chart", ""),
        ("", r"C:\Program Files\\Orbitcast\Chart\chart7.exe"),
    ] {
        let mut pc = orbitcast().file(&format!(r"{dir}\Chart\chart7.exe"));
        pc = pc.file(r"C:\Program Files\\Orbitcast\Chart\chart7.exe");
        pc.uninstall.push(UninstallEntry {
            install_location: place.into(),
            display_icon: icon.into(),
            ..placed("Pinecone Tables", MSI)
        });
        let r = gone(record_app(&pc, &config(), &find(&pc, "Orbitcast Recorder")));
        pc.remove_entry("Orbitcast Recorder");
        pc.files.retain(|f| !under(f, &dir) || f.contains("Chart"));
        let all = leftovers(&pc, &config(), &r);
        let home = all.iter().find(|f| f.target.display() == dir).unwrap();
        assert!(home.protected.is_some(), "{place}{icon}: {home:#?}");
    }
}

/// An app that keeps its uninstaller elsewhere and says nowhere where it is, in one folder
/// with another of its maker.
#[test]
fn two_apps_of_one_maker_in_one_folder() {
    let dir = format!(r"{PF}\Pinecone Suite");
    let setups = r"C:\Program Files\InstallShield Installation Information\{A}\setup.exe";
    let run = |uninstall: &str, started: bool| {
        let chart = format!(r"{dir}\chart7.exe");
        let mut pc = Pc::default()
            .app("Orbit Desk", &dir)
            .file(&chart)
            .file(setups);
        pc.makers
            .insert(chart.to_lowercase(), "Pinecone Studio".into());
        pc.uninstall.push(UninstallEntry {
            publisher: "Pinecone Studio".into(),
            uninstall_string: uninstall.into(),
            windows_installer: false,
            ..placed("Pinecone Chart", "{A}")
        });
        if started {
            pc.services.push(ServiceEntry {
                name: "PCChart".into(),
                display_name: "Pinecone Chart Service".into(),
                image_path: format!(r#""{chart}""#),
                ..Default::default()
            });
        }
        let r = gone(record_app(&pc, &config(), &find(&pc, "Orbit Desk")));
        pc.remove_entry("Orbit Desk");
        pc.files.retain(|f| !under(f, &dir) || *f == chart);
        leftovers(&pc, &config(), &r)
    };
    let elsewhere = format!(r#""{setups}" -removeonly"#);
    let home = |all: &[Finding]| {
        let mut all = all.iter();
        all.find(|f| f.target.display() == dir).unwrap().clone()
    };
    // What starts it has its name.
    let all = run(&elsewhere, true);
    assert_eq!(all.len(), 2, "{all:#?}");
    assert!(all.iter().all(|f| f.protected.is_some()), "{all:#?}");
    // Nothing tells whose it is.
    let all = run(&elsewhere, false);
    assert!(!home(&all).would_preselect, "{all:#?}");
    // Its uninstaller is told where it is.
    let told = format!(r#"C:\Windows\IsUninst.exe -f"{dir}\chart7.exe""#);
    let all = run(&told, false);
    assert!(home(&all).protected.is_some(), "{all:#?}");
}

/// Any program can say that an app is in one of Windows' folders.
#[test]
fn a_folder_of_windows_is_no_apps_own() {
    for dir in [
        r"C:\Users\Ann\AppData\Roaming\Microsoft\Protect",
        r"C:\ProgramData\Microsoft\Crypto",
        r"C:\Program Files\WindowsApps\Zephyr",
    ] {
        let name = dir.rsplit('\\').next().unwrap();
        let mut pc = Pc::default().app(name, dir).file(&format!(r"{dir}\a.dll"));
        let r = gone(record_app(&pc, &config(), &find(&pc, name)));
        pc.remove_entry(name);
        for f in leftovers(&pc, &config(), &r) {
            assert!(f.protected.is_some(), "{f:#?}");
        }
    }
}

/// Such a program can be without the name of a maker, and nothing may run or start it now.
#[test]
fn an_installed_app_in_a_folder_of_another() {
    let dir = format!(r"{PF}\Orbitcast");
    let exe = format!(r"{dir}\Pinecone Tables\tables7.exe");
    for (how, folder) in [
        ("service", "Pinecone Tables"),
        ("service", "t"),
        ("nothing", "Pinecone Tables"),
    ] {
        let exe = exe.replace(r"\Pinecone Tables\", &format!(r"\{folder}\"));
        let setup = r"C:\ProgramData\Quillmark\setup.exe";
        let mut pc = orbitcast().file(&exe).file(setup);
        pc.uninstall.push(UninstallEntry {
            uninstall_string: format!("{setup} /remove"),
            windows_installer: false,
            ..placed("Pinecone Tables", "Tables")
        });
        if how == "service" {
            pc.services.push(ServiceEntry {
                name: "PTables".into(),
                display_name: "Pinecone Tables Service".into(),
                image_path: format!("\"{exe}\" -k"),
                ..Default::default()
            });
        }
        let r = gone(record_app(&pc, &config(), &find(&pc, "Orbitcast Recorder")));
        pc.remove_entry("Orbitcast Recorder");
        pc.files.retain(|f| !under(f, &dir) || *f == exe);
        let all = leftovers(&pc, &config(), &r);
        for f in all.iter().filter(|f| {
            f.target.display() == dir
                || matches!(&f.target, Target::Service { name } if name == "PTables")
        }) {
            assert!(f.protected.is_some(), "{how}, {folder}: {f:#?}");
        }
        assert!(all.iter().any(|f| f.target.display() == dir));
    }
}

/// The person puts a copy that needs no setup where the app was.
#[test]
fn the_app_is_back_without_a_line() {
    let dir = format!(r"{PF}\Orbitcast");
    let exe = format!(r"{dir}\recorder.exe");
    for (later, ticked) in [(-60i64, true), (30, true), (24 * 60, false)] {
        let mut pc = orbitcast().file(&exe);
        let mut r = gone(record_app(&pc, &config(), &find(&pc, "Orbitcast Recorder")));
        r.recorded_at = "2026-12-20T10:00:00Z".into();
        pc.remove_entry("Orbitcast Recorder");
        pc.files.retain(|f| !under(f, &dir) || *f == exe);
        let at = residue_core::time::seconds(&r.recorded_at).unwrap() + later * 60;
        pc.made.insert(exe.to_lowercase(), at as u64 * 1000);
        let all = leftovers(&pc, &config(), &r);
        let home = all.iter().find(|f| f.target.display() == dir).unwrap();
        assert_eq!(home.would_preselect, ticked, "{later}: {home:#?}");
    }
}

/// Any program of the person can write a record, and every scan reads it.
#[test]
fn a_record_with_thousands_of_folders_is_read_quickly() {
    let mut pc = Pc::default();
    let app = AppIdentity {
        id: "HKLM:64:Big".into(),
        name: "Quillmark Board".into(),
        publisher: "Quillmark".into(),
        version: "1".into(),
        source: AppSource::Classic,
        all_users: true,
    };
    let at = "2026-12-20T00:00:00Z".into();
    let mut r = AppRecord::new(app, RecordOrigin::InstallRecording, at);
    for i in 0..1_500 {
        let path = format!(r"{PF}\Many{i}\x");
        pc = pc.file(&format!(r"{path}\a.dat"));
        let why = Evidence::new(EvidenceKind::CreatedDuringInstall, "x");
        r.items.push(RecordItem {
            target: Target::Folder { path },
            evidence: vec![why],
            doubted: false,
            used_by: vec![],
            contents: None,
        });
        r.programs
            .push(format!(r"{PF}\Many{i}\quillmark board.exe"));
    }
    let start = std::time::Instant::now();
    leftovers(&pc, &config(), &gone(r));
    let took = start.elapsed();
    assert!(took.as_secs() < 20, "{took:?}");
}
