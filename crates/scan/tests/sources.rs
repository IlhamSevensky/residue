//! Known apps, package managers, sounds, firewall rules, Steam's libraries, the Package
//! Cache and developer caches, on a made-up machine.

use residue_core::protect::FIREWALL_RULES;
use residue_core::system::*;
use residue_core::*;
use residue_scan::known::Known;
use residue_scan::{scan, scan_with_history, ScanConfig};

mod common;
use common::{config, Fake};

const LOCAL: &str = r"C:\Users\Ann\AppData\Local";
const ROAMING: &str = r"C:\Users\Ann\AppData\Roaming";

fn known(list: &str) -> ScanConfig {
    ScanConfig {
        known: Known::parse(list),
        ..config()
    }
}

/// Puts folders in `root`, last changed so many days ago.
fn dirs(fake: &mut Fake, root: &str, names: &[(&str, u32)]) {
    fake.files.insert(root.to_lowercase(), PathState::Exists);
    let all = fake.dirs.entry(root.to_lowercase()).or_default();
    for (name, days) in names {
        let path = format!(r"{root}\{name}");
        fake.files.insert(path.to_lowercase(), PathState::Exists);
        fake.idle.insert(path.to_lowercase(), *days);
        all.push(DirEntry {
            path,
            name: name.to_string(),
            is_link: false,
        });
    }
}

fn installed(name: &str, publisher: &str, location: &str) -> UninstallEntry {
    UninstallEntry {
        hive: Some(Hive::LocalMachine),
        view: Some(RegView::Native64),
        key: format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{name}"),
        key_name: name.into(),
        display_name: name.into(),
        publisher: publisher.into(),
        install_location: location.into(),
        uninstall_string: format!(r"{location}\unins.exe"),
        ..Default::default()
    }
}

fn of<'a>(r: &'a Report, path: &str) -> Option<&'a Finding> {
    r.findings.iter().find(|f| f.target.display() == path)
}

fn has(f: &Finding, kind: EvidenceKind) -> bool {
    f.evidence.iter().any(|e| e.kind == kind)
}

#[test]
fn a_known_app_names_its_folder() {
    let list = known(
        "Harbor Notes\tROAMING\\HNData;PROGRAMFILES\\Harbor Notes\tHKCU\\Software\\HarborNotes;%ProgramFiles%\\Harbor Notes\n\
         Quill\tLOCAL\\Quill Files\t\n\
         Tern Mail\tROAMING\\TernData\tHKLM\\Software\\Tern\n\
         Reef\tPROGRAMFILES\\Reef\t%ProgramFiles%\\Reef\n",
    );
    let mut fake = Fake::new();
    dirs(&mut fake, ROAMING, &[("HNData", 60), ("TernData", 60)]);
    dirs(&mut fake, LOCAL, &[("Quill Files", 60)]);
    dirs(&mut fake, r"C:\Program Files", &[("Reef", 60)]);
    fake.keys.push(r"hklm\software\wow6432node\tern".into());
    let r = scan(&fake, &list);

    // Every sign of the app is gone too: a likely leftover, never selected.
    let f = of(&r, r"C:\Users\Ann\AppData\Roaming\HNData").unwrap();
    assert_eq!(f.app_guess, "Harbor Notes");
    assert_eq!(f.class, EvidenceClass::Strong);
    assert!(!f.would_preselect && has(f, EvidenceKind::KnownAppGone));
    assert!(f.verdict.contains("saved games or settings"));

    // Known by its folder alone, or with a sign still there: only the name helps.
    for (path, app) in [
        (r"C:\Users\Ann\AppData\Local\Quill Files", "Quill"),
        (r"C:\Users\Ann\AppData\Roaming\TernData", "Tern Mail"),
        // The folder itself is no sign that its app is gone.
        (r"C:\Program Files\Reef", "Reef"),
    ] {
        let f = of(&r, path).unwrap();
        assert_eq!((f.app_guess.as_str(), f.class), (app, EvidenceClass::Weak));
        assert!(has(f, EvidenceKind::KnownApp) && !has(f, EvidenceKind::KnownAppGone));
    }
}

