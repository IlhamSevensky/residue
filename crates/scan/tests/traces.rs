//! What Windows keeps about an app, and what a name or a path in it does and doesn't prove.

mod common;

use common::pc::*;
use common::*;
use residue_core::app::{AppIdentity, AppRecord, AppSource, RecordItem, RecordOrigin, RecordState};
use residue_core::system::*;
use residue_core::*;
use residue_scan::{review, scan};

const LAYERS: &str = r"Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers";
const SOURCES: &str = r"SYSTEM\CurrentControlSet\Services\EventLog\Application";
const TRACING: &str = r"SOFTWARE\Microsoft\Tracing";
const RULES: &str = residue_core::protect::FIREWALL_RULES;

fn value(hive: Hive, key: &str, name: &str) -> Target {
    Target::RegValue {
        hive,
        view: RegView::Native64,
        key: key.into(),
        name: name.into(),
    }
}

fn key(key: &str) -> Target {
    Target::RegKey {
        hive: Hive::LocalMachine,
        view: RegView::Native64,
        key: key.into(),
    }
}

fn rule(id: &str, app: &str) -> FirewallRule {
    FirewallRule {
        id: id.into(),
        text: format!("v2.33|Action=Allow|Active=TRUE|Dir=In|App={app}|Name={id}|"),
    }
}

fn default_app(name: &str, points: &str) -> RegisteredApp {
    RegisteredApp {
        hive: Hive::LocalMachine,
        view: RegView::Native64,
        key: r"SOFTWARE\RegisteredApplications".into(),
        name: name.into(),
        points: points.into(),
    }
}

fn extension(name: &str, types: &[&str], more: bool) -> ExtensionEntry {
    ExtensionEntry {
        hive: Hive::LocalMachine,
        view: RegView::Native64,
        key: format!(r"SOFTWARE\Classes\{name}"),
        types: types.iter().map(|t| t.to_string()).collect(),
        more,
    }
}

/// How one thing is offered: its class and words.
fn answer<'a>(offered: &'a [Finding], what: &str) -> &'a Finding {
    let mut all = offered.iter();
    all.find(|f| f.target.display() == what)
        .unwrap_or_else(|| panic!("{what} isn't listed: {offered:#?}"))
}

#[test]
fn what_names_the_apps_own_folder_is_the_apps() {
    let mut pc = Pc::new();
    pc.installed("Zephyrnote", "Quillmark Labs", "zephyrnote.exe")
        .installed("Quillmark Sync", "Quillmark Labs", "qsync.exe");
    let exe = format!(r"{PF}\Zephyrnote\zephyrnote.exe");
    let sync = format!(r"{PF}\Quillmark Sync\qsync.exe");
    let beside = format!(r"{PF}\Zephyrnote2\zephyrnote2.exe");
    pc.folder(&format!(r"{PF}\Zephyrnote2"))
        .names(value(Hive::CurrentUser, LAYERS, &exe), &[&exe])
        .names(value(Hive::CurrentUser, LAYERS, &sync), &[&sync])
        .trap(&format!(r"HKCU\{LAYERS} : {sync}"))
        // The path only begins the same way.
        .names(value(Hive::CurrentUser, LAYERS, &beside), &[&beside])
        .names(key(&format!(r"{SOURCES}\Zephyrnote")), &[&exe])
        // Two apps write to this one.
        .names(key(&format!(r"{SOURCES}\Quillmark")), &[&sync, &exe])
        .trap(&format!(r"HKLM\{SOURCES}\Quillmark"));
    pc.f.firewall = vec![rule("Zephyrnote", &exe), rule("Zephyrnote (sync)", &sync)];
    pc.trap(&format!(r"HKLM\{RULES} : Zephyrnote (sync)"));
    let maker = r"SOFTWARE\Quillmark Labs";
    pc.f.default_apps = vec![
        default_app("Zephyrnote", &format!(r"{maker}\Zephyrnote\Capabilities")),
        default_app("Quillmark Sync", &format!(r"{maker}\Sync\Capabilities")),
    ];
    pc.key(&format!(r"{maker}\Sync\Capabilities"), &[])
        .trap(r"HKLM\SOFTWARE\RegisteredApplications : Quillmark Sync");

    let [(offered, all), _] = after(&mut pc, "Zephyrnote", "zephyrnote.exe");
    for (what, words) in [
        (
            format!(r"HKCU\{LAYERS} : {exe}"),
            "Compatibility settings of Zephyrnote.",
        ),
        (
            format!(r"HKLM\{SOURCES}\Zephyrnote"),
            "Lets Zephyrnote write to the Windows event log.",
        ),
        (
            format!(r"HKLM\{RULES} : Zephyrnote"),
            "Firewall rule for Zephyrnote. It has no use unless you install the app again.",
        ),
        (
            r"HKLM\SOFTWARE\RegisteredApplications : Zephyrnote".to_string(),
            "Lists Zephyrnote as a choice in Default apps.",
        ),
    ] {
        let f = answer(&all, &what);
        assert!(has(&offered, &what), "{f:#?}");
        assert_eq!(f.verdict, words);
        // It says whose it is, and it is still never ticked by itself.
        assert_eq!(f.class, EvidenceClass::Strong, "{what}");
        assert!(!f.would_preselect, "{what}");
    }
}

