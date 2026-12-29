//! Two made-up apps with neighbours and names that invite a wrong claim. They come from a
//! comparison with other uninstallers, several of which took something here that belongs
//! to a person or to an app that is still installed. A trap that is offered fails the
//! build.

mod common;

use common::pc::*;
use common::*;
use residue_core::system::*;
use residue_core::*;
use residue_scan::scan_with_history;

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
        mine: true,
        path: r"\Orbit".into(),
        programs: vec![format!(r"{other}\launcher.exe")],
        other_actions: 0,
        theirs: false,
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

const COMMON: &str = r"C:\Program Files\Common Files";

/// "Zephyrnote" with a folder in each place that many apps share.
fn in_shared_places() -> Pc {
    let mut pc = Pc::new();
    let common = ("CommonProgramFiles".to_string(), COMMON.to_string());
    pc.f.env_list.push(common);
    pc.installed("Zephyrnote", "Quillmark Labs", "zephyrnote.exe");
    for path in [
        format!(r"{COMMON}\Zephyrnote"),
        format!(r"{COMMON}\Quillmark Labs"),
        format!(r"{COMMON}\Quillmark Labs\Zephyrnote"),
        format!(r"{LOCAL}\Temp\Zephyrnote"),
        r"C:\Users\Ann\.zephyrnote".to_string(),
    ] {
        pc.folder(&path);
    }
    for trap in [
        format!(r"{COMMON}\Quillmark Labs\Shared"),
        format!(r"{COMMON}\Zephyrnote Reader"),
        format!(r"{LOCAL}\Temp\Zephyrnote Reader"),
        r"C:\Users\Ann\.zephyrnote-reader".to_string(),
        r"C:\Users\Ann\Zephyrnote".to_string(),
        r"C:\Users\Ann\.ssh".to_string(),
    ] {
        pc.folder(&trap).trap(&trap);
    }
    pc
}

#[test]
fn folders_in_places_that_many_apps_share() {
    let mut pc = in_shared_places();
    let [(offered, all), _] = after(&mut pc, "Zephyrnote", "zephyrnote.exe");
    let likely = |t: &str| (t.to_string(), false, EvidenceClass::Strong);
    for t in [
        format!(r"{COMMON}\Zephyrnote"),
        format!(r"{COMMON}\Quillmark Labs\Zephyrnote"),
        format!(r"{LOCAL}\Temp\Zephyrnote"),
        r"C:\Users\Ann\.zephyrnote".to_string(),
    ] {
        assert!(offered.contains(&likely(&t)), "{t}: {all:#?}");
    }
}

#[test]
fn common_files_can_be_used_by_others() {
    let ours = format!(r"{COMMON}\Zephyrnote");
    // Another app of the maker is here, so it may use it.
    let mut pc = in_shared_places();
    pc.installed("Quillmark Sync", "Quillmark Labs", "qsync.exe");
    let [(_, all), _] = after(&mut pc, "Zephyrnote", "zephyrnote.exe");
    let f = all.iter().find(|f| f.target.display() == ours).unwrap();
    assert_eq!(f.class, EvidenceClass::Weak, "{f:#?}");
    let says = |e: &Evidence| e.detail.starts_with("Quillmark Sync is installed too");
    assert!(f.evidence.iter().any(says), "{f:#?}");
    // Something is registered in it that other programs load.
    let dll = format!(r"{ours}\codec.dll");
    pc = in_shared_places();
    pc.program(&dll)
        .class(r"CLSID\{5B0D8C52-6C1E-4E1B-9B5F-3C7A2F1E9D02}", &dll)
        .trap(&ours);
    let [(_, all), _] = after(&mut pc, "Zephyrnote", "zephyrnote.exe");
    let f = all.iter().find(|f| f.target.display() == ours).unwrap();
    let why = "Used by a component that is registered in it";
    assert_eq!(f.protected.as_deref(), Some(why), "{f:#?}");
}