#[test]
fn a_known_app_that_is_here_or_was_just_used_is_left_out() {
    let list = known("Harbor Notes\tROAMING\\HNData\tHKCU\\Software\\HarborNotes\n");
    let path = r"C:\Users\Ann\AppData\Roaming\HNData";
    let start = || {
        let mut fake = Fake::new();
        dirs(&mut fake, ROAMING, &[("HNData", 60)]);
        fake
    };
    // Installed under its own name, though nothing ties that to the folder. That is
    // remembered, so the folder is known once the app is gone.
    let mut fake = start();
    fake.uninstall = vec![installed("Harbor Notes 4.1", "", r"D:\Apps\HN")];
    fake.files
        .insert(r"d:\apps\hn\unins.exe".into(), PathState::Exists);
    let (r, history) = scan_with_history(&fake, &list);
    assert!(of(&r, path).is_none());
    assert_eq!(history.owner_of(path).unwrap().app, "Harbor Notes");

    // Running now.
    let mut fake = start();
    fake.running = vec![r"D:\Portable\Harbor Notes.exe".into()];
    assert!(of(&scan(&fake, &list), path).is_none());

    // Only its maker is still here: named, but not more than possible.
    let mut fake = start();
    fake.uninstall = vec![installed("Tidefall", "Harbor Notes Ltd", r"D:\Apps\T")];
    fake.files
        .insert(r"d:\apps\t\unins.exe".into(), PathState::Exists);
    let r = scan(&fake, &list);
    assert_eq!(of(&r, path).unwrap().class, EvidenceClass::Weak);

    // Changed lately, or a sign that can't be judged.
    let mut fake = Fake::new();
    dirs(&mut fake, ROAMING, &[("HNData", 3)]);
    let r = scan(&fake, &list);
    let f = of(&r, path).unwrap();
    assert!(f.class == EvidenceClass::Weak && has(f, EvidenceKind::RecentlyChanged));
    let odd = known("Harbor Notes\tROAMING\\HNData\tHKU\\x;HKCU\\Software\\Harbor*\n");
    let r = scan(&start(), &odd);
    assert_eq!(of(&r, path).unwrap().class, EvidenceClass::Weak);
}

#[test]
fn known_apps_inside_a_makers_folder() {
    let list = known(
        "Harbor Notes\tLOCAL\\Harbor\\Notes\tHKCU\\Software\\Harbor\\Notes\n\
         Harbor Mail\tLOCAL\\Harbor\\Mail\tHKCU\\Software\\Harbor\\Mail\n\
         Harbor Draw\tLOCAL\\Harbor\\Draw\t\n",
    );
    let maker = format!(r"{LOCAL}\Harbor");
    let notes = format!(r"{maker}\Notes");
    let subs = &[
        ("Notes", 60),
        ("Mail", 60),
        ("Draw", 60),
        ("Shared Stuff", 60),
    ];
    // The maker has another app here. Only what is surely one gone app's is listed.
    let mut fake = Fake::new();
    dirs(&mut fake, LOCAL, &[("Harbor", 60)]);
    dirs(&mut fake, &maker, subs);
    fake.keys.push(r"hkcu\software\harbor\mail".into());
    fake.uninstall = vec![installed("Harbor Paint", "Harbor", r"D:\Apps\Paint")];
    fake.files
        .insert(r"d:\apps\paint\unins.exe".into(), PathState::Exists);
    let r = scan(&fake, &list);
    let mine = |r: &Report| -> Vec<_> {
        r.findings
            .iter()
            .map(|f| (f.target.display(), f.class))
            .collect()
    };
    assert_eq!(mine(&r), [(notes.clone(), EvidenceClass::Strong)]);
    assert!(!r.findings[0].would_preselect);
    // An app whose program lies loose in AppData\Local owns nothing else there.
    let loose = format!(r"{LOCAL}\unins.exe").to_lowercase();
    fake.files.insert(loose, PathState::Exists);
    fake.uninstall.push(installed("Loose", "", LOCAL));
    assert_eq!(mine(&scan(&fake, &list)), mine(&r));

    // That app is in the maker's folder itself: anything in there can be its part.
    fake.uninstall = vec![installed("Harbor Paint", "Harbor", &maker)];
    fake.files.insert(
        format!(r"{maker}\unins.exe").to_lowercase(),
        PathState::Exists,
    );
    assert!(scan(&fake, &list).findings.is_empty());

    // Nobody is left: the whole folder, once, with the names of what is in it.
    fake.uninstall.clear();
    let r = scan(&fake, &list);
    assert_eq!(r.findings.len(), 1);
    let f = of(&r, &maker).unwrap();
    assert_eq!(f.class, EvidenceClass::Weak);
    let named = f.evidence.iter().find(|e| e.kind == EvidenceKind::KnownApp);
    assert!(named.unwrap().detail.contains("Harbor Notes, Harbor Mail"));

    // Everything in it belongs to one app that is gone.
    let mut fake = Fake::new();
    dirs(&mut fake, LOCAL, &[("Harbor", 60)]);
    dirs(&mut fake, &maker, &[("Notes", 60)]);
    let f = of(&scan(&fake, &list), &maker).unwrap().clone();
    assert_eq!(
        (f.app_guess.as_str(), f.class),
        ("Harbor Notes", EvidenceClass::Strong)
    );
    // Unless there is a loose file, which nobody knows.
    fake.file_names
        .insert(maker.to_lowercase(), vec!["mine.txt".into()]);
    let r = scan(&fake, &list);
    assert_eq!(of(&r, &maker).unwrap().class, EvidenceClass::Weak);
}