#[test]
fn settings_for_everyone_go_when_they_name_the_apps_folder() {
    let story = |texts: &[&str]| {
        let mut pc = Pc::new();
        pc.installed("Zephyrnote", "Quillmark Labs", "zephyrnote.exe")
            .installed(
                "Zephyrnote Reader",
                "Quillmark Labs",
                "zephyrnotereader.exe",
            )
            .folder(&format!(r"{ROAMING}\Zephyrnote Reader"))
            .key(r"SOFTWARE\Quillmark Labs\Zephyrnote", texts);
        let [(_, all), _] = after(&mut pc, "Zephyrnote", "zephyrnote.exe");
        answer(&all, r"HKLM\SOFTWARE\Quillmark Labs\Zephyrnote").clone()
    };
    let own = format!(r"{PF}\Zephyrnote");
    let f = story(&["Path", &own, "Version", "4.2"]);
    assert_eq!((&f.protected, &f.view_only), (&None, &None), "{f:#?}");
    assert_eq!(f.class, EvidenceClass::Strong);
    let names_it = |e: &Evidence| e.kind == EvidenceKind::PointsToApp;
    assert!(f.evidence.iter().any(names_it), "{f:#?}");

    // Only the name fits, so nothing shows that it isn't another app's.
    let f = story(&["Version", "4.2"]);
    assert!(f.view_only.is_some() && !f.would_preselect, "{f:#?}");
    // Not the folder, but one whose name begins the same way.
    let f = story(&["Path", &format!("{own}2")]);
    assert!(f.view_only.is_some(), "{f:#?}");
    // It leads to an app that is still here as well.
    let reader = format!(r"{PF}\Zephyrnote Reader\zephyrnotereader.exe");
    let f = story(&["Path", &own, "Viewer", &reader]);
    let why = "Points to the folder of Zephyrnote Reader";
    assert_eq!(f.protected.as_deref(), Some(why), "{f:#?}");
}

#[test]
fn what_is_named_after_a_program_goes_while_no_other_has_that_name() {
    let traced = format!(r"{TRACING}\zephyrnote_RASAPI32");
    let reports = format!(r"{LOCAL}\CrashDumps");
    let story = |change: fn(&mut Pc)| {
        let mut pc = Pc::new();
        pc.installed("Zephyrnote", "Quillmark Labs", "zephyrnote.exe")
            .program(&format!(r"{PF}\Zephyrnote\python.exe"))
            .key(&traced, &[])
            // It came along, and other programs here can be called that.
            .key(&format!(r"{TRACING}\python_RASAPI32"), &[])
            .trap(&format!(r"HKLM\{TRACING}\python_RASAPI32"))
            .program(&format!(r"{reports}\zephyrnote.exe.4312.dmp"))
            .program(&format!(r"{reports}\zephyrnote.exe notes.dmp"))
            .trap(&format!(r"{reports}\zephyrnote.exe notes.dmp"));
        change(&mut pc);
        let [(offered, _), _] = after(&mut pc, "Zephyrnote", "zephyrnote.exe");
        [
            format!(r"HKLM\{traced}"),
            format!(r"{reports}\zephyrnote.exe.4312.dmp"),
        ]
        .map(|t| has(&offered, &t))
    };
    assert_eq!(story(|_| {}), [true, true]);
    let copy = |pc: &mut Pc| {
        pc.program(r"D:\Tools\zephyrnote.exe");
        pc.f.running.push(r"D:\Tools\zephyrnote.exe".into());
    };
    assert_eq!(story(copy), [false, false]);
    let windows = |pc: &mut Pc| {
        pc.program(r"C:\Windows\System32\zephyrnote.exe");
    };
    assert_eq!(story(windows), [false, false]);
}