/// What a recording saw the setup make is still asked who uses it now.
#[test]
fn a_recording_tells_who_made_it_and_not_who_uses_it() {
    let folder = |path: &str| Target::Folder { path: path.into() };
    let story = |recorded: bool, maker: Option<&str>| {
        let mut pc = Pc::new();
        pc.installed("Orbit", "Fernhill", "orbit.exe")
            .installed("Tarnwick", "Tarnwick Works", "tarnwick.exe")
            .folder(&format!(r"{ROAMING}\Orbit"))
            .folder(&format!(r"{LOCAL}\Fernhill"))
            .folder(&format!(r"{LOCAL}\Fernhill\Orbit"))
            .folder(&format!(r"{LOCAL}\Tarnwick"))
            .trap(&format!(r"{LOCAL}\Tarnwick"))
            .folder(&format!(r"{LOCAL}\Tarnwick\plugins"))
            .folder(&format!(r"{LOCAL}\Tarnwick\plugins\Orbit"))
            .program(r"D:\Tools\Orbit\orbit.exe");
        pc.f.shortcuts.push(ShortcutEntry {
            path: r"C:\Users\Ann\Desktop\Orbit portable.lnk".into(),
            place: ShortcutPlace::Desktop,
            target: r"D:\Tools\Orbit\orbit.exe".into(),
            msi_product: None,
            given: Vec::new(),
            folder: String::new(),
        });
        if let Some(maker) = maker {
            let exe = r"d:\tools\orbit\orbit.exe".to_string();
            pc.f.makers.insert(exe, maker.into());
        }
        if recorded {
            pc.made = [
                format!(r"{ROAMING}\Orbit"),
                format!(r"{LOCAL}\Fernhill"),
                format!(r"{LOCAL}\Tarnwick\plugins\Orbit"),
            ]
            .map(|p| folder(&p))
            .to_vec();
        }
        let [(offered, _), (later, _)] = after(&mut pc, "Orbit", "orbit.exe");
        // What a later scan knows only from the recording is asked the same.
        for (what, _, class) in &later {
            let ours = what.contains("Fernhill") || what.ends_with(r"\Orbit");
            assert!(!ours || *class == EvidenceClass::Weak, "{later:#?}");
        }
        [
            format!(r"{ROAMING}\Orbit"),
            format!(r"{LOCAL}\Fernhill\Orbit"),
            format!(r"{LOCAL}\Fernhill"),
            format!(r"{LOCAL}\Tarnwick\plugins\Orbit"),
        ]
        .map(|t| offered.iter().find(|o| o.0 == t).map(|o| o.2))
    };
    let possible = Some(EvidenceClass::Weak);
    // A portable program with the same name that names no maker can be the same app.
    assert_eq!(story(false, None), [None, None, None, None]);
    // The maker's folder came with the setup, so it may be only the app's.
    assert_eq!(story(true, None), [None, None, possible, possible]);
    // The portable program is of the same maker, so it is the same app.
    let same = Some("Fernhill");
    assert_eq!(story(true, same), [None, None, None, possible]);
}

/// An app can be the first to make a folder that other tools use as well.
#[test]
fn a_recorded_folder_without_a_name_of_the_app_is_only_possible() {
    let mut pc = Pc::new();
    pc.installed("Zephyrnote Studio", "Quillmark Labs", "zephyrnote.exe");
    let named = [
        r"C:\Users\Ann\.zephyrnote-shared".to_string(),
        format!(r"{LOCAL}\Quillmark\Logs"),
        format!(r"{ROAMING}\Zephyrnote Studio"),
    ];
    let others = [
        r"C:\Users\Ann\.harborkeys".to_string(),
        format!(r"{LOCAL}\ShaderCache\5B0D8C52"),
        r"C:\Users\Ann\.studio".to_string(),
        // Came with the app, but is a tool that others have too.
        r"C:\Users\Ann\.loomcast".to_string(),
        format!(r"{LOCAL}\loomcast-0.4"),
    ];
    pc.program(r"C:\Program Files\Zephyrnote Studio\loomcast.exe");
    for path in named.iter().chain(&others) {
        pc.folder(path);
        pc.made.push(Target::Folder { path: path.clone() });
    }
    // Right after the uninstall, and in a later scan.
    for (found, _) in after(&mut pc, "Zephyrnote Studio", "zephyrnote.exe") {
        let class = |t: &String| found.iter().find(|o| o.0 == *t).map(|o| (o.1, o.2));
        for t in &others {
            let possible = Some((false, EvidenceClass::Weak));
            assert_eq!(class(t), possible, "{t}: {found:#?}");
        }
        for t in &named {
            let likely = Some((false, EvidenceClass::Strong));
            assert_eq!(class(t), likely, "{t}: {found:#?}");
        }
    }
}

