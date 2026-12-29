//! What starts a program that is still there after an uninstall, and lists that any program
//! can write in.

mod common;

use common::*;
use residue_core::app::*;
use residue_core::system::*;
use residue_core::*;
use residue_scan::{apps, review, scan};

/// What is offered once the app is gone. `after` changes the PC in between.
fn left_by(mut pc: Fake, name: &str, after: impl FnOnce(&mut Fake)) -> Vec<Finding> {
    let c = config();
    let all = apps::installed_apps(&pc, &c).apps;
    let app = all.iter().find(|a| a.identity.name == name).unwrap();
    let mut rec = apps::record_app(&pc, &c, app);
    after(&mut pc);
    apps::look_again(&pc, &c, &mut rec);
    rec.state = RecordState::Gone {
        without_uninstaller: false,
    };
    review::leftovers(&pc, &c, &rec)
}

fn service(name: &str, image: &str, dll: &str) -> ServiceEntry {
    ServiceEntry {
        name: name.into(),
        display_name: name.into(),
        image_path: image.into(),
        service_dll: dll.into(),
        is_driver: false,
    }
}

/// Any program can write in Epic's list that a game is in the Windows folder, or in the
/// folder of a tool that is in no list.
#[test]
fn a_game_that_is_not_there_brings_nothing_down() {
    let system = r"C:\Windows\System32";
    let list = r"c:\programdata\epic\epicgameslauncher\data\manifests";
    for dir in [system, r"C:\Tools\Backup"] {
        let mut pc = Fake::new();
        for file in [
            r"C:\Windows",
            system,
            r"C:\Windows\System32\vssvc.exe",
            r"C:\Windows\System32\svchost.exe",
            r"C:\Windows\System32\wuaueng.dll",
            r"C:\Windows\System32\SecurityTray.exe",
            r"C:\Tools\Backup\agent.exe",
        ] {
            pc = pc.exists(file);
        }
        let game = serde_json::json!({
            "DisplayName": "Cool Game", "AppName": "cool", "InstallLocation": dir
        });
        pc.file_names.insert(list.into(), vec!["a.item".into()]);
        pc.texts.insert(format!(r"{list}\a.item"), game.to_string());
        pc.services = vec![
            service("VSS", r"C:\Windows\System32\vssvc.exe", ""),
            service(
                "wuauserv",
                r"C:\Windows\System32\svchost.exe -k netsvcs",
                r"%SystemRoot%\System32\wuaueng.dll",
            ),
            service("BackupAgent", r"C:\Tools\Backup\agent.exe", ""),
        ];
        pc.run.push(RunValue {
            hive: Hive::LocalMachine,
            view: RegView::Native64,
            key: r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run".into(),
            name: "SecurityTray".into(),
            command: r"C:\Windows\System32\SecurityTray.exe".into(),
        });
        pc.tasks.push(TaskEntry {
            path: r"\Backup nightly".into(),
            programs: vec![r"C:\Tools\Backup\agent.exe".into()],
            mine: false,
            other_actions: 0,
            theirs: false,
        });
        let found = left_by(pc, "Cool Game", |pc| pc.file_names.clear());
        assert!(found.iter().all(|f| !f.would_preselect), "{found:#?}");
        if dir == system {
            assert!(found.is_empty(), "{found:#?}");
        }
    }
}

fn harbor(dir: &str) -> Fake {
    let mut pc = Fake::new();
    for p in ["", r"\harbor.exe", r"\uninstall.exe", r"\sync\sync.exe"] {
        pc = pc.exists(&format!("{dir}{p}"));
    }
    pc.uninstall.push(UninstallEntry {
        hive: Some(Hive::LocalMachine),
        view: Some(RegView::Native64),
        key: r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Harbor".into(),
        key_name: "Harbor".into(),
        display_name: "Harbor".into(),
        publisher: "Quill".into(),
        install_location: dir.into(),
        uninstall_string: format!("\"{dir}\\uninstall.exe\""),
        ..Default::default()
    });
    pc.services = vec![service("sync", &format!(r"{dir}\sync\sync.exe"), "")];
    pc
}

/// A folder that something still uses isn't ticked. Neither is the service that starts a
/// program in it.
#[test]
fn a_program_that_is_there_is_as_sure_as_its_folder() {
    let dir = r"C:\Program Files\Harbor";
    for used in [true, false] {
        let mut pc = harbor(dir);
        if used {
            pc.open.insert(dir.to_lowercase(), vec!["sync.exe".into()]);
            let now = residue_core::time::rfc3339(std::time::SystemTime::now());
            let facts = FolderFacts {
                bytes: 5,
                files: 2,
                complete: true,
                written_at: Some(now),
                ..Default::default()
            };
            pc.facts.insert(dir.to_lowercase(), facts);
        }
        let found = left_by(pc, "Harbor", |pc| {
            pc.uninstall.clear();
            pc.files
                .remove(&format!(r"{dir}\harbor.exe").to_lowercase());
        });
        let of = |t: &Target| found.iter().find(|f| f.target == *t).unwrap();
        let folder = of(&Target::Folder { path: dir.into() });
        let service = of(&Target::Service {
            name: "sync".into(),
        });
        assert_eq!(folder.would_preselect, !used, "{folder:#?}");
        assert_eq!(service.would_preselect, !used, "{service:#?}");
        // For whoever finds out later that the folder can't be moved.
        assert_eq!(service.starts, [format!(r"{dir}\sync\sync.exe")]);
    }
}