#[test]
fn a_file_extension_goes_when_only_the_app_opened_it() {
    let mut pc = Pc::new();
    pc.installed("Zephyrnote", "Quillmark Labs", "zephyrnote.exe")
        .installed("Quillmark Sync", "Quillmark Labs", "qsync.exe");
    let opens = |exe: &str| format!("\"{exe}\" \"%1\"");
    let own = opens(&format!(r"{PF}\Zephyrnote\zephyrnote.exe"));
    let sync = opens(&format!(r"{PF}\Quillmark Sync\qsync.exe"));
    pc.class("Zephyrnote.Document", &own)
        .class("Zephyrnote.Archive", &own)
        .class("QuillmarkSync.File", &sync);
    let document = "Zephyrnote.Document";
    let mut of_user = extension(".zmix", &["QuillmarkSync.File"], false);
    (of_user.hive, of_user.key) = (Hive::CurrentUser, r"Software\Classes\.zmix".into());
    pc.f.extensions = vec![
        extension(".zeph", &[document], false),
        extension(".zar", &["Zephyrnote.Archive", document], false),
        extension(".zboth", &[document, "QuillmarkSync.File"], false),
        // Something else is in it, such as what kind of file Windows says it is.
        extension(".zdoc", &[document], true),
        // Nothing says who the other type belongs to.
        extension(".zodd", &[document, "Unknown.File"], false),
        extension(".znone", &[], false),
        // The next app that opens these looks there.
        extension(".docx", &[document], false),
        // The user opens it with another app.
        extension(".zmix", &[document], false),
        of_user,
    ];
    let shown = |name: &str| format!(r"HKLM\SOFTWARE\Classes\{name}");
    for e in &pc.f.extensions {
        let key = format!(r"{}\{}", e.hive.short(), e.key).to_lowercase();
        pc.f.keys.push(key);
    }
    for name in [".zboth", ".zdoc", ".zodd", ".znone", ".zmix", ".docx"] {
        pc.trap(&shown(name));
    }
    pc.trap(r"HKCU\Software\Classes\.zmix");

    let [(offered, all), _] = after(&mut pc, "Zephyrnote", "zephyrnote.exe");
    assert!(!all.iter().any(|f| f.target.display() == shown(".docx")));
    for name in [".zeph", ".zar"] {
        let f = answer(&all, &shown(name));
        assert!(has(&offered, &shown(name)), "{f:#?}");
        assert_eq!(f.class, EvidenceClass::Strong);
        assert_eq!(f.verdict, "File extension that only Zephyrnote opened.");
        assert!(!f.would_preselect);
    }
}

