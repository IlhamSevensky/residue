//! Signs that an app is gone, and what says that it, or another one, is still there.

mod common;

use common::pc::*;
use common::*;
use residue_core::system::*;
use residue_core::*;
use residue_scan::scan;

fn line(name: &str, uninstall: &str) -> UninstallEntry {
    UninstallEntry {
        hive: Some(Hive::LocalMachine),
        view: Some(RegView::Native64),
        key: format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{name}"),
        key_name: name.into(),
        display_name: name.into(),
        publisher: "Harbor Labs".into(),
        uninstall_string: uninstall.into(),
        ..Default::default()
    }
}

/// Whether the line in Installed apps is offered, and how sure.
fn of_line(pc: &Pc) -> Option<EvidenceClass> {
    let all = scan(&pc.f, &config()).findings;
    let is_line =
        |f: &&Finding| matches!(&f.target, Target::RegKey { key, .. } if key.contains("Uninstall"));
    all.iter().find(is_line).map(|f| f.class)
}

/// Java runs the uninstaller, and an update of Java took its old folder away.
#[test]
fn a_line_stays_when_only_what_runs_its_uninstaller_is_gone() {
    let java = r#""C:\Program Files\Java\jre8\bin\javaw.exe" -jar"#;
    for there in [true, false] {
        let mut pc = Pc::new();
        let jar = r"D:\Tools\zn\Uninstaller\uninstaller.jar";
        if there {
            pc.program(jar);
        }
        pc.f.uninstall
            .push(line("Zephyrnote", &format!(r#"{java} "{jar}""#)));
        let want = (!there).then_some(EvidenceClass::Proof);
        assert_eq!(of_line(&pc), want);
    }
}

#[test]
fn an_app_can_be_anything_in_its_own_folder() {
    let home = format!(r"{PF}\Zephyrnote");
    for file in [
        r"zephyrnote.bat",
        r"zephyrnote.ahk",
        r"app\bin\zephyrnote.exe",
        "",
    ] {
        let mut pc = Pc::new();
        pc.folder(&home);
        if file.contains('\\') {
            pc.folder(&format!(r"{home}\app"));
            pc.folder(&format!(r"{home}\app\bin"));
        }
        if !file.is_empty() {
            pc.program(&format!(r"{home}\{file}"));
        }
        let gone = format!(r#""{home}\Remove\un.exe""#);
        pc.f.uninstall.push(line("Zephyrnote", &gone));
        let is_sure = of_line(&pc) == Some(EvidenceClass::Proof);
        assert_eq!(is_sure, file.is_empty(), "{file}");
    }
}

/// Two apps of one maker, and the other one doesn't say so.
#[test]
fn a_makers_folder_stays_with_what_it_has_of_another_app() {
    for other in [true, false] {
        let mut pc = Pc::new();
        pc.installed("Harbor Mail", "Harbor", "mail.exe");
        let home = format!(r"{PF}\Harbor");
        pc.program(&format!(r"{home}\mail.exe"));
        let e = pc.f.uninstall.last_mut().unwrap();
        e.install_location = home.clone();
        e.uninstall_string = format!(r#""{home}\uninstall.exe""#);
        e.display_icon = format!(r"{home}\mail.exe");
        if other {
            pc.installed("Orbit Networks", "", "orbit.exe");
        }
        for app in ["Orbit Networks", "Harbor Mail"] {
            pc.folder(&format!(r"{ROAMING}\Harbor"));
            pc.folder(&format!(r"{ROAMING}\Harbor\{app}"));
            pc.settings(&format!(r"Harbor\{app}"));
        }
        let [(review, _), (later, _)] = after(&mut pc, "Harbor Mail", "mail.exe");
        for all in [review, later] {
            let folder = format!(r"{ROAMING}\Harbor");
            let is_all = |t: &str| t == folder || t.ends_with(r"Software\Harbor");
            let offered = all
                .iter()
                .any(|(t, _, class)| is_all(t) && *class != EvidenceClass::Weak);
            assert!(!(other && offered), "{all:?}");
        }
    }
}

/// Any program can make a line of the person's with the name of one for everyone.
#[test]
fn a_dead_line_of_the_persons_says_nothing_of_one_for_everyone() {
    for with in [false, true] {
        let mut pc = Pc::new();
        let mut e = line("Zephyrnote", r#""E:\Zephyrnote\uninstall.exe""#);
        e.install_location = r"E:\Zephyrnote".into();
        pc.f.uninstall.push(e.clone());
        pc.f.drives.remove(&'e');
        pc.class(
            "Zephyrnote.Document",
            r#""E:\Zephyrnote\zephyrnote.exe" "%1""#,
        );
        if with {
            e.hive = Some(Hive::CurrentUser);
            e.install_location = r"C:\Gone".into();
            e.uninstall_string = r"C:\Gone\u.exe".into();
            pc.f.uninstall.push(e);
        }
        let all = scan(&pc.f, &config()).findings;
        let named = |f: &&Finding| f.target.display().contains("Zephyrnote.Document");
        assert!(!all.iter().any(|f| named(&f)), "{all:#?}");
    }
}