#[test]
fn apps_for_one_user_and_programs_that_ran() {
    let mut fake = Fake::new();
    dirs(&mut fake, LOCAL, &[("Programs", 1)]);
    dirs(
        &mut fake,
        &format!(r"{LOCAL}\Programs"),
        &[("Kestrel", 60), ("Common", 60)],
    );
    fake.remembered = vec![format!(r"{LOCAL}\Programs\Kestrel\kestrel.exe")];
    let r = scan(&fake, &config());
    assert_eq!(r.findings.len(), 1, "{:#?}", r.findings);
    let f = &r.findings[0];
    assert_eq!(f.target.display(), format!(r"{LOCAL}\Programs\Kestrel"));
    assert_eq!((f.class, f.score), (EvidenceClass::Weak, 45));
    assert!(has(f, EvidenceKind::RanBefore));
    // Its setup says nothing.
    fake.remembered = vec![r"C:\Users\Ann\Downloads\Kestrel-setup.exe".into()];
    let r = scan(&fake, &config());
    assert!(!has(&r.findings[0], EvidenceKind::RanBefore));
}

#[test]
fn scoop_and_chocolatey_apps_count_as_installed() {
    let mut fake = Fake::new();
    dirs(
        &mut fake,
        ROAMING,
        &[("kestrel", 9), ("Ripple", 9), ("Old", 60)],
    );
    dirs(&mut fake, r"C:\Users\Ann\scoop\apps", &[("kestrel", 9)]);
    dirs(&mut fake, r"C:\Users\Ann\scoop\apps\kestrel", &[("1.2", 9)]);
    dirs(
        &mut fake,
        r"C:\ProgramData\chocolatey\lib",
        &[("ripple.install", 9)],
    );
    let (r, history) = scan_with_history(&fake, &config());
    let left: Vec<_> = r.findings.iter().map(|f| f.app_guess.as_str()).collect();
    assert_eq!(left, ["Old"]);
    let data = format!(r"{ROAMING}\kestrel");
    assert_eq!(history.owner_of(&data).unwrap().app, "kestrel");

    // Kept somewhere else.
    let mut fake = Fake::new();
    dirs(&mut fake, ROAMING, &[("kestrel", 9)]);
    dirs(&mut fake, r"D:\Scoop\apps", &[("kestrel", 9)]);
    fake.env_list = vec![("SCOOP".into(), r"D:\Scoop".into())];
    assert!(scan(&fake, &config()).findings.is_empty());
}