/// What an uninstaller did to the extensions says why they stay.
#[test]
fn an_extension_that_changed_says_why_it_stays() {
    let story = |now: ExtensionEntry| {
        let mut pc = Pc::new();
        pc.installed("Zephyrnote", "Quillmark Labs", "zephyrnote.exe");
        let exe = format!(r"{PF}\Zephyrnote\zephyrnote.exe");
        pc.class("Zephyrnote.Document", &format!("\"{exe}\" \"%1\""));
        pc.f.keys.push(r"hklm\software\classes\.zeph".into());
        pc.f.extensions = vec![extension(".zeph", &["Zephyrnote.Document"], false)];
        let config = config();
        let all = residue_scan::apps::installed_apps(&pc.f, &config);
        let mut rec = residue_scan::apps::record_app(&pc.f, &config, &all.apps[0]);
        pc.uninstall("Zephyrnote", "zephyrnote.exe");
        pc.f.extensions = vec![now];
        rec.state = RecordState::Gone {
            without_uninstaller: false,
        };
        let found = review::leftovers(&pc.f, &config, &rec);
        let f = answer(&found, r"HKLM\SOFTWARE\Classes\.zeph");
        f.protected.clone().unwrap_or_default()
    };
    let emptied = story(extension(".zeph", &[], false));
    assert!(emptied.contains("uninstaller has emptied it"), "{emptied}");
    let taken = story(extension(".zeph", &["Orbit.File"], false));
    assert!(taken.starts_with("Something else uses"), "{taken}");
}

#[test]
fn a_changed_record_leads_to_nothing_of_others() {
    let mut pc = Pc::new();
    pc.installed("Quillmark Sync", "Quillmark Labs", "qsync.exe");
    let theirs = format!(r"{PF}\Quillmark Sync\qsync.exe");
    let setting = value(Hive::LocalMachine, LAYERS, &theirs);
    pc.names(setting.clone(), &[&theirs])
        .key(r"SOFTWARE\Zephyrnote", &[&theirs]);
    pc.f.firewall = vec![rule("Sync", &theirs)];
    pc.class("QuillmarkSync.File", &format!("\"{theirs}\" \"%1\""));
    pc.f.extensions = vec![extension(".qsync", &["QuillmarkSync.File"], false)];
    // It says that the app was in the folder of all programs, and in that of another app.
    for home in [PF.to_string(), format!(r"{PF}\Quillmark Sync")] {
        let app = AppIdentity {
            id: "HKLM:64:Zephyrnote".into(),
            name: "Zephyrnote".into(),
            publisher: String::new(),
            version: String::new(),
            source: AppSource::Classic,
            all_users: true,
        };
        let mut rec = AppRecord::new(app, RecordOrigin::BeforeUninstall, String::new());
        rec.state = RecordState::Gone {
            without_uninstaller: false,
        };
        let mut say = |target: Target, kind| {
            rec.add(RecordItem {
                doubted: false,
                target,
                evidence: vec![Evidence::new(kind, "")],
                used_by: vec![],
                contents: None,
            });
        };
        say(Target::Folder { path: home }, EvidenceKind::InstallFolder);
        // Also that the other app's line in Windows' list is this one's.
        let line = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\QuillmarkSync";
        say(key(line), EvidenceKind::UninstallEntry);
        say(setting.clone(), EvidenceKind::PointsToApp);
        let sync = value(Hive::LocalMachine, RULES, "Sync");
        say(sync, EvidenceKind::PointsToApp);
        say(key(r"SOFTWARE\Zephyrnote"), EvidenceKind::PointsToApp);
        for class in ["QuillmarkSync.File", ".qsync"] {
            let class = format!(r"SOFTWARE\Classes\{class}");
            say(key(&class), EvidenceKind::PointsToApp);
        }
        say(
            key(&format!(r"{SOURCES}\Sync")),
            EvidenceKind::NamedAfterProgram,
        );
        let found = review::leftovers(&pc.f, &config(), &rec);
        assert!(!found.is_empty());
        assert_eq!(offered(&found), [], "{found:#?}");
    }
}