/// A shortcut that could not be read might start a program in the folder, so a partial read of
/// the shortcuts leaves the scan unsure and the folder is not ticked.
#[test]
fn a_shortcut_that_could_not_be_read_keeps_a_folder_from_being_ticked() {
    let dir = r"C:\Program Files\Harbor";
    let mut pc = harbor(dir);
    pc.shortcut_errors = vec![r"a shortcut folder was denied".into()];
    let found = left_by(pc, "Harbor", |pc| {
        pc.uninstall.clear();
        pc.files
            .remove(&format!(r"{dir}\harbor.exe").to_lowercase());
    });
    let folder = found
        .iter()
        .find(|f| f.target == (Target::Folder { path: dir.into() }))
        .unwrap();
    assert!(!folder.would_preselect, "{folder:#?}");
}

/// A program of another maker left in the app's own folder (a plug-in, or a tool the person
/// dropped in) keeps the folder from being ticked, so it isn't swept along as the app's own.
#[test]
fn a_foreign_program_in_the_home_folder_keeps_it_from_being_ticked() {
    let dir = r"C:\Program Files\Harbor";
    let mut pc = harbor(dir);
    pc.file_names
        .insert(dir.to_lowercase(), vec!["mytool.exe".into()]);
    pc.makers.insert(
        format!(r"{dir}\mytool.exe").to_lowercase(),
        "Riverbed Audio".into(),
    );
    let found = left_by(pc, "Harbor", |pc| {
        pc.uninstall.clear();
        pc.files
            .remove(&format!(r"{dir}\harbor.exe").to_lowercase());
    });
    let folder = found
        .iter()
        .find(|f| f.target == (Target::Folder { path: dir.into() }))
        .unwrap();
    assert!(!folder.would_preselect, "{folder:#?}");
}

/// A home folder that can't be read at review time is not ticked, even though the record saw
/// it whole before removal: its contents now are unknown, so it isn't Safe to remove.
#[test]
fn a_home_folder_that_cannot_be_read_now_is_not_ticked() {
    let dir = r"C:\Program Files\Harbor";
    let mut pc = harbor(dir);
    // Readable and whole when the record was made.
    pc.facts.insert(
        dir.to_lowercase(),
        FolderFacts {
            bytes: 5,
            files: 2,
            complete: true,
            ..Default::default()
        },
    );
    let found = left_by(pc, "Harbor", |pc| {
        pc.uninstall.clear();
        pc.files
            .remove(&format!(r"{dir}\harbor.exe").to_lowercase());
        // The folder is still there but can no longer be read.
        pc.unreadable.push(dir.to_string());
    });
    let folder = found
        .iter()
        .find(|f| f.target == (Target::Folder { path: dir.into() }))
        .unwrap();
    assert!(!folder.would_preselect, "{folder:#?}");
}

/// Windows Installer can forget a product whose files are all there.
#[test]
fn an_entry_whose_icon_is_there_is_no_leftover() {
    let icon = r"C:\Program Files\Orbit\orbit.ico";
    for there in [true, false] {
        let mut pc = Fake::new();
        if there {
            pc = pc.exists(r"C:\Program Files\Orbit").exists(icon);
        }
        pc.uninstall.push(UninstallEntry {
            hive: Some(Hive::LocalMachine),
            view: Some(RegView::Native64),
            key: r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Orbit".into(),
            key_name: "Orbit".into(),
            display_name: "Orbit".into(),
            uninstall_string: "MsiExec.exe /X{22222222-1111-1111-1111-111111111111}".into(),
            display_icon: icon.into(),
            ..Default::default()
        });
        let found = scan(&pc, &config()).findings;
        let line = found
            .iter()
            .any(|f| matches!(f.target, Target::RegKey { .. }) && f.would_preselect);
        assert_eq!(line, !there, "{found:#?}");
    }
}