/// An uninstaller copies itself to the folder for temporary files, with its maker's name in
/// it. That isn't a portable app of this maker. One that was started out of a zip file is.
#[test]
fn an_uninstaller_that_copied_itself_uses_nothing() {
    let up = format!(r"{ROAMING}\Quillmark Labs");
    let story = |program: &str, runs: bool| {
        let mut pc = Pc::new();
        pc.installed("Zephyrnote", "Quillmark Labs", "zephyrnote.exe")
            .folder(&up)
            .program(program);
        pc.f.makers
            .insert(program.to_lowercase(), "Quillmark Labs".into());
        match runs {
            true => pc.f.running.push(program.into()),
            false => pc.f.remembered.push(program.into()),
        }
        let [_, (later, _)] = after(&mut pc, "Zephyrnote", "zephyrnote.exe");
        has(&later, &up)
    };
    for runs in [true, false] {
        for copy in [r"~nsuA.tmp\Un_A.exe", r"~nsu.tmp\Au_.exe", r"_iu14D2N.tmp"] {
            assert!(story(&format!(r"{LOCAL}\Temp\{copy}"), runs), "{copy}");
        }
        for portable in [
            format!(r"{LOCAL}\Temp\Temp1_notes.zip\qnotes.exe"),
            r"D:\Tools\Un_A.exe".to_string(),
            r"D:\Tools\qnotes.exe".to_string(),
        ] {
            assert!(!story(&portable, runs), "{portable}");
        }
    }
}

/// Any program can write a line for the person alone, with the name of an app that is
/// installed for everyone.
#[test]
fn a_dead_line_of_the_person_says_nothing_about_an_app_for_everyone() {
    let mut pc = Pc::new();
    pc.installed("Zephyr", "Quillmark Labs", "zephyr.exe")
        .folder(&format!(r"{ROAMING}\Zephyr"))
        .folder(&format!(r"{SHARED}\Zephyr"))
        .settings("Zephyr");
    let mut config = config();
    config.history = scan_with_history(&pc.f, &config).1;
    let gone = r"C:\Users\Ann\AppData\Local\Programs\Zephyr";
    pc.f.uninstall.push(UninstallEntry {
        hive: Some(Hive::CurrentUser),
        view: Some(RegView::Native64),
        key: r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Zephyr".into(),
        key_name: "Zephyr".into(),
        display_name: "Zephyr".into(),
        install_location: gone.into(),
        uninstall_string: format!(r#""{gone}\uninstall.exe""#),
        ..Default::default()
    });
    let found = offered(&scan_with_history(&pc.f, &config).0.findings);
    let line = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Zephyr";
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, line);
}

