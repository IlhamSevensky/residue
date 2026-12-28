//! Apps that lie in each other's folders, and what an update leaves behind.

mod common;

use common::pc::*;
use common::*;
use residue_core::app::*;
use residue_core::system::*;
use residue_core::*;
use residue_scan::{apps, review, scan};

const MENU: &str = r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs";

fn line(key: &str, name: &str, maker: &str) -> UninstallEntry {
    UninstallEntry {
        hive: Some(Hive::LocalMachine),
        view: Some(RegView::Native64),
        key: format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{key}"),
        key_name: key.into(),
        display_name: name.into(),
        publisher: maker.into(),
        ..Default::default()
    }
}

/// What is ticked after `app` was removed, while `other` is still installed. It has its program
/// in the app's folder `home`, and only a shortcut says so.
fn ticked_beside(app: &str, other: (&str, &str), home: &str, program: &str) -> Vec<String> {
    let mut pc = Pc::new();
    let home = format!(r"D:\Apps\{home}");
    let theirs = format!(r"{home}\modules\{program}");
    pc.folder(&home).folder(&format!(r"{home}\modules"));
    pc.program(&format!(r"{home}\orbit.exe")).program(&theirs);
    pc.program(&format!(r"{home}\uninstall.exe"));
    let mut own = line("one", app, "Quill Labs");
    own.install_location = home.clone();
    own.uninstall_string = format!(r#""{home}\uninstall.exe""#);
    let mut two = line("two", other.0, other.1);
    let setup = r"C:\Program Files (x86)\InstallShield Installation Information\{A31F}\setup.exe";
    two.uninstall_string = format!(r#""{setup}" -x"#);
    pc.program(setup);
    pc.f.uninstall.extend([own, two]);
    let link = format!(r"{MENU}\{}.lnk", other.0);
    pc.f.files.insert(link.to_lowercase(), PathState::Exists);
    pc.f.shortcuts.push(ShortcutEntry {
        path: link,
        place: ShortcutPlace::StartMenu,
        target: theirs,
        msi_product: None,
        given: Vec::new(),
        folder: String::new(),
    });
    let c = config();
    let all = apps::installed_apps(&pc.f, &c).apps;
    let app = all.iter().find(|a| a.identity.id.ends_with("one"));
    let mut rec = apps::record_app(&pc.f, &c, app.unwrap());
    pc.f.uninstall.retain(|e| e.key_name != "one");
    for file in ["orbit.exe", "uninstall.exe"] {
        pc.f.files.remove(&format!(r"{home}\{file}").to_lowercase());
    }
    pc.f.file_names.remove(&home.to_lowercase());
    apps::look_again(&pc.f, &c, &mut rec);
    rec.state = RecordState::Gone {
        without_uninstaller: false,
    };
    let left = review::leftovers(&pc.f, &c, &rec).into_iter();
    left.filter(|f| f.would_preselect)
        .map(|f| f.target.display())
        .collect()
}

#[test]
fn an_add_on_in_the_apps_folder_is_an_app_of_its_own() {
    for app in ["Orbit", "Orbit 2", "Orbit (64-bit)"] {
        for program in ["chart.exe", "orbit64.exe"] {
            let ticked = ticked_beside(app, ("Orbit Chart", "Pinecone"), app, program);
            assert!(ticked.is_empty(), "{app} {program}: {ticked:?}");
        }
    }
}

/// "Orbit" and "Orbit 2" are the same name without the version.
#[test]
fn nothing_is_sure_next_to_an_app_of_the_same_name_that_is_anywhere() {
    for (app, other) in [("Orbit 2", "Orbit"), ("Orbit", "Orbit 2")] {
        for home in ["Quill Labs", "Orbit"] {
            let ticked = ticked_beside(app, (other, "Pinecone"), home, "orbit.exe");
            assert!(ticked.is_empty(), "{app} in {home}: {ticked:?}");
        }
    }
}

/// What the uninstaller of `app` left in its folder `home`, `files`, and whether that is ticked.
fn ticks_home(app: &str, home: &str, files: &[(&str, &str)], change: impl Fn(&mut Pc)) -> bool {
    let mut pc = Pc::new();
    pc.folder(&paths::parent(home).unwrap()).folder(home);
    for (file, maker) in files {
        let path = format!(r"{home}\{file}");
        pc.program(&path);
        if !maker.is_empty() {
            pc.f.makers.insert(path.to_lowercase(), (*maker).into());
        }
    }
    pc.program(&format!(r"{home}\unins000.exe"));
    let mut own = line("one", app, "Quill Labs");
    own.install_location = home.into();
    own.uninstall_string = format!(r#""{home}\unins000.exe""#);
    pc.f.uninstall.push(own);
    change(&mut pc);
    let c = config();
    let all = apps::installed_apps(&pc.f, &c).apps;
    let app = all.iter().find(|a| a.identity.id.ends_with("one"));
    let mut rec = apps::record_app(&pc.f, &c, app.unwrap());
    pc.f.uninstall.retain(|e| e.key_name != "one");
    let gone = format!(r"{home}\unins000.exe").to_lowercase();
    pc.f.files.remove(&gone);
    let left: Vec<String> = files.iter().map(|f| f.0.to_string()).collect();
    let facts = FolderFacts {
        bytes: 5 << 20,
        files: left.len() as u64,
        complete: true,
        ..Default::default()
    };
    pc.f.facts.insert(home.to_lowercase(), facts);
    pc.f.file_names.insert(home.to_lowercase(), left);
    apps::look_again(&pc.f, &c, &mut rec);
    rec.state = RecordState::Gone {
        without_uninstaller: false,
    };
    let left = review::leftovers(&pc.f, &c, &rec);
    left.iter().any(|f| f.would_preselect)
}

/// A program that was only unzipped has no line in Installed apps, and its add-ons do.
#[test]
fn an_add_on_does_not_take_the_program_with_it() {
    let home = r"C:\Program Files\Zephyr Note";
    let opened = |pc: &mut Pc| pc.f.remembered.push(format!(r"{home}\zephyrnote.exe"));
    let as_it_is = |_: &mut Pc| {};
    let speller = "Zephyr Note Speller";
    assert!(!ticks_home(
        speller,
        home,
        &[("zephyrnote.exe", "")],
        opened
    ));
    assert!(!ticks_home(
        speller,
        home,
        &[("zephyrnote.exe", "Zephyr Labs")],
        as_it_is
    ));
    // What it left of its own.
    let own = r"C:\Program Files\Zephyr Note Speller";
    assert!(ticks_home(
        speller,
        own,
        &[("speller.dll", "Quill Labs")],
        as_it_is
    ));
    assert!(ticks_home(
        speller,
        home,
        &[("speller.dll", "Quill Labs")],
        as_it_is
    ));
}

#[test]
fn a_folder_for_add_ons_of_many_makers_is_never_sure() {
    let as_it_is = |_: &mut Pc| {};
    let of = |folder: &str, maker: &str| {
        let home = format!(r"C:\Program Files\Quill Labs\{folder}");
        ticks_home("Grooveling", &home, &[("a.dll", maker)], as_it_is)
    };
    assert!(!of("VstPlugins", "") && !of("Add-ins", "Quill Labs"));
    assert!(!of("Shared", "Pinecone"));
    assert!(of("Shared", "Quill Labs") && of("Shared", "Microsoft Corporation"));
}

/// A folder can have the version in its name, as the app's line has.
#[test]
fn a_folder_with_the_whole_name_of_another_app_is_that_apps() {
    for name in ["Tarn Studio", "Tarn Studio 3.1", "Tarn Studio (x64)"] {
        for app in ["Zephyr", "Tarn"] {
            let home = format!(r"C:\Program Files\{app}");
            let ticked = ticks_home(app, &home, &[], |pc| {
                pc.folder(&format!(r"{home}\{name}"));
                pc.program(&format!(r"{home}\{name}\studio.exe"));
                let mut other = line("two", name, "Pinecone");
                other.uninstall_string = r"C:\Windows\un.exe -k".into();
                pc.program(r"C:\Windows\un.exe");
                pc.f.uninstall.push(other);
            });
            assert!(!ticked, "{name} in {app}");
        }
    }
}

/// Windows would start the one that can't be read, whatever its name ends with.
#[test]
fn a_program_that_cannot_be_read_is_not_missing() {
    let command = r"C:\Orbit\agent.bin --with helper.dll";
    let pc = Fake::new()
        .unreadable(r"C:\Orbit\agent.bin")
        .run("Agent", command);
    assert!(scan(&pc, &config()).findings.is_empty());
}

/// An update puts the program in a new folder, and may leave the line in Installed apps as it
/// was.
#[test]
fn a_line_that_names_an_older_versions_folder_is_not_sure() {
    for (name, home) in [
        ("Pinecone Reel", r"C:\Program Files\Pinecone\Reel"),
        ("Pinecone Reel", r"D:\Apps\Reel"),
        ("Reel", r"C:\Program Files\Pinecone\Reel"),
    ] {
        for (says_where, is_there) in [(true, true), (false, true), (true, false)] {
            let mut pc = Pc::new();
            let up = paths::parent(home).unwrap();
            pc.folder(&up);
            if is_there {
                pc.folder(home).folder(&format!(r"{home}\app-1.3"));
                pc.program(&format!(r"{home}\app-1.3\reel.exe"));
                pc.f.running = vec![format!(r"{home}\app-1.3\reel.exe")];
            }
            let mut e = line("Reel", name, "Pinecone");
            e.uninstall_string = format!(r#""{home}\app-1.2\uninstall.exe""#);
            if says_where {
                e.install_location = format!(r"{home}\app-1.2");
            }
            pc.f.uninstall.push(e);
            let all = scan(&pc.f, &config()).findings;
            let is_line = |f: &&Finding| f.target.display().contains("Uninstall");
            let class = all.iter().find(is_line).map(|f| f.class);
            let is_sure = class == Some(EvidenceClass::Proof);
            assert_eq!(is_sure, !is_there, "{name} in {home}: {class:?}");
        }
    }
}

/// What is ticked in the folder of "Orbit Desk" after it was removed, next to `other` of the
/// same maker, whose program is in it and which says nowhere where it is. `called` is the name
/// of what starts it.
fn ticked_with_a_sibling(other: &str, called: Option<&str>, ran: bool) -> Vec<String> {
    let mut pc = Pc::new();
    pc.installed("Orbit Desk", "Quill Labs", "orbitdesk.exe");
    let theirs = format!(r"{PF}\Orbit Desk\viewer\view.exe");
    pc.folder(&format!(r"{PF}\Orbit Desk\viewer"))
        .program(&theirs);
    let maker = theirs.to_lowercase();
    pc.f.makers.insert(maker, "Quill Labs".into());
    pc.f.file_names.insert(
        format!(r"{PF}\Orbit Desk\viewer").to_lowercase(),
        vec!["view.exe".into()],
    );
    let setup = r"C:\Program Files (x86)\InstallShield Installation Information\{A31F}\setup.exe";
    pc.program(setup);
    let mut two = line("{A31F}", other, "Quill Labs");
    two.uninstall_string = format!(r#""{setup}" -x"#);
    pc.f.uninstall.push(two);
    if let Some(name) = called {
        let link = format!(r"{MENU}\{name}.lnk");
        pc.f.files.insert(link.to_lowercase(), PathState::Exists);
        pc.f.shortcuts.push(ShortcutEntry {
            path: link,
            place: ShortcutPlace::StartMenu,
            target: theirs.clone(),
            msi_product: None,
            given: Vec::new(),
            folder: String::new(),
        });
        pc.f.services.push(ServiceEntry {
            name: "vsvc".into(),
            display_name: name.into(),
            image_path: format!(r#""{theirs}""#),
            ..Default::default()
        });
    }
    if ran {
        pc.f.running.push(theirs);
    }
    let c = config();
    let all = apps::installed_apps(&pc.f, &c).apps;
    let app = all.iter().find(|a| a.identity.name == "Orbit Desk");
    let mut rec = apps::record_app(&pc.f, &c, app.unwrap());
    pc.uninstall("Orbit Desk", "orbitdesk.exe");
    apps::look_again(&pc.f, &c, &mut rec);
    rec.state = RecordState::Gone {
        without_uninstaller: false,
    };
    let left = review::leftovers(&pc.f, &c, &rec);
    let ticked = left.iter().filter(|f| f.would_preselect);
    ticked.map(|f| f.target.display()).collect()
}

#[test]
fn a_sibling_that_says_nowhere_where_it_is_keeps_the_folder() {
    for (other, called, ran) in [
        ("Quill Labs Remote Viewer", Some("Remote Viewer"), false),
        ("Quill Labs Remote Viewer", Some("Remote Viewer"), true),
        ("HQX", Some("HQX"), false),
        ("QX", Some("QX"), false),
        ("2048", Some("2048"), false),
        ("HQX Viewer", None, true),
        ("Tidepool", None, false),
    ] {
        let ticked = ticked_with_a_sibling(other, called, ran);
        assert!(ticked.is_empty(), "{other} {called:?} {ran}: {ticked:?}");
    }
}

/// Windows Installer has files of an installed app there, and nothing else says so.
#[test]
fn what_windows_installer_still_has_is_not_offered() {
    let code = "{11111111-1111-1111-1111-111111111111}";
    let home = r"C:\ProgramData\Quillstore";
    let offered = |known: bool, there: bool| {
        let mut pc = Pc::new();
        pc.folder(home);
        let file = format!(r"{home}\engine.exe");
        if there {
            pc.program(&file);
        }
        pc.f.msi = Some(known.then(|| code.to_string()).into_iter().collect());
        pc.f.msi_files.push((code.into(), file));
        if known {
            let mut own = line(code, "Harbor Notes", "Tidewater");
            own.uninstall_string = format!("MsiExec.exe /X{code}");
            pc.f.uninstall.push(own);
        }
        let all = scan(&pc.f, &config()).findings;
        let f = all.into_iter().find(|f| f.target.display() == home);
        f.expect("it is listed").protected
    };
    let why = "Part of Harbor Notes, which is installed";
    assert_eq!(offered(true, true).as_deref(), Some(why));
    assert_eq!(offered(true, false), None);
    assert_eq!(offered(false, true), None);
}