#[test]
fn sounds_whose_file_is_gone() {
    let sound = |app: &str, file: &str| SoundEntry {
        key: format!(r"AppEvents\Schemes\Apps\{app}\Ding\.Current"),
        app: app.into(),
        event: "Ding".into(),
        file: file.into(),
    };
    let mut fake = Fake::new().exists(r"C:\Program Files\Tern\ding.wav");
    fake.sounds = vec![
        sound("Harbor", r"%ProgramFiles%\Harbor\ding.wav"),
        sound(".Default", r"D:\Chimes\bell.wav"),
        sound("Tern", r"C:\Program Files\Tern\ding.wav"),
        sound("Silent", ""),
        sound("Unknown", r"%NOWHERE%\x.wav"),
        sound("Win", r"C:\Windows\media\gone.wav"),
    ];
    let r = scan(&fake, &config());
    let mut all: Vec<_> = r
        .findings
        .iter()
        .map(|f| (f.app_guess.as_str(), f.would_preselect))
        .collect();
    all.sort();
    assert_eq!(all, [("Chimes", true), ("Harbor", true), ("Win", false)]);
    let f = r.findings.iter().find(|f| f.app_guess == "Harbor").unwrap();
    assert_eq!(residue_scan::summary::kind_label(f), "Windows sound");
}

#[test]
fn firewall_rules_whose_program_is_gone() {
    let mut fake = Fake::new().exists(r"C:\Program Files\Tern\tern.exe");
    let rule = |id: &str, app: &str, more: &str| FirewallRule {
        id: id.into(),
        text: format!("v2.33|Action=Allow|Active=TRUE|Dir=In|App={app}|{more}"),
    };
    fake.firewall = vec![
        rule("gone", r"%ProgramFiles%\Harbor\harbor.exe", "Name=Harbor|"),
        rule("file", r"D:\Reel\reel.exe", "Name=reel.exe|"),
        rule("here", r"C:\Program Files\Tern\tern.exe", "Name=Tern|"),
        rule("usb", r"E:\Tools\x.exe", "Name=Tools|"),
        rule("win", r"%SystemRoot%\system32\gone.exe", "Name=Old|"),
        rule(
            "own",
            r"C:\Program Files\Media\m.exe",
            "Name=@FirewallAPI.dll,-1|",
        ),
        rule(
            "store",
            r"C:\Program Files\WindowsApps\X_1\x.exe",
            "Name=X|",
        ),
        rule("odd", r"%NOWHERE%\x.exe", "Name=X|"),
    ];
    let r = scan(&fake, &config());
    let mut ids: Vec<String> = Vec::new();
    for f in &r.findings {
        assert_eq!(f.class, EvidenceClass::Strong);
        assert!(!f.would_preselect && f.protected.is_none());
        let Target::RegValue { key, name, .. } = &f.target else {
            panic!("{f:?}")
        };
        assert_eq!(key, FIREWALL_RULES);
        ids.push(format!("{name} {}", f.app_guess));
    }
    ids.sort();
    assert_eq!(ids, ["file reel", "gone Harbor"]);
}