/// Some setups write the app's folder where its icon belongs. That makes no other app's
/// programs theirs.
#[test]
fn an_icon_that_is_a_folder_claims_nothing_else() {
    let mut pc = harbor(r"C:\Program Files\Harbor");
    let mut other = pc.uninstall[0].clone();
    other.key = other.key.replace("Harbor", "Orbit");
    other.key_name = "Orbit".into();
    other.display_name = "Orbit".into();
    other.publisher = "Zephyr Works".into();
    other.install_location = String::new();
    other.uninstall_string = r#""C:\Program Files\Orbit\remove.exe""#.into();
    other.display_icon = r"C:\Program Files\Orbit".into();
    pc = pc
        .exists(r"C:\Program Files\Orbit")
        .exists(r"C:\Program Files\Orbit\remove.exe");
    pc.uninstall.push(other);
    let files = |f: &str| vec![f.to_string()];
    pc.dirs.insert(
        r"c:\program files".into(),
        ["Harbor", "Orbit"]
            .map(|n| DirEntry {
                path: format!(r"C:\Program Files\{n}"),
                name: n.into(),
                is_link: false,
            })
            .to_vec(),
    );
    pc.file_names
        .insert(r"c:\program files\harbor".into(), files("harbor.exe"));
    pc.user_keys = vec!["Harbor".into()];
    let found = left_by(pc, "Harbor", |pc| {
        pc.uninstall.remove(0);
        pc.files
            .remove(&r"C:\Program Files\Harbor\uninstall.exe".to_lowercase());
    });
    let settings = found
        .iter()
        .find(|f| f.target.display().ends_with(r"Software\Harbor"))
        .unwrap_or_else(|| panic!("{found:#?}"));
    assert_eq!(settings.protected, None);
}

/// Harbor in this folder, with a program of the person's own in it that a shortcut and a task
/// of theirs start.
fn with_a_tool(dir: &str) -> Fake {
    let mut pc = Fake::new();
    for file in ["", r"\harbor.exe", r"\uninstall.exe", r"\mytool.exe"] {
        pc = pc.exists(&format!("{dir}{file}"));
    }
    let mut line = UninstallEntry {
        hive: Some(Hive::LocalMachine),
        view: Some(RegView::Native64),
        key: r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Harbor".into(),
        key_name: "Harbor".into(),
        display_name: "Harbor".into(),
        publisher: "Quill".into(),
        ..Default::default()
    };
    line.install_location = dir.into();
    line.uninstall_string = format!(r#""{dir}\uninstall.exe""#);
    pc.uninstall.push(line);
    pc.tasks.push(TaskEntry {
        path: r"\My nightly".into(),
        programs: vec![format!(r"{dir}\mytool.exe")],
        mine: true,
        theirs: false,
        other_actions: 0,
    });
    pc
}

fn left(pc: &mut Fake, without_uninstaller: bool, change: impl FnOnce(&mut Fake)) -> Vec<Finding> {
    let conf = config();
    let all = residue_scan::apps::installed_apps(pc, &conf).apps;
    let mut rec = residue_scan::apps::record_app(pc, &conf, &all[0]);
    rec.state = residue_core::app::RecordState::Gone {
        without_uninstaller,
    };
    if !without_uninstaller {
        pc.uninstall.clear();
    }
    change(pc);
    residue_scan::review::leftovers(pc, &conf, &rec)
}

/// Its uninstaller ran while the drive was there, and the review comes later without it.
#[test]
fn what_starts_a_program_on_a_drive_that_is_away_is_not_ticked() {
    for away in [false, true] {
        let mut pc = with_a_tool(r"F:\Harbor");
        pc.drives.insert('f', DriveKind::Removable);
        let found = left(&mut pc, false, |pc| {
            if away {
                pc.files.retain(|path, _| !path.starts_with("f:"));
                pc.drives.insert('f', DriveKind::Absent);
            }
        });
        assert!(!found.is_empty());
        assert!(found.iter().all(|f| !f.would_preselect), "{found:#?}");
    }
}

#[test]
fn a_task_of_the_person_keeps_their_program_in_the_apps_folder() {
    let mut pc = with_a_tool(r"C:\Program Files\Harbor");
    let found = left(&mut pc, false, |_| {});
    assert!(found.iter().all(|f| !f.would_preselect), "{found:#?}");
}

/// However many folders the app has.
#[test]
fn saved_games_are_seen_in_an_app_with_many_folders() {
    for n in [10, 400, 6_000] {
        let home = r"C:\Program Files\Harbor";
        let mut pc = with_a_tool(home);
        pc.tasks.clear();
        let mut folder = |up: &str, name: &str| {
            let path = format!(r"{up}\{name}");
            pc.files.insert(path.to_lowercase(), PathState::Exists);
            let is_link = false;
            let name = name.to_string();
            let all = pc.dirs.entry(up.to_lowercase()).or_default();
            all.push(DirEntry {
                path,
                name,
                is_link,
            });
        };
        folder(home, "profile");
        folder(&format!(r"{home}\profile"), "saves");
        folder(home, "parts");
        for i in 0..n {
            folder(&format!(r"{home}\parts"), &format!("m{i}"));
        }
        let found = left(&mut pc, true, |_| {});
        assert!(!found.is_empty());
        let is_home = |f: &&Finding| matches!(&f.target, Target::Folder { path } if path == home);
        assert!(!found.iter().find(is_home).unwrap().would_preselect, "{n}");
    }
}
