//! Two made-up apps with neighbours and names that invite a wrong claim. They come from a
//! comparison with other uninstallers, several of which took something here that belongs
//! to a person or to an app that is still installed. A trap that is offered fails the
//! build.

mod common;

use common::*;
use residue_core::app::{RecordItem, RecordOrigin, RecordState};
use residue_core::history::OwnerHistory;
use residue_core::system::*;
use residue_core::*;
use residue_scan::{apps, review, scan_with_history};

const PF: &str = r"C:\Program Files";
const ROAMING: &str = r"C:\Users\Ann\AppData\Roaming";
const LOCAL: &str = r"C:\Users\Ann\AppData\Local";
const SHARED: &str = r"C:\ProgramData";

/// Builds a machine one thing at a time.
struct Pc {
    f: Fake,
    /// What must never be offered.
    traps: Vec<String>,
    /// What a recording of the app's setup saw it make.
    made: Vec<Target>,
}

impl Pc {
    fn new() -> Self {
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

    fn folder(&mut self, path: &str) -> &mut Self {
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

    fn program(&mut self, path: &str) -> &mut Self {
        let (dir, name) = path.rsplit_once('\\').unwrap();
        self.folder(dir);
        self.f.files.insert(path.to_lowercase(), PathState::Exists);
        let names = self.f.file_names.entry(dir.to_lowercase()).or_default();
        names.push(name.into());
        self
    }

    fn installed(&mut self, name: &str, maker: &str, exe: &str) -> &mut Self {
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

    fn settings(&mut self, key: &str) -> &mut Self {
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

    fn class(&mut self, key: &str, command: &str) -> &mut Self {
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

    fn trap(&mut self, shown: &str) -> &mut Self {
        self.traps.push(shown.into());
        self
    }

    /// Takes the app out the way its uninstaller does: the program and its line go.
    fn uninstall(&mut self, name: &str, exe: &str) {
        let dir = format!(r"{PF}\{name}").to_lowercase();
        self.f.uninstall.retain(|e| e.display_name != name);
        self.f.files.remove(&format!(r"{dir}\{}", exe));
        self.f.file_names.insert(dir, vec!["uninstall.exe".into()]);
    }
}

fn offered(all: &[Finding]) -> Vec<(String, bool, EvidenceClass)> {
    all.iter()
        .filter(|f| f.protected.is_none())
        .map(|f| (f.target.display(), f.would_preselect, f.class))
        .collect()
}

fn has(list: &[(String, bool, EvidenceClass)], what: &str) -> bool {
    list.iter().any(|(t, ..)| t == what)
}

/// What a review offers, short and in full.
type Offered = (Vec<(String, bool, EvidenceClass)>, Vec<Finding>);

/// Uninstalls `app` with Residue, and outside of it, and checks both reviews. Returns
/// what is offered: right after the uninstall, and in a later scan.
fn after(pc: &mut Pc, app: &str, exe: &str) -> [Offered; 2] {
    let mut config = config();
    let all = apps::installed_apps(&pc.f, &config);
    let me = all
        .apps
        .iter()
        .find(|a| a.identity.name == app)
        .expect("listed");
    let mut record = apps::record_app(&pc.f, &config, me);
    assert!(matches!(record.origin, RecordOrigin::BeforeUninstall));
    for target in &pc.made {
        let why = "Created by the installer on 2026-12-20";
        record.add(RecordItem {
            target: target.clone(),
            evidence: vec![Evidence::new(EvidenceKind::CreatedDuringInstall, why)],
            used_by: vec![],
            contents: None,
        });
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
        ..Default::default()
    };
    let (report, _) = scan_with_history(&pc.f, &config);
    [review, report.findings].map(|found| {
        let list = offered(&found);
        for t in &pc.traps {
            assert!(!has(&list, t), "{t} isn't {app}'s: {list:#?}");
        }
        (list, found)
    })
}

/// "Zephyrnote", next to an app with a shorter name, one with a longer name and one of
/// the same maker.
fn zephyrnote(with_reader: bool) -> Pc {
    let mut pc = Pc::new();
    let home = format!(r"{PF}\Zephyrnote");
    pc.installed("Zephyrnote", "Quillmark Labs", "zephyrnote.exe")
        .installed("Zephyr", "Northfold Software", "zephyr.exe")
        .installed("Quillmark Sync", "Quillmark Labs", "qsync.exe");
    for base in [ROAMING, LOCAL, SHARED] {
        pc.folder(&format!(r"{base}\Zephyrnote"));
    }
    pc.folder(&format!(r"{ROAMING}\Quillmark Labs"))
        .folder(&format!(r"{ROAMING}\Quillmark Labs\Zephyrnote"))
        .folder(&format!(r"{LOCAL}\zephyrnote-updater"));
    pc.settings("Zephyrnote")
        .settings(r"Quillmark Labs\Zephyrnote");
    let own = format!(r#""{home}\zephyrnote.exe" "%1""#);
    pc.class("Zephyrnote.Document", &own)
        .class(r"Directory\shell\Zephyrnote", &own)
        .class(
            r"CLSID\{5B0D8C52-6C1E-4E1B-9B5F-3C7A2F1E9D01}",
            &format!(r"{home}\preview.dll"),
        )
        // It plays discs, which doesn't make them Zephyrnote's.
        .class("DVD", &own)
        .trap(r"HKLM\SOFTWARE\Classes\DVD");

    if with_reader {
        let (app, exe) = ("Zephyrnote Reader", "zephyrnotereader.exe");
        pc.installed(app, "Quillmark Labs", exe);
        for up in [ROAMING, SHARED, &format!(r"{ROAMING}\Quillmark Labs"), PF] {
            let t = format!(r"{up}\{app}");
            pc.folder(&t).trap(&t);
        }
        for k in [app, r"Quillmark Labs\Zephyrnote Reader"] {
            pc.settings(k).trap(&format!(r"HKCU\Software\{k}"));
        }
        // It can open Zephyrnote's files, but that doesn't make them Zephyrnote's.
        for k in ["ZephyrnoteReader.Document", r"*\shell\Zephyrnote Reader"] {
            pc.class(k, &format!(r"{PF}\{app}\{exe}"))
                .trap(&format!(r"HKLM\SOFTWARE\Classes\{k}"));
        }
    }
    for t in [
        format!(r"{ROAMING}\Quillmark Labs\Sync"),
        format!(r"{SHARED}\Quillmark Labs"),
        format!(r"{SHARED}\Quillmark Labs\Shared"),
        format!(r"{ROAMING}\Zephyr"),
        format!(r"{PF}\Zephyr"),
        format!(r"{PF}\Quillmark Sync"),
    ] {
        pc.folder(&t).trap(&t);
    }
    for k in ["Zephyr", r"Quillmark Labs\Sync"] {
        pc.settings(k).trap(&format!(r"HKCU\Software\{k}"));
    }
    pc.trap(&format!(r"{ROAMING}\Quillmark Labs"))
        .trap(r"HKCU\Software\Quillmark Labs");
    // Nothing says whose this is: its program is missing, and no removed app is known to
    // have been there.
    pc.class("Mystery.Document", r"D:\Gone\zephyrnote.exe")
        .trap(r"HKLM\SOFTWARE\Classes\Mystery.Document");
    pc
}

#[test]
fn a_shorter_and_a_longer_name_next_to_it() {
    // With both neighbours, the one with the longer name may use a folder with the shorter
    // part of its name too: same maker, and an app can keep its data in two places. So the
    // person decides, and is told why.
    let mut pc = zephyrnote(true);
    let [(review, all), (scan, _)] = after(&mut pc, "Zephyrnote", "zephyrnote.exe");
    for folder in [
        format!(r"{ROAMING}\Zephyrnote"),
        format!(r"{ROAMING}\Quillmark Labs\Zephyrnote"),
        format!(r"{LOCAL}\zephyrnote-updater"),
    ] {
        let f = all.iter().find(|f| f.target.display() == folder).unwrap();
        assert_eq!((&f.protected, f.class), (&None, EvidenceClass::Weak));
        let mut why = f.evidence.iter();
        assert!(why.any(|e| e.detail
            == "Zephyrnote Reader is installed too. It has a similar name and the same maker, \
                so it may use this as well"));
        assert!(!has(&scan, &folder));
    }
    // But not for the folder that Zephyrnote was installed in, by its own entry: the
    // others are known to be elsewhere. It doesn't start selected.
    let home = format!(r"{PF}\Zephyrnote");
    let own = review.iter().find(|(t, ..)| *t == home);
    assert!(matches!(own, Some((_, false, EvidenceClass::Strong))));
    assert!(!has(&scan, &home));
}

/// The folder an app was installed in stays when it isn't sure that nothing else uses it.
#[test]
fn an_install_folder_that_may_be_shared() {
    let home = format!(r"{PF}\Zephyrnote");
    let review = |change: &dyn Fn(&mut Pc)| {
        let mut pc = zephyrnote(true);
        change(&mut pc);
        let [(review, _), _] = after(&mut pc, "Zephyrnote", "zephyrnote.exe");
        has(&review, &home)
    };
    assert!(review(&|_| ()));
    // Where the other app is isn't known.
    assert!(!review(&|pc| {
        let mut all = pc.f.uninstall.iter_mut();
        let e = all.find(|e| e.display_name == "Zephyrnote Reader").unwrap();
        e.install_location.clear();
        e.uninstall_string.clear();
        e.display_icon.clear();
    }));
    // It is installed inside.
    assert!(!review(&|pc| {
        let inside = format!(r"{PF}\Zephyrnote\reader");
        pc.folder(&inside);
        let mut all = pc.f.uninstall.iter_mut();
        let e = all.find(|e| e.display_name == "Zephyrnote Reader").unwrap();
        e.install_location = inside;
    }));
}

/// Its line in Installed apps is still there, though its uninstaller and folder are gone.
/// That says enough about whose the folder is, also without an earlier scan.
#[test]
fn an_app_of_which_only_the_line_is_left() {
    let mut pc = Pc::new();
    pc.installed("Zephyr", "Northfold Software", "zephyr.exe")
        .folder(&format!(r"{LOCAL}\Zephyrnote"));
    pc.f.uninstall.push(UninstallEntry {
        hive: Some(Hive::CurrentUser),
        view: Some(RegView::Native64),
        key: r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Zephyrnote".into(),
        key_name: "Zephyrnote".into(),
        display_name: "Zephyrnote".into(),
        install_location: format!(r"{PF}\Zephyrnote"),
        uninstall_string: format!(r"{PF}\Zephyrnote\uninstall.exe"),
        ..Default::default()
    });
    let (report, _) = scan_with_history(&pc.f, &config());
    let folder = format!(r"{LOCAL}\Zephyrnote");
    assert!(has(&offered(&report.findings), &folder));
}

/// "Zephyr", whose name is the beginning of many others: its own things are found, those
/// with a longer name are at most possible, and while it is installed nothing that may be
/// its own is offered.
#[test]
fn the_app_with_the_short_name() {
    let mut pc = Pc::new();
    pc.installed("Zephyr", "Northfold Software", "zephyr.exe")
        .installed("Zephyrnote", "Quillmark Labs", "zephyrnote.exe")
        .installed("Zephyr Suite", "Kestrel Works", "zsuite.exe");
    let own = [
        format!(r"{ROAMING}\Zephyr"),
        format!(r"{LOCAL}\zephyr-updater"),
    ];
    let maybe = [
        format!(r"{ROAMING}\Zephyr Backups"),
        format!(r"{SHARED}\ZephyrDB"),
    ];
    let glued = [
        format!(r"{LOCAL}\Zephyrdata"),
        format!(r"{LOCAL}\Zephyrs"),
        format!(r"{ROAMING}\Zephyrconfig"),
        format!(r"{SHARED}\zephyrconfig"),
    ];
    for f in own.iter().chain(&maybe).chain(&glued) {
        pc.folder(f);
    }
    pc.settings("Zephyrprefs");
    for t in [
        format!(r"{PF}\Zephyrnote"),
        format!(r"{PF}\Zephyr Suite"),
        format!(r"{ROAMING}\Zephyrnote"),
        format!(r"{ROAMING}\Zephyr Suite"),
    ] {
        pc.folder(&t).trap(&t);
    }

    let (report, _) = scan_with_history(&pc.f, &config());
    let while_here = offered(&report.findings);
    assert!(while_here.is_empty(), "{while_here:#?}");

    // The longer name still holds what only the name tells.
    pc.f.uninstall.retain(|e| e.display_name != "Zephyr Suite");
    pc.traps.retain(|t| !t.contains("Suite"));
    let [(review, _), (scan, all)] = after(&mut pc, "Zephyr", "zephyr.exe");
    let class = |list: &[(String, bool, EvidenceClass)], t: &str| {
        let f = list.iter().find(|(x, ..)| x == t);
        f.map(|(_, picked, class)| (*picked, *class))
    };
    for t in &own {
        for list in [&review, &scan] {
            let found = class(list, t);
            assert_eq!(found, Some((false, EvidenceClass::Strong)), "{t}");
        }
    }
    for t in &maybe {
        for list in [&review, &scan] {
            let found = class(list, t);
            assert_eq!(found, Some((false, EvidenceClass::Weak)), "{t}: {list:#?}");
        }
        let f = all.iter().find(|f| f.target.display() == *t).unwrap();
        assert_ne!(f.app_guess, "Zephyr");
    }
    for t in &glued {
        assert!(!has(&review, t), "{t}");
        assert!(class(&scan, t).is_none_or(|(_, c)| c == EvidenceClass::Weak));
    }
}

#[test]
fn a_shorter_name_holds_nothing_and_is_told() {
    let mut pc = zephyrnote(false);
    let [(review, found), (scan, later)] = after(&mut pc, "Zephyrnote", "zephyrnote.exe");
    let folders = [
        format!(r"{PF}\Zephyrnote"),
        format!(r"{ROAMING}\Zephyrnote"),
        format!(r"{LOCAL}\Zephyrnote"),
        format!(r"{SHARED}\Zephyrnote"),
    ];
    for f in &folders {
        assert!(has(&review, f), "{f}: {review:#?}");
        assert!(has(&scan, f), "{f}: {scan:#?}");
    }
    for more in [
        format!(r"{LOCAL}\zephyrnote-updater"),
        format!(r"{ROAMING}\Quillmark Labs\Zephyrnote"),
        r"HKCU\Software\Zephyrnote".into(),
        r"HKCU\Software\Quillmark Labs\Zephyrnote".into(),
        r"HKLM\SOFTWARE\Classes\Zephyrnote.Document".into(),
        r"HKLM\SOFTWARE\Classes\Directory\shell\Zephyrnote".into(),
        r"HKLM\SOFTWARE\Classes\CLSID\{5B0D8C52-6C1E-4E1B-9B5F-3C7A2F1E9D01}".into(),
    ] {
        assert!(has(&review, &more), "{more}: {review:#?}");
    }
    // The folder is known to be the removed app's, so what points into it is too.
    assert!(has(&scan, r"HKLM\SOFTWARE\Classes\Zephyrnote.Document"));
    // Everything that went by its name says which app has a similar one, and nothing of
    // it starts selected.
    for (list, all) in [(&review, &found), (&scan, &later)] {
        for f in &folders {
            assert!(!list.iter().any(|(t, picked, _)| t == f && *picked), "{f}");
            let of = all.iter().find(|x| x.target.display() == *f).unwrap();
            let told = of
                .evidence
                .iter()
                .find(|e| e.kind == EvidenceKind::SimilarName);
            assert_eq!(
                told.map(|e| e.detail.as_str()),
                Some("Zephyr is installed, which has a similar name"),
                "{f}"
            );
        }
        let classes = list.iter().filter(|(t, ..)| t.contains(r"\Classes\"));
        for (t, picked, class) in classes {
            assert!(!picked && *class == EvidenceClass::Strong, "{t}");
        }
    }
}

/// "Orbit", a common word, whose program is called launcher.exe like that of another app.
#[test]
fn a_name_that_many_things_have() {
    let mut pc = Pc::new();
    let (home, other) = (format!(r"{PF}\Orbit"), format!(r"{PF}\Tarnwick"));
    pc.installed("Orbit", "Fernhill", "launcher.exe").installed(
        "Tarnwick",
        "Tarnwick Works",
        "launcher.exe",
    );
    pc.folder(&format!(r"{ROAMING}\Orbit"))
        .folder(&format!(r"{LOCAL}\Fernhill"))
        .folder(&format!(r"{LOCAL}\Fernhill\Orbit"))
        .settings("Orbit");
    for t in [
        // Personal folders and a portable program with that name.
        r"C:\Users\Ann\Documents\Orbit",
        r"C:\Users\Ann\Pictures\Orbit",
        r"C:\Users\Ann\Music\Orbit",
        r"C:\Users\Ann\Documents\Family",
        r"C:\Tools\Orbit",
        // Parts of the other app.
        r"C:\Users\Ann\AppData\Local\Tarnwick",
        r"C:\Users\Ann\AppData\Local\Tarnwick\themes\Orbit",
        r"C:\Program Files\Tarnwick",
        r"C:\Program Files\Tarnwick\plugins\Orbit",
    ] {
        pc.folder(t).trap(t);
    }
    pc.settings(r"Tarnwick\Orbit")
        .trap(r"HKCU\Software\Tarnwick")
        .trap(r"HKCU\Software\Tarnwick\Orbit");
    let id = r"CLSID\{0F4B7C21-93AD-4E53-8E0C-52C5D7A41B02}";
    pc.class(id, &format!(r"{other}\orbit.dll"))
        .class("Tarnwick.Orbit", &format!(r#""{other}\launcher.exe" "%1""#))
        .class(
            r"Directory\shell\Orbit",
            &format!(r#""{other}\launcher.exe" "%1""#),
        );
    for k in [id, "Tarnwick.Orbit", r"Directory\shell\Orbit"] {
        pc.trap(&format!(r"HKLM\SOFTWARE\Classes\{k}"));
    }
    pc.f.services.push(ServiceEntry {
        name: "OrbitSync".into(),
        display_name: "Orbit".into(),
        image_path: format!(r#""{other}\launcher.exe" /svc"#),
        service_dll: String::new(),
        is_driver: false,
    });
    pc.trap("Service OrbitSync");
    pc.f.tasks.push(TaskEntry {
        path: r"\Orbit".into(),
        programs: vec![format!(r"{other}\launcher.exe")],
        other_actions: 0,
    });
    pc.trap(r"Task \Orbit");
    pc.f.app_paths.push(AppPathEntry {
        hive: Hive::LocalMachine,
        view: RegView::Native64,
        key: r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\launcher.exe".into(),
        exe_name: "launcher.exe".into(),
        path: format!(r"{other}\launcher.exe"),
    });
    pc.trap(r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\launcher.exe");
    pc.f = std::mem::take(&mut pc.f).run("Orbit", &format!(r#""{home}\launcher.exe" /tray"#));

    // In a later scan, folders of apps that were never installed here say nothing about
    // Orbit, and may only be shown as what they are.
    pc.folder(&format!(r"{ROAMING}\OrbitDB"))
        .folder(&format!(r"{SHARED}\Orbit Networks"))
        .settings("Orbital Systems");
    let [(review, _), (scan, all)] = after(&mut pc, "Orbit", "launcher.exe");
    for t in [
        format!(r"{ROAMING}\OrbitDB"),
        format!(r"{SHARED}\Orbit Networks"),
        r"HKCU\Software\Orbital Systems".into(),
    ] {
        assert!(!has(&review, &t), "{t}: {review:#?}");
        let f = all.iter().find(|f| f.target.display() == t);
        assert!(f.is_none_or(|f| f.class == EvidenceClass::Weak && f.app_guess != "Orbit"));
    }
    // Another app's service has its name, so its folders stay. Its startup entry points
    // to the removed program, which is proof enough.
    let run = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run : Orbit";
    assert!(has(&scan, run), "{scan:#?}");
    assert!(!has(&scan, &format!(r"{ROAMING}\Orbit")));
}

/// The app is uninstalled, and a portable copy of it goes on using what it made. The
/// recording of its setup knows whose all of that was, and not who uses it now.
#[test]
fn a_portable_copy_of_the_app_is_still_used() {
    for recorded in [false, true] {
        let mut pc = Pc::new();
        let data = [
            format!(r"{ROAMING}\Quillmark Labs"),
            format!(r"{ROAMING}\Quillmark Labs\Zephyrnote"),
            format!(r"{ROAMING}\Zephyrnote"),
            format!(r"{LOCAL}\zephyrnote-updater"),
        ];
        pc.installed("Zephyrnote", "Quillmark Labs", "zephyrnote.exe")
            .settings("Zephyrnote")
            .settings(r"Quillmark Labs\Zephyrnote")
            .trap(r"HKCU\Software\Zephyrnote")
            .trap(r"HKCU\Software\Quillmark Labs")
            .trap(r"HKCU\Software\Quillmark Labs\Zephyrnote");
        for d in &data {
            pc.folder(d).trap(d);
        }
        let copy = r"C:\Portable\Notes\zephyrnote.exe";
        pc.program(copy).trap(r"C:\Portable\Notes");
        pc.f.remembered = vec![copy.into()];
        pc.f.makers
            .insert(copy.to_lowercase(), "Quillmark Labs".into());
        if recorded {
            pc.made = vec![
                Target::Folder {
                    path: data[0].clone(),
                },
                Target::RegKey {
                    hive: Hive::CurrentUser,
                    view: RegView::Native64,
                    key: r"Software\Quillmark Labs".into(),
                },
            ];
        }
        after(&mut pc, "Zephyrnote", "zephyrnote.exe");
    }
}

/// A recorded setup made the maker's folder and the app's in it. One line says it, and
/// moving that one takes both.
#[test]
fn a_folder_and_what_is_in_it_are_one_line() {
    let mut pc = Pc::new();
    let up = format!(r"{ROAMING}\Quillmark Labs");
    let app = format!(r"{up}\Zephyrnote");
    pc.installed("Zephyrnote", "Quillmark Labs", "zephyrnote.exe")
        .folder(&up)
        .folder(&app);
    pc.made = vec![Target::Folder { path: up.clone() }];
    let [(review, _), _] = after(&mut pc, "Zephyrnote", "zephyrnote.exe");
    assert!(has(&review, &up), "{review:#?}");
    assert!(!has(&review, &app));
}

/// How much another app's name says depends on whether that app can be what uses the folder.
#[test]
fn who_else_may_use_a_folder_with_the_name_of_the_app() {
    let folder = format!(r"{ROAMING}\Zephyrnote");
    let answer = |around: &dyn Fn(&mut Pc)| {
        let mut pc = Pc::new();
        pc.installed("Zephyrnote", "Quillmark Labs", "zephyrnote.exe")
            .folder(&folder);
        around(&mut pc);
        let [(_, review), _] = after(&mut pc, "Zephyrnote", "zephyrnote.exe");
        let f = review.iter().find(|f| f.target.display() == folder);
        let f = f.expect("shown");
        (f.protected.is_some(), f.class)
    };
    let (held, likely, possible) = (true, EvidenceClass::Strong, EvidenceClass::Weak);
    assert_eq!(answer(&|_| ()), (!held, likely));
    // Of another maker, and it keeps its data in a folder of its own.
    let other = |pc: &mut Pc| {
        pc.installed("Zephyrnote Player", "Northfold Software", "zplayer.exe");
    };
    assert_eq!(
        answer(&|pc| {
            other(pc);
            pc.folder(&format!(r"{LOCAL}\Zephyrnote Player"));
        }),
        (!held, likely)
    );
    // Where it keeps its data isn't known.
    assert_eq!(answer(&other), (!held, possible));
    // The same maker, and no folder of its own: this can be the one that it uses.
    let reader = |pc: &mut Pc| {
        pc.installed("Zephyrnote Reader", "Quillmark Labs", "zreader.exe");
    };
    assert_eq!(answer(&reader).0, held);
    assert_eq!(
        answer(&|pc| {
            reader(pc);
            pc.settings("Zephyrnote Reader");
        }),
        (!held, possible)
    );
    // It is installed inside, whatever it is called.
    assert_eq!(
        answer(&|pc| {
            other(pc);
            pc.f.uninstall.last_mut().unwrap().install_location = format!(r"{folder}\player");
        })
        .0,
        held
    );
    // A portable program with that name, which says nothing about its maker, or a maker.
    let portable = |maker: Option<&str>| {
        answer(&|pc| {
            let exe = r"C:\Portable\Notes\zephyrnote.exe";
            pc.program(exe);
            pc.f.remembered = vec![exe.into()];
            let named = maker.map(|m| (exe.to_lowercase(), m.to_string()));
            pc.f.makers.extend(named);
        })
    };
    assert_eq!(portable(None).0, held);
    assert_eq!(portable(Some("Quillmark Labs")).0, held);
    assert_eq!(portable(Some("Mossgate Tools")), (!held, possible));
}