#[test]
fn steam_folders_without_a_game() {
    const LIB: &str = r"C:\Program Files\Steam";
    let common = format!(r"{LIB}\steamapps\common");
    let mut fake = Fake::new();
    fake.uninstall = vec![UninstallEntry {
        uninstall_string: format!(r"{LIB}\uninstall.exe"),
        ..installed("Steam", "", LIB)
    }];
    fake.files.insert(
        format!(r"{LIB}\uninstall.exe").to_lowercase(),
        PathState::Exists,
    );
    dirs(&mut fake, &format!(r"{LIB}\steamapps"), &[("common", 1)]);
    dirs(
        &mut fake,
        &common,
        &[("Tidefall", 1), ("Moor", 90), ("Steamworks Shared", 90)],
    );
    let apps = format!(r"{LIB}\steamapps").to_lowercase();
    fake.file_names
        .insert(apps.clone(), vec!["appmanifest_7.acf".into()]);
    let manifest = r#""AppState" { "appid" "7" "name" "Tidefall 2" "installdir" "Tidefall" }"#;
    let whole =
        r#""libraryfolders" { "0" { "path" "C:\\Program Files\\Steam" "apps" { "7" "9" } } }"#;
    fake.texts
        .insert(format!(r"{apps}\libraryfolders.vdf"), whole.into());
    fake.texts
        .insert(format!(r"{apps}\appmanifest_7.acf"), manifest.into());
    let found = |fake: &Fake| -> Vec<String> {
        let r = scan(fake, &config());
        for f in &r.findings {
            assert_eq!(f.class, EvidenceClass::Strong);
            assert!(!f.would_preselect);
        }
        r.findings.iter().map(|f| f.target.display()).collect()
    };
    assert_eq!(found(&fake), [format!(r"{common}\Moor")]);
    // Without Steam's own list nobody knows what it still has.
    let mut unread = fake.clone();
    unread.texts.remove(&format!(r"{apps}\libraryfolders.vdf"));
    assert!(found(&unread).is_empty());
    // The name of an installed game says nothing about it: Steam knows that one's folder.
    let mut sequel = fake.clone();
    let both = [("Tidefall", 1), ("Tidefall 3", 90)];
    dirs(&mut sequel, &common, &both);
    let r = scan(&sequel, &config());
    let f = of(&r, &format!(r"{common}\Tidefall 3")).unwrap();
    assert!(f.protected.is_none() && !f.would_preselect);
    let near = |e: &Evidence| e.kind == EvidenceKind::SimilarName;
    assert!(f.evidence.iter().any(near), "{f:#?}");

    // Another program is kept there.
    let mut used = fake;
    used.running = vec![format!(r"{common}\Moor\editor.exe")];
    assert!(found(&used).is_empty());
    used.running.clear();
    // Steam knows a game that has no record, or one record can't be read.
    let list = format!(
        r#""0" {{ "path" "{}" "apps" {{ "7" "1" "8" "1" }} }}"#,
        LIB.replace('\\', r"\\")
    );
    used.texts
        .insert(format!(r"{apps}\libraryfolders.vdf"), list);
    assert!(found(&used).is_empty());
    used.texts
        .insert(format!(r"{apps}\libraryfolders.vdf"), whole.into());
    assert_eq!(found(&used).len(), 1);
    used.texts.remove(&format!(r"{apps}\appmanifest_7.acf"));
    assert!(found(&used).is_empty());
}