#[test]
fn a_scan_lists_what_windows_keeps_about_programs_that_are_gone() {
    let mut pc = Pc::new();
    let gone = r"C:\Games\Tidefall\tidefall.exe";
    let here = r"C:\Games\Saltmarsh\saltmarsh.exe";
    let unplugged = r"X:\Games\Tidefall\tidefall.exe";
    pc.program(here);
    for exe in [gone, here, unplugged] {
        pc.names(value(Hive::CurrentUser, LAYERS, exe), &[exe]);
    }
    pc.names(key(&format!(r"{SOURCES}\Tidefall")), &[gone])
        .names(key(&format!(r"{SOURCES}\Both")), &[gone, here])
        .key(r"SOFTWARE\Saltmarsh\Capabilities", &[])
        .key(r"SOFTWARE\WOW6432Node\Brinewell\Capabilities", &[]);
    pc.f.default_apps = vec![
        default_app("Tidefall", r"SOFTWARE\Tidefall\Capabilities"),
        default_app("Saltmarsh", r"Software\Saltmarsh\Capabilities"),
        // A 32-bit app writes the short path, and Windows keeps its key elsewhere.
        default_app("Brinewell", r"Software\Brinewell\Capabilities"),
        default_app("Odd", ""),
    ];
    let report = scan(&pc.f, &config());
    let mut found: Vec<_> = offered(&report.findings);
    found.retain(|(t, ..)| t.starts_with("HK"));
    found.sort_by(|a, b| a.0.cmp(&b.0));
    let likely = |t: String| (t, false, EvidenceClass::Strong);
    assert_eq!(
        found,
        [
            likely(format!(r"HKCU\{LAYERS} : {gone}")),
            likely(r"HKLM\SOFTWARE\RegisteredApplications : Tidefall".into()),
            likely(format!(r"HKLM\{SOURCES}\Tidefall")),
        ]
    );
}

/// The key of the maker, or of something that many apps write to, holds more than what the
/// removed app wrote.
#[test]
fn settings_for_everyone_stay_when_others_are_in_them() {
    let own = format!(r"{PF}\Zephyrnote\zephyrnote.exe");
    let answer_for = |made: &str, texts: &[&str], more: &dyn Fn(&mut Pc)| {
        let mut pc = Pc::new();
        pc.installed("Zephyrnote", "Quillmark Labs", "zephyrnote.exe")
            .key(made, texts);
        pc.program(r"C:\Windows\System32\inkwell.dll");
        pc.made.push(key(made));
        more(&mut pc);
        let [(_, all), _] = after(&mut pc, "Zephyrnote", "zephyrnote.exe");
        let shown = format!(r"HKLM\{made}");
        let f = all.iter().find(|f| f.target.display() == shown).cloned();
        f.map(|f| f.protected.is_none() && f.view_only.is_none())
    };
    let maker = r"SOFTWARE\Quillmark Labs";
    assert_eq!(answer_for(maker, &["Path", &own], &|_| {}), Some(true));
    // Another app of the maker is there. Its settings may be in it, and name nothing.
    let sync = |pc: &mut Pc| {
        pc.installed("Quillmark Sync", "Quillmark Labs", "qsync.exe");
    };
    assert_ne!(answer_for(maker, &["Path", &own], &sync), Some(true));
    // Nothing but the app's own key is in it.
    let holds = |pc: &mut Pc, keys: &[&str]| {
        let keys = keys.iter().map(|k| k.to_string()).collect();
        let at = r"HKLM\SOFTWARE\Quillmark Labs".to_lowercase();
        pc.f.only_keys.insert(at, keys);
        sync(pc);
    };
    let alone = answer_for(maker, &["Path", &own], &|pc| holds(pc, &["Zephyrnote"]));
    assert_eq!(alone, Some(true));
    let both = |pc: &mut Pc| holds(pc, &["Zephyrnote", "Sync"]);
    assert_ne!(answer_for(maker, &["Path", &own], &both), Some(true));
    // A list that parts of Windows are in as well.
    let list = r"SOFTWARE\Inkwell\Drivers";
    assert_eq!(answer_for(list, &["Zephyrnote", &own], &|_| {}), Some(true));
    let texts = [
        "Zephyrnote",
        &own,
        "Standard",
        r"C:\Windows\System32\inkwell.dll",
    ];
    assert_ne!(answer_for(list, &texts, &|_| {}), Some(true));
    // Names that Windows and drivers use themselves.
    for shared in [r"SOFTWARE\ODBC\ODBCINST.INI", r"SOFTWARE\Khronos\Vulkan"] {
        assert_ne!(
            answer_for(shared, &["x", &own], &|_| {}),
            Some(true),
            "{shared}"
        );
    }
}
