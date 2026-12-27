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
    run: Vec<RunValue>,
    services: Vec<ServiceEntry>,
    shortcuts: Vec<ShortcutEntry>,
    tasks: Vec<TaskEntry>,
    file_types: Vec<ProgIdEntry>,
    store: Vec<StorePackage>,
    keys: Vec<(String, Vec<String>)>,
    running: Vec<String>,
    msi_files: Vec<String>,
    /// Folders with nothing in them.
    empty: Vec<String>,
    /// Programs that were started before.
    remembered: Vec<String>,
    machine_keys: Vec<String>,
    /// When something in every folder was last written.
    written_at: Option<String>,
    /// Programs that have a file open, everywhere.
    open: Vec<String>,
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
            complete: true,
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
        Ok(vec![MSI.into()])
    }
    fn msi_product_files(&self, _: &str) -> Vec<String> {
        self.msi_files.clone()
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
        path: r"\Orbitcast\Update".into(),
        programs: vec![format!(r"{dir}\up.exe")],
        other_actions: 0,
    });
    pc.shortcuts.push(ShortcutEntry {
        path: r"C:\Start\Orbitcast.lnk".into(),
        place: ShortcutPlace::StartMenu,
        target: format!(r"{dir}\OrbitcastRecorder.exe"),
        msi_product: None,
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
    pc.msi_files = pc.files.clone();
    pc.msi_files.push(r"C:\Windows\System32\q.dll".into());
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
    pc.msi_files = vec![format!(r"{drv}\padlink.exe")];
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
        path: r"\Pad\Check".into(),
        programs: vec![format!(r"{drv}\padlink.exe")],
        other_actions: 0,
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
        path: r"\Pinecone\Up".into(),
        programs: vec![format!(r"{shared}\up.exe")],
        other_actions: 0,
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