#[test]
fn the_package_cache_only_when_nothing_names_a_folder() {
    let id = |n: u8| format!("{{{n:08}-AAAA-4444-8888-ABCDEF012345}}");
    const ROOT: &str = r"C:\ProgramData\Package Cache";
    let mut fake = Fake::new();
    fake.refs = Some(vec![format!(r"n;1;{ROOT}\{}v3.0\", id(3)).to_uppercase()]);
    fake.msi = Some(vec![id(1)]);
    fake.uninstall = vec![UninstallEntry {
        key_name: id(2).to_lowercase(),
        ..installed("Harbor", "", r"D:\H")
    }];
    fake.files
        .insert(r"d:\h\unins.exe".into(), PathState::Exists);
    let names = [
        format!("{}v1.0", id(1)),
        id(2),
        format!("{}v3.0", id(3)),
        format!("{}v4.0", id(4)),
        id(5),
        format!("{}v6.0", id(6)),
        "0123456789ABCDEF0123".to_string(),
        ".unverified".to_string(),
    ];
    let all: Vec<(&str, u32)> = names
        .iter()
        .map(|n| (n.as_str(), if n.contains("v6") { 0 } else { 40 }))
        .collect();
    dirs(&mut fake, ROOT, &all);
    for (n, name) in names.iter().enumerate() {
        if n != 4 {
            let dir = format!(r"{ROOT}\{name}").to_lowercase();
            fake.file_names.insert(dir, vec!["harbor.msi".into()]);
        }
    }
    let at = |n: usize| format!(r"{ROOT}\{}", names[n]);
    let r = scan(&fake, &config());
    let open: Vec<_> = r
        .findings
        .iter()
        .filter(|f| f.protected.is_none())
        .collect();
    assert_eq!(open.len(), 2);
    assert!(open
        .iter()
        .all(|f| f.class == EvidenceClass::Strong && !f.would_preselect));
    assert!(of(&r, &at(3)).unwrap().verdict.contains("harbor.msi"));
    assert!(has(of(&r, &at(4)).unwrap(), EvidenceKind::EmptyFolder));
    // Changed today, and one that says nothing about its app.
    let held: Vec<_> = r
        .findings
        .iter()
        .filter(|f| f.protected.is_some())
        .collect();
    assert_eq!(held.len(), 2);
    assert!(of(&r, &at(5)).unwrap().protected.is_some());
    assert!(of(&r, &at(6)).unwrap().protected.is_some());

    // The setup of an installed app can keep a part that nothing else names.
    fake.uninstall[0].version = "4.0".into();
    let r = scan(&fake, &config());
    let why = of(&r, &at(3)).unwrap().protected.as_ref();
    assert!(why.unwrap().contains("same version"));

    // When one of the places that can name a folder can't be read, nothing is certain.
    fake.refs = None;
    let r = scan(&fake, &config());
    assert!(r.findings.is_empty());
    let c = r.coverage.iter().find(|c| c.source == "package_cache");
    assert_eq!(c.unwrap().status, CoverageStatus::Skipped);
    fake.refs = Some(vec![]);
    fake.msi = None;
    assert!(scan(&fake, &config()).findings.is_empty());
}

#[test]
fn windows_installers_own_records_are_only_shown() {
    let mut fake = Fake::new();
    let record = |code: &str, name: &str| MsiRecord {
        key: format!(
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Installer\UserData\S-1-5-18\Products\{name}"
        ),
        code: code.into(),
        name: name.into(),
    };
    fake.msi_records = vec![
        record("{11111111-1111-1111-1111-111111111111}", "Here"),
        record("{22222222-2222-2222-2222-222222222222}", "Harbor"),
        record("{33333333-3333-3333-3333-333333333333}", ""),
    ];
    let r = scan(&fake, &config());
    assert_eq!(r.findings.len(), 1);
    let f = &r.findings[0];
    assert_eq!(f.app_guess, "Harbor");
    assert!(f
        .protected
        .as_ref()
        .unwrap()
        .contains("Windows Installer keeps"));
    fake.msi = None;
    assert!(scan(&fake, &config()).findings.is_empty());
}

#[test]
fn developer_caches_stand_apart() {
    let mut fake = Fake::new();
    let big = |bytes| FolderFacts {
        bytes,
        files: 3,
        complete: true,
        ..Default::default()
    };
    dirs(&mut fake, r"C:\Users\Ann", &[(".cargo", 1)]);
    dirs(
        &mut fake,
        r"C:\Users\Ann\.cargo",
        &[("registry", 1), ("bin", 1)],
    );
    dirs(
        &mut fake,
        LOCAL,
        &[("npm-cache", 1), ("go-build", 1), ("Yarn", 90)],
    );
    dirs(&mut fake, &format!(r"{LOCAL}\Yarn"), &[("Cache", 90)]);
    for (p, b) in [
        (r"c:\users\ann\.cargo\registry", 900 << 20),
        (r"c:\users\ann\appdata\local\npm-cache", 40 << 20),
        (r"c:\users\ann\appdata\local\go-build", 1000),
    ] {
        fake.facts.insert(p.into(), big(b));
    }
    let r = scan(&fake, &config());
    let caches: Vec<_> = r.findings.iter().filter(|f| f.is_cache()).collect();
    let tools: Vec<_> = caches.iter().map(|f| f.app_guess.as_str()).collect();
    assert_eq!(tools, ["Cargo", "npm"], "go-build is too small to matter");
    for f in &caches {
        assert!(!f.would_preselect && f.protected.is_none());
        assert!(f.verdict.contains("again"), "{}", f.verdict);
        assert_eq!(f.contents, f.size_bytes.map(big));
    }
    // Yarn itself is gone, so its whole folder is a leftover; its cache isn't listed twice.
    let yarn = of(&r, r"C:\Users\Ann\AppData\Local\Yarn").unwrap();
    assert!(!yarn.is_cache());
    assert_eq!(r.findings.len(), 3);
    let s = residue_scan::summary::summarize(&r);
    assert_eq!((s.caches.len(), s.groups.len()), (2, 1));

    // Moved elsewhere through a link: left alone.
    let user = fake.dirs.get_mut(r"c:\users\ann").unwrap();
    user[0].is_link = true;
    let r = scan(&fake, &config());
    assert!(!r.findings.iter().any(|f| f.app_guess == "Cargo"));
}

#[test]
fn an_empty_start_menu_folder_can_be_checked_again() {
    let mut fake = Fake::new();
    let menu = format!(r"{ROAMING}\Microsoft\Windows\Start Menu\Programs");
    dirs(&mut fake, &menu, &[("Harbor", 60)]);
    let path = format!(r"{menu}\Harbor");
    let empty = FolderFacts {
        complete: true,
        ..Default::default()
    };
    fake.facts.insert(path.to_lowercase(), empty.clone());
    let r = scan(&fake, &config());
    let f = of(&r, &path).unwrap();
    // Without this a removal could not tell that it is still the same folder.
    assert_eq!(f.contents, Some(empty));
    assert_eq!(f.size_bytes, Some(0));
}

#[test]
fn without_the_installed_apps_the_scan_stops() {
    let mut fake = Fake::new().run("Harbor", r"D:\Harbor\h.exe");
    dirs(&mut fake, ROAMING, &[("Moor", 60)]);
    fake.no_list = true;
    let mut c = config();
    c.history.record(r"C:\X", "Tern", "2026-01-01", false);
    let (r, history) = scan_with_history(&fake, &c);
    assert_eq!(r.stopped(), Some("denied"));
    assert!(r.findings.is_empty());
    assert_eq!(history, c.history, "what was known stays");
    fake.no_list = false;
    let r = scan(&fake, &config());
    assert_eq!(r.stopped(), None);
    assert_eq!(r.findings.len(), 2);
}

/// Docs: an installed app keeps everything with exactly its name, wherever it is from.
#[test]
fn a_store_app_is_an_installed_app() {
    const ROAMING: &str = r"C:\Users\Ann\AppData\Roaming";
    let mut fake = Fake::new();
    dirs(&mut fake, ROAMING, &[("Zephyrnote", 90), ("Moor", 90)]);
    let found = |fake: &Fake| -> Vec<String> {
        let all = scan(fake, &config()).findings.into_iter();
        all.map(|f| f.target.display()).collect()
    };
    assert_eq!(found(&fake).len(), 2);
    fake.store = vec![StorePackage {
        family: "Quill.Zephyrnote_a1b2".into(),
        name: "Zephyrnote".into(),
        publisher: "Quill".into(),
        ..Default::default()
    }];
    assert_eq!(found(&fake), [format!(r"{ROAMING}\Moor")]);
    fake.store[0].is_framework = true;
    assert_eq!(found(&fake).len(), 2);
}

/// Without it nothing on the PC reaches the network.
#[test]
fn the_folder_of_a_part_of_the_network_stays() {
    const DATA: &str = r"C:\ProgramData";
    let mut fake = Fake::new();
    dirs(&mut fake, DATA, &[("Moor", 90)]);
    assert_eq!(scan(&fake, &config()).findings.len(), 1);
    let file = format!(r"{DATA}\Moor\lsp.dll");
    fake.files.insert(file.to_lowercase(), PathState::Exists);
    fake.network = vec![file];
    assert!(scan(&fake, &config()).findings.is_empty());
}