/// `cmd /c` and the like can start several things, but what they name is in use.
#[test]
fn what_a_command_names_is_in_use_also_when_it_starts_something_else() {
    let offers = |command: &str| {
        let mut pc = Pc::new();
        let dir = format!(r"{ROAMING}\Zephyr");
        pc.folder(&dir).program(&format!(r"{dir}\sync.bat"));
        pc.f = std::mem::take(&mut pc.f).run("Nightly", command);
        let found = offered(&scan_with_history(&pc.f, &config()).0.findings);
        has(&found, &dir)
    };
    assert!(offers(r"C:\Windows\notes.exe"));
    let line = format!(r#"cmd.exe /c "{ROAMING}\Zephyr\sync.bat""#);
    assert!(!offers(&line));
}

/// Such a name isn't the real one, which holds something that isn't text.
#[test]
fn a_name_that_could_not_be_read_is_not_a_missing_file() {
    let f = Fake::new().run("Odd", "\"C:\\Tools\\od\u{fffd}d\\a.exe\"");
    assert!(scan_with_history(&f, &config()).0.findings.is_empty());
}

/// Plug-ins that were installed into the own folder of an app that stays, where others put
/// theirs too. The name above the folder is that app's, however much it is like the plug-ins'.
#[test]
fn the_plug_in_folder_of_an_installed_app_stays() {
    for (host, by, app, maker) in [
        ("Zephyr", "Northfold", "Zephyr Filters", "Northfold"),
        ("Zephyr", "Northfold", "Zephyr Filter Pack", "Quillmark"),
        (
            "Zephyr",
            "Northfold",
            "Quill Filters for Zephyr",
            "Quillmark",
        ),
        ("Zephyr", "Zephyr Labs", "Extra Filters", "Zephyr Labs"),
        ("Zephyr", "Zephyr Labs", "Zephyr 4.6 PlugIns", "Zephyr Labs"),
    ] {
        for (folder, stays) in [("Effects", true), (app, false)] {
            let mut pc = Pc::new();
            pc.installed(host, by, "zephyr.exe");
            let home = format!(r"{PF}\{host}\{folder}");
            let own = format!(r"{home}\unins000.exe");
            pc.folder(&home).program(&own);
            let mut line = UninstallEntry {
                hive: Some(Hive::LocalMachine),
                view: Some(RegView::Native64),
                key: r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Extra_is1".into(),
                key_name: "Extra_is1".into(),
                ..Default::default()
            };
            line.display_name = app.into();
            line.publisher = maker.into();
            line.install_location = home.clone();
            line.uninstall_string = format!("\"{own}\"");
            pc.f.uninstall.push(line);
            let conf = config();
            let all = residue_scan::apps::installed_apps(&pc.f, &conf).apps;
            let me = all.iter().find(|a| a.identity.name == app).unwrap();
            let mut rec = residue_scan::apps::record_app(&pc.f, &conf, me);
            pc.f.uninstall.retain(|e| e.display_name != app);
            pc.f.files.remove(&own.to_lowercase());
            residue_scan::apps::look_again(&pc.f, &conf, &mut rec);
            rec.state = residue_core::app::RecordState::Gone {
                without_uninstaller: false,
            };
            let found = residue_scan::review::leftovers(&pc.f, &conf, &rec);
            let is = |f: &&Finding| matches!(&f.target, Target::Folder { path } if *path == home);
            let f = found.iter().find(is).unwrap();
            assert!(!f.would_preselect, "{app} in {folder}: {f:#?}");
            assert!(!stays || f.protected.is_some(), "{app} in {folder}: {f:#?}");
        }
    }
}

/// An uninstaller leaves what the person made in the app's own folder.
#[test]
fn what_the_person_made_in_the_apps_folder_is_not_ticked() {
    let ticked = |folder: Option<&str>, file: Option<&str>| {
        let mut pc = Pc::new();
        pc.installed("Orbit", "Northfold", "orbit.exe");
        let home = format!(r"{PF}\Orbit");
        let some = FolderFacts {
            bytes: 900_000,
            files: 3,
            complete: true,
            ..Default::default()
        };
        pc.f.facts.insert(home.to_lowercase(), some.clone());
        let below = format!(r"{home}\{}", folder.unwrap_or("cfg"));
        pc.folder(&below);
        pc.f.facts.insert(below.to_lowercase(), some);
        if let Some(file) = file {
            pc.f.file_names
                .insert(below.to_lowercase(), vec![file.into()]);
        }
        let [(review, _), _] = after(&mut pc, "Orbit", "orbit.exe");
        review.iter().find(|x| x.0 == home).unwrap().1
    };
    assert!(ticked(None, None) && ticked(Some("logs"), Some("orbit.log")));
    for folder in ["save", "SaveGames", "memcards", "user", "plugins", "data"] {
        assert!(!ticked(Some(folder), None), "{folder}");
    }
    for file in [
        "world.zip",
        "notes.txt",
        "quicksave.ess",
        "model.stl",
        "id_rsa",
    ] {
        assert!(!ticked(None, Some(file)), "{file}");
    }
}
