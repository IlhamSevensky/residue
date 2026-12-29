//! Detector tests against a fake machine. They run on any OS.

use residue_core::system::*;
use residue_core::*;
use residue_scan::{scan, scan_with_history, ScanConfig};

mod common;
use common::{config, Fake};

#[test]
fn broken_run_value_is_proof() {
    let fake = Fake::new().run(
        "OrbitcastTray",
        r#""C:\Program Files\Orbitcast\tray.exe" /min"#,
    );
    let r = scan(&fake, &config());
    assert_eq!(r.findings.len(), 1);
    let f = &r.findings[0];
    assert_eq!(f.class, EvidenceClass::Proof);
    assert!(f.would_preselect);
    assert_eq!(f.app_guess, "OrbitcastTray");
    assert_eq!(f.id, "f-0001");
}

#[test]
fn existing_unreadable_or_not_fixed_gives_nothing() {
    let fake = Fake::new()
        .exists(r"C:\Tools\ok.exe")
        .unreadable(r"C:\Locked\x.exe")
        .run("Ok", r"C:\Tools\ok.exe")
        .run("Locked", r"C:\Locked\x.exe")
        .run("Usb", r"E:\Portable\x.exe")
        .run("Share", r"N:\Apps\x.exe")
        .run("Gone drive", r"Z:\x.exe")
        .run("Bare", "x.exe --tray")
        .run("Unknown var", r"%Nope%\x.exe");
    let r = scan(&fake, &config());
    assert!(r.findings.is_empty(), "{:#?}", r.findings);
}

#[test]
fn program_files_variable_also_checks_the_x86_folder() {
    let fake = Fake::new()
        .exists(r"C:\Program Files (x86)\Tern\tern.exe")
        .run("Tern", r"%ProgramFiles%\Tern\tern.exe")
        .run("Gone", r"%ProgramFiles%\Gone\gone.exe");
    let r = scan(&fake, &config());
    let names: Vec<_> = r.findings.iter().map(|f| f.app_guess.as_str()).collect();
    assert_eq!(names, vec!["Gone"]);
}

#[test]
fn run_value_into_windows_folder_is_protected() {
    let fake = Fake::new().run("Old", r"%SystemRoot%\oldhelper.exe");
    let r = scan(&fake, &config());
    assert_eq!(r.findings.len(), 1);
    assert!(r.findings[0].protected.is_some());
    assert!(!r.findings[0].would_preselect);
}

fn entry(name: &str, uninstall: &str, location: &str) -> UninstallEntry {
    UninstallEntry {
        hive: Some(Hive::LocalMachine),
        view: Some(RegView::Native64),
        key: format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{name}"),
        key_name: name.into(),
        display_name: format!("{name} 1.2.3"),
        uninstall_string: uninstall.into(),
        install_location: location.into(),
        ..Default::default()
    }
}

#[test]
fn uninstall_entry_rules() {
    let mut fake = Fake::new().exists(r"D:\Apps\Kept");
    fake.uninstall = vec![
        // Uninstaller and folder gone: proof.
        entry(
            "Quillmark",
            r"D:\Apps\Quillmark\unins000.exe",
            r"D:\Apps\Quillmark",
        ),
        // Uninstaller gone but folder still there: not proof.
        entry("Kept", r"D:\Apps\Kept\unins000.exe", r"D:\Apps\Kept"),
        // MSI product still registered: not proof.
        entry(
            "Live",
            "MsiExec.exe /X{11111111-1111-1111-1111-111111111111}",
            "",
        ),
        // MSI product gone: proof.
        entry(
            "DeadMsi",
            "MsiExec.exe /X{22222222-2222-2222-2222-222222222222}",
            "",
        ),
    ];
    let mut upd = entry("Update", r"D:\Apps\Upd\x.exe", "");
    upd.is_update = true;
    fake.uninstall.push(upd);
    let r = scan(&fake, &config());
    let mut names: Vec<_> = r.findings.iter().map(|f| f.app_guess.clone()).collect();
    names.sort();
    assert_eq!(names, vec!["DeadMsi", "Quillmark"]);
    assert!(r.findings.iter().all(|f| f.would_preselect));
}

#[test]
fn msi_unreadable_means_no_msi_findings() {
    let mut fake = Fake::new();
    fake.msi = None;
    fake.uninstall = vec![entry(
        "DeadMsi",
        "MsiExec.exe /X{22222222-2222-2222-2222-222222222222}",
        "",
    )];
    let r = scan(&fake, &config());
    assert!(r.findings.is_empty());
    assert!(r
        .coverage
        .iter()
        .any(|c| c.source == "msi_products" && c.status == CoverageStatus::Skipped));
}

#[test]
fn services() {
    let mut fake = Fake::new().exists(r"C:\Windows\System32\svchost.exe");
    fake.services = vec![
        ServiceEntry {
            name: "KestrelUpdateSvc".into(),
            display_name: "Kestrel Updater".into(),
            image_path: r#""D:\Kestrel\upd.exe" -s"#.into(),
            ..Default::default()
        },
        ServiceEntry {
            name: "OldDriver".into(),
            image_path: r"D:\Drv\x.sys".into(),
            is_driver: true,
            ..Default::default()
        },
        ServiceEntry {
            name: "HostedGone".into(),
            image_path: r"%SystemRoot%\System32\svchost.exe -k netsvcs".into(),
            service_dll: r"D:\Vendor\svc.dll".into(),
            ..Default::default()
        },
        ServiceEntry {
            name: "WinFeature".into(),
            image_path: r"%SystemRoot%\System32\gone.exe".into(),
            ..Default::default()
        },
        // Windows keeps this one there, and takes it away for a while.
        ServiceEntry {
            name: "WinGuard".into(),
            image_path: r#""C:\Program Files\Windows Defender\gone.exe""#.into(),
            ..Default::default()
        },
    ];
    let r = scan(&fake, &config());
    let by = |n: &str| {
        r.findings
            .iter()
            .find(|f| matches!(&f.target, Target::Service { name } if name == n))
    };
    assert!(by("KestrelUpdateSvc").unwrap().would_preselect);
    assert_eq!(by("KestrelUpdateSvc").unwrap().app_guess, "Kestrel Updater");
    assert!(by("HostedGone").is_some());
    assert!(by("OldDriver").is_none());
    assert!(by("WinFeature").unwrap().protected.is_some());
    assert!(by("WinGuard").unwrap().protected.is_some());
}

#[test]
fn report_serializes_to_the_documented_shape() {
    let fake = Fake::new().run("X", r"D:\Gone\x.exe");
    let r = scan(&fake, &config());
    let v: serde_json::Value = serde_json::to_value(&r).unwrap();
    assert_eq!(v["schema_version"], 1);
    assert_eq!(v["findings"][0]["class"], "proof");
    assert_eq!(v["findings"][0]["target"]["kind"], "reg_value");
    assert_eq!(v["findings"][0]["target"]["hive"], "HKCU");
}

fn lnk(path: &str, place: ShortcutPlace, target: &str, msi: Option<&str>) -> ShortcutEntry {
    ShortcutEntry {
        path: path.into(),
        place,
        target: target.into(),
        msi_product: msi.map(Into::into),
        given: Vec::new(),
        folder: String::new(),
    }
}

#[test]
fn shortcuts() {
    let start = r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs";
    let mut f = Fake::new()
        .exists(r"C:\Program Files\Kept\kept.exe")
        .exists(r"C:\Program Files (x86)\Old32\app.exe");
    f.msi = Some(vec!["{11111111-1111-1111-1111-111111111111}".into()]);
    f.shortcuts = vec![
        // Target gone: proof.
        lnk(
            &format!(r"{start}\Gone App.lnk"),
            ShortcutPlace::StartMenu,
            r"C:\Program Files\Gone\gone.exe",
            None,
        ),
        // Target exists: nothing.
        lnk(
            &format!(r"{start}\Kept.lnk"),
            ShortcutPlace::StartMenu,
            r"C:\Program Files\Kept\kept.exe",
            None,
        ),
        // %ProgramFiles% target that lives in the x86 folder: nothing.
        lnk(
            r"C:\Users\Ann\Desktop\Old32.lnk",
            ShortcutPlace::Desktop,
            r"%ProgramFiles%\Old32\app.exe",
            None,
        ),
        // Not a file (Control Panel item): nothing.
        lnk(
            r"C:\Users\Ann\Desktop\Printers.lnk",
            ShortcutPlace::Desktop,
            "",
            None,
        ),
        // Unknown variable or removable drive: can't judge.
        lnk(
            r"C:\Users\Ann\Desktop\Var.lnk",
            ShortcutPlace::Desktop,
            r"%NOPE%\x.exe",
            None,
        ),
        lnk(
            r"C:\Users\Ann\Desktop\Usb.lnk",
            ShortcutPlace::Desktop,
            r"E:\tool.exe",
            None,
        ),
        // Startup shortcut to a gone program: proof with the startup verdict.
        lnk(
            r"C:\Users\Ann\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Startup\Tray.lnk",
            ShortcutPlace::Startup,
            r"D:\Tools\tray.exe",
            None,
        ),
        // Advertised shortcuts: registered product gives nothing, unknown product is proof.
        lnk(
            &format!(r"{start}\Registered.lnk"),
            ShortcutPlace::StartMenu,
            "",
            Some("{11111111-1111-1111-1111-111111111111}"),
        ),
        lnk(
            &format!(r"{start}\Unregistered.lnk"),
            ShortcutPlace::StartMenu,
            "",
            Some("{22222222-2222-2222-2222-222222222222}"),
        ),
        // Into the Windows folder: shown but protected.
        lnk(
            &format!(r"{start}\Old Feature.lnk"),
            ShortcutPlace::StartMenu,
            r"C:\Windows\oldfeature.exe",
            None,
        ),
    ];
    let r = scan(&f, &config());
    let names: Vec<&str> = r.findings.iter().map(|x| x.app_guess.as_str()).collect();
    assert_eq!(r.findings.len(), 4, "{names:?}");
    for want in ["Gone App", "Tray", "Unregistered", "Old Feature"] {
        assert!(names.contains(&want), "{want} missing from {names:?}");
    }
    let tray = r.findings.iter().find(|x| x.app_guess == "Tray").unwrap();
    assert!(tray.verdict.starts_with("Startup shortcut"));
    assert!(tray.would_preselect);
    let old = r
        .findings
        .iter()
        .find(|x| x.app_guess == "Old Feature")
        .unwrap();
    assert!(old.protected.is_some());
    assert!(!old.would_preselect);
}

fn task(path: &str, programs: &[&str], other: usize) -> TaskEntry {
    TaskEntry {
        mine: true,
        path: path.into(),
        programs: programs.iter().map(|p| p.to_string()).collect(),
        other_actions: other,
        theirs: false,
    }
}

#[test]
fn scheduled_tasks() {
    let mut f = Fake::new().exists(r"C:\Program Files\Kept\kept.exe");
    f.tasks = vec![
        // Every program gone: proof.
        task(
            r"\OldVendor UpdateTask",
            &[r#""C:\Program Files\OldVendor\update.exe""#],
            0,
        ),
        // One of two programs still there: nothing.
        task(
            r"\Mixed",
            &[r"D:\gone.exe", r"C:\Program Files\Kept\kept.exe"],
            0,
        ),
        // A COM handler action we can't check: nothing.
        task(r"\WithHandler", &[r"D:\gone.exe"], 1),
        // Only COM handlers, or a bare program name: nothing.
        task(r"\HandlerOnly", &[], 1),
        task(r"\Bare", &["cmd.exe"], 0),
        // Under \Microsoft: shown but protected.
        task(r"\Microsoft\Windows\OldThing", &[r"D:\old.exe"], 0),
    ];
    let r = scan(&f, &config());
    let paths: Vec<String> = r.findings.iter().map(|x| x.target.display()).collect();
    assert_eq!(r.findings.len(), 2, "{paths:?}");
    let old = r
        .findings
        .iter()
        .find(|x| x.app_guess == "OldVendor UpdateTask")
        .unwrap();
    assert!(old.would_preselect);
    let ms = r
        .findings
        .iter()
        .find(|x| x.app_guess == "OldThing")
        .unwrap();
    assert!(ms.protected.is_some() && !ms.would_preselect);
}

const APP_PATHS: &str = r"Software\Microsoft\Windows\CurrentVersion\App Paths";
const SHARED: &str = r"Software\Microsoft\Windows\CurrentVersion\SharedDLLs";

fn app_path(exe: &str, path: &str) -> AppPathEntry {
    AppPathEntry {
        hive: Hive::LocalMachine,
        view: RegView::Native64,
        key: format!(r"{APP_PATHS}\{exe}"),
        exe_name: exe.into(),
        path: path.into(),
    }
}

fn shared(path: &str) -> SharedDllEntry {
    SharedDllEntry {
        hive: Hive::LocalMachine,
        view: RegView::Native64,
        key: SHARED.into(),
        path: path.into(),
    }
}

#[test]
fn app_paths_and_shared_dlls() {
    let mut f = Fake::new().exists(r"C:\Program Files\Kept\kept.exe");
    f.app_paths = vec![
        app_path("gone.exe", r"C:\Program Files\Gone\gone.exe"),
        app_path("quoted.exe", r#""D:\Apps\quoted.exe""#),
        app_path("kept.exe", r"C:\Program Files\Kept\kept.exe"),
        app_path("empty.exe", ""),
        app_path("usb.exe", r"E:\usb.exe"),
        app_path("setup.exe", r"C:\Program Files\Orbitcast\setup.exe"),
    ];
    f.shared = vec![
        shared(r"C:\Program Files\Gone\gone.dll"),
        shared(r"C:\Program Files\Kept\kept.exe"),
        shared(r"C:\Windows\System32\oldthing.dll"),
    ];
    let r = scan(&f, &config());
    let shown: Vec<String> = r.findings.iter().map(|x| x.target.display()).collect();
    assert_eq!(r.findings.len(), 5, "{shown:?}");
    // A generic program name is named after its folder.
    for want in ["gone", "quoted", "Orbitcast"] {
        let x = r
            .findings
            .iter()
            .find(|x| x.app_guess == want && matches!(x.target, Target::RegKey { .. }))
            .unwrap();
        assert!(x.would_preselect && x.protected.is_none(), "{want}");
    }
    let dll = r
        .findings
        .iter()
        .find(|x| x.app_guess == "gone" && matches!(x.target, Target::RegValue { .. }))
        .unwrap();
    assert!(dll.would_preselect && dll.protected.is_none());
    let sys = r
        .findings
        .iter()
        .find(|x| x.app_guess == "oldthing")
        .unwrap();
    assert!(sys.protected.is_some() && !sys.would_preselect);
}

fn dir(root: &str, name: &str, link: bool) -> DirEntry {
    DirEntry {
        path: format!(r"{root}\{name}"),
        name: name.into(),
        is_link: link,
    }
}

#[test]
fn unclaimed_folders_store_data_and_user_keys() {
    let pf = r"C:\Program Files";
    let roaming = r"C:\Users\Ann\AppData\Roaming";
    let local = r"C:\Users\Ann\AppData\Local";
    let mut f = Fake::new()
        .exists(r"C:\Program Files\Live Tool\uninstall.exe")
        .exists(r"C:\Program Files\Bright\bright.exe");
    f.uninstall = vec![UninstallEntry {
        hive: Some(Hive::LocalMachine),
        view: Some(RegView::Native64),
        key: r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\LiveTool".into(),
        key_name: "LiveTool".into(),
        display_name: "Live Tool 2.1".into(),
        publisher: "Acme Software, Inc.".into(),
        uninstall_string: r"C:\Program Files\Live Tool\uninstall.exe".into(),
        ..Default::default()
    }];
    f.services = vec![ServiceEntry {
        name: "bright".into(),
        display_name: "Bright Service".into(),
        image_path: r"C:\Program Files\Bright\bright.exe".into(),
        ..Default::default()
    }];
    f.idle
        .insert(format!(r"{pf}\Old Editor").to_lowercase(), 800);
    f.dirs.insert(
        pf.to_lowercase(),
        vec![
            dir(pf, "Live Tool", false),    // holds the uninstaller: claimed
            dir(pf, "Bright", false),       // holds a service: claimed
            dir(pf, "Common Files", false), // Windows' own
            dir(pf, "Old Editor", false),   // unclaimed and untouched
            dir(pf, "Linked", true),        // a junction: never offered
        ],
    );
    f.idle
        .insert(format!(r"{roaming}\GoneChat").to_lowercase(), 10);
    f.dirs.insert(
        roaming.to_lowercase(),
        vec![
            dir(roaming, "Acme", false), // publisher name: claimed
            dir(roaming, "GoneChat", false),
        ],
    );
    f.dirs.insert(
        format!(r"{local}\Packages").to_lowercase(),
        vec![
            dir(&format!(r"{local}\Packages"), "Vendor.Kept_abc123", false),
            dir(&format!(r"{local}\Packages"), "Vendor.Gone_def456", false),
        ],
    );
    f.families = vec!["Vendor.Kept_abc123".into()];
    f.user_keys = vec![
        "Acme".into(),
        "Microsoft".into(),
        "OldVendor".into(),
        "Classes".into(),
    ];
    let r = scan(&f, &config());
    let weak: Vec<(String, String)> = r
        .findings
        .iter()
        .filter(|x| x.class == EvidenceClass::Weak)
        .map(|x| (x.app_guess.clone(), x.target.display()))
        .collect();
    let names: Vec<&str> = weak.iter().map(|w| w.0.as_str()).collect();
    assert_eq!(names.len(), 4, "{weak:?}");
    for want in ["Old Editor", "GoneChat", "Vendor.Gone", "OldVendor"] {
        assert!(names.contains(&want), "{want} missing from {weak:?}");
    }
    for x in r.findings.iter().filter(|x| x.class == EvidenceClass::Weak) {
        assert!(!x.would_preselect, "weak findings are never preselected");
        assert!(x.protected.is_none(), "{:?}", x.protected);
    }
    let old = r
        .findings
        .iter()
        .find(|x| x.app_guess == "Old Editor")
        .unwrap();
    assert!(
        old.score
            > r.findings
                .iter()
                .find(|x| x.app_guess == "GoneChat")
                .unwrap()
                .score
    );
    assert_eq!(old.size_bytes, Some(1024));
}

#[test]
fn owner_history_turns_a_folder_of_an_uninstalled_app_into_check_first() {
    let roaming = r"C:\Users\Ann\AppData\Roaming";
    let folder = format!(r"{roaming}\Pixelforge");
    let app = UninstallEntry {
        hive: Some(Hive::CurrentUser),
        view: Some(RegView::Native64),
        key: r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Pixelforge".into(),
        key_name: "Pixelforge".into(),
        display_name: "Pixelforge 3.0".into(),
        publisher: "Nimbus Labs".into(),
        ..Default::default()
    };
    let mut f = Fake::new().exists(&folder);
    f.dirs.insert(
        roaming.to_lowercase(),
        vec![dir(roaming, "Pixelforge", false)],
    );

    // First scan: the app is installed and its name claims the folder.
    f.uninstall = vec![app];
    let (r1, h1) = scan_with_history(&f, &config());
    assert!(r1.findings.iter().all(|x| x.app_guess != "Pixelforge"));
    assert_eq!(h1.owner_of(&folder).unwrap().app, "Pixelforge");

    // Second scan: the app was uninstalled, the folder stayed.
    f.uninstall.clear();
    let cfg = ScanConfig {
        history: h1,
        ..config()
    };
    let (r2, h2) = scan_with_history(&f, &cfg);
    let x = r2
        .findings
        .iter()
        .find(|x| x.target.display() == folder)
        .unwrap();
    assert_eq!(x.class, EvidenceClass::Strong);
    assert_eq!(x.app_guess, "Pixelforge");
    assert!(!x.would_preselect);
    assert!(x
        .evidence
        .iter()
        .any(|e| e.kind == EvidenceKind::OwnerUninstalled));
    // Still remembered for later scans.
    assert!(h2.owner_of(&folder).is_some());
}

#[test]
fn a_forged_owner_history_cannot_raise_a_folders_verdict() {
    // A program of the person's can write the history file. If an unsealed (untrusted) history
    // could raise a folder to "Likely leftover" under a made-up gone app, it could lure the
    // person into removing a folder they wanted to keep. An untrusted history is only a hint.
    let roaming = r"C:\Users\Ann\AppData\Roaming";
    let folder = format!(r"{roaming}\SharedData");
    let mut f = Fake::new().exists(&folder);
    f.dirs.insert(
        roaming.to_lowercase(),
        vec![dir(roaming, "SharedData", false)],
    );
    f.uninstall.clear();

    // A forged history, as a program could write it: it was never sealed, so `trusted` is off.
    let mut forged = residue_core::history::OwnerHistory::new();
    forged.record(&folder, "Phantom Suite", "2026-12-01", false);
    assert!(!forged.trusted);
    let cfg = ScanConfig {
        history: forged,
        ..config()
    };
    let r = scan(&f, &cfg);
    if let Some(x) = r.findings.iter().find(|x| x.target.display() == folder) {
        assert_ne!(
            x.class,
            EvidenceClass::Strong,
            "forged history raised the class"
        );
        assert_ne!(x.app_guess, "Phantom Suite", "forged app name was shown");
        assert!(
            !x.evidence
                .iter()
                .any(|e| e.kind == EvidenceKind::OwnerUninstalled),
            "forged history was treated as a real owner"
        );
        assert!(!x.would_preselect);
    }
}

fn open_with(exe: &str, commands: &[&str]) -> OpenWithEntry {
    OpenWithEntry {
        hive: Hive::CurrentUser,
        view: RegView::Native64,
        key: format!(r"Software\Classes\Applications\{exe}"),
        exe_name: exe.into(),
        commands: commands.iter().map(|c| c.to_string()).collect(),
    }
}

#[test]
fn open_with_entries() {
    let mut f = Fake::new().exists(r"C:\Program Files\Kept\kept.exe");
    f.open_with = vec![
        open_with("oldview.exe", &[r#""D:\Apps\OldView\oldview.exe" "%1""#]),
        open_with("kept.exe", &[r#""C:\Program Files\Kept\kept.exe" "%1""#]),
        open_with(
            "mixed.exe",
            &[
                r#""D:\gone.exe" "%1""#,
                r#""C:\Program Files\Kept\kept.exe" "%1""#,
            ],
        ),
        open_with("noverb.exe", &[]),
        open_with("viascript.exe", &[r#"cmd /c "D:\gone.exe""#]),
    ];
    let r = scan(&f, &config());
    let shown: Vec<String> = r.findings.iter().map(|x| x.target.display()).collect();
    assert_eq!(r.findings.len(), 1, "{shown:?}");
    let x = &r.findings[0];
    assert_eq!(x.app_guess, "oldview");
    assert!(
        x.would_preselect && x.protected.is_none(),
        "{:?}",
        x.protected
    );
}

#[test]
fn file_types_and_fonts() {
    let mut f = Fake::new().exists(r"C:\Program Files\Kept\kept.exe");
    let ft = |name: &str, cmd: &str| ProgIdEntry {
        key: format!(r"Software\Classes\{name}"),
        name: name.into(),
        commands: vec![cmd.into()],
    };
    f.file_types = vec![
        ft("OldView.Image", r#""D:\Apps\OldView\oldview.exe" "%1""#),
        ft("Kept.Doc", r#""C:\Program Files\Kept\kept.exe" "%1""#),
        ft("CLSID", r#""D:\gone.exe""#), // Windows' own key: protected
    ];
    let font = |name: &str, file: &str| FontEntry {
        hive: Hive::CurrentUser,
        view: RegView::Native64,
        key: r"Software\Microsoft\Windows NT\CurrentVersion\Fonts".into(),
        name: name.into(),
        file: file.into(),
    };
    f.fonts = vec![
        font(
            "Gone Sans (TrueType)",
            r"C:\Users\Ann\AppData\Local\Microsoft\Windows\Fonts\GoneSans.ttf",
        ),
        font("Arial (TrueType)", "arial.ttf"),
    ];
    let r = scan(&f, &config());
    let shown: Vec<String> = r.findings.iter().map(|x| x.target.display()).collect();
    assert_eq!(r.findings.len(), 3, "{shown:?}");
    let ft = r
        .findings
        .iter()
        .find(|x| x.target.display().ends_with("OldView.Image"))
        .unwrap();
    assert_eq!(ft.class, EvidenceClass::Strong);
    assert!(ft.protected.is_none() && !ft.would_preselect);
    let clsid = r
        .findings
        .iter()
        .find(|x| x.target.display().ends_with("CLSID"))
        .unwrap();
    assert!(clsid.protected.is_some());
    let font = r
        .findings
        .iter()
        .find(|x| x.app_guess.starts_with("Gone Sans"))
        .unwrap();
    assert!(
        font.would_preselect && font.protected.is_none(),
        "{:?}",
        font.protected
    );
}

#[test]
fn installed_games_and_programs_claim_their_data_folders() {
    let roaming = r"C:\Users\Ann\AppData\Roaming";
    let local = r"C:\Users\Ann\AppData\Local";
    let steam = r"C:\Program Files (x86)\Steam";
    let mut f = Fake::new()
        .exists(r"C:\Program Files (x86)\Steam\uninstall.exe")
        .exists(r"C:\Program Files\Orbitcast\uninstall.exe");
    let mut steam_entry = entry(
        "Steam",
        r"C:\Program Files (x86)\Steam\uninstall.exe",
        steam,
    );
    steam_entry.display_name = "Steam".into();
    f.uninstall = vec![
        steam_entry,
        entry(
            "Orbitcast Studio",
            r"C:\Program Files\Orbitcast\uninstall.exe",
            r"C:\Program Files\Orbitcast",
        ),
    ];
    // Steam's library list points to a second library with one game.
    f.texts.insert(
        format!(r"{steam}\steamapps\libraryfolders.vdf").to_lowercase(),
        "\"libraryfolders\"\n{\n \"0\" { \"path\" \"C:\\\\Program Files (x86)\\\\Steam\" }\n \"1\" { \"path\" \"D:\\\\SteamLibrary\" }\n}".into(),
    );
    f.file_names.insert(
        r"d:\steamlibrary\steamapps".into(),
        vec!["appmanifest_123.acf".into(), "libraryfolders.vdf".into()],
    );
    f.texts.insert(
        r"d:\steamlibrary\steamapps\appmanifest_123.acf".into(),
        "\"AppState\" { \"appid\" \"123\" \"name\" \"Quiet River\" \"installdir\" \"QuietRiverGame\" }".into(),
    );
    // Orbitcast's program is called orbit.exe; its data folder is "orbit".
    f.file_names.insert(
        r"c:\program files\orbitcast".into(),
        vec![
            "orbit.exe".into(),
            "uninstall.exe".into(),
            "readme.txt".into(),
        ],
    );
    f.idle
        .insert(format!(r"{roaming}\Gone Tool").to_lowercase(), 3);
    f.dirs.insert(
        roaming.to_lowercase(),
        vec![
            dir(roaming, "QuietRiverGame", false),
            dir(roaming, "orbit", false),
            dir(roaming, "Gone Tool", false),
            dir(roaming, "CEF", false),
        ],
    );
    f.dirs.insert(
        format!(r"{local}\Packages").to_lowercase(),
        vec![dir(
            &format!(r"{local}\Packages"),
            "windows_ie_ac_001",
            false,
        )],
    );
    f.user_keys = vec!["Edge".into(), "QtProject".into()];
    let r = scan(&f, &config());
    let find = |name: &str| r.findings.iter().find(|x| x.app_guess == name);
    assert!(
        find("QuietRiverGame").is_none(),
        "Steam game's folder is in use"
    );
    assert!(
        find("orbit").is_none(),
        "folder named after an installed program"
    );
    let gone = find("Gone Tool").expect("still listed when changed recently");
    assert!(gone
        .evidence
        .iter()
        .any(|e| e.kind == EvidenceKind::RecentlyChanged));
    assert!(gone.verdict.contains("saved games"));
    for name in ["CEF", "windows", "Edge", "QtProject"] {
        let x = find(name).unwrap_or_else(|| panic!("{name} shown"));
        assert!(x.protected.is_some() && !x.would_preselect, "{name}");
    }
}

#[test]
fn running_and_remembered_programs_claim_their_folders() {
    let local = r"C:\Users\Ann\AppData\Local";
    let roaming = r"C:\Users\Ann\AppData\Roaming";
    let mut f = Fake::new()
        .exists(r"D:\Portable\Notely\notely.exe")
        .exists(r"C:\Users\Ann\Downloads\GoneChatSetup.exe");
    f.running = vec![
        format!(r"{local}\Quiet Game\bin\play.exe"),
        r"C:\Windows\System32\svchost.exe".into(),
    ];
    f.remembered = vec![
        r"D:\Portable\Notely\notely.exe".into(),
        // Its installer is still in Downloads; the app is not.
        r"C:\Users\Ann\Downloads\GoneChatSetup.exe".into(),
        // Started once, deleted since.
        r"C:\Old\faded.exe".into(),
    ];
    f.dirs.insert(
        local.to_lowercase(),
        vec![dir(local, "Quiet Game", false), dir(local, "Faded", false)],
    );
    f.dirs.insert(
        roaming.to_lowercase(),
        vec![
            dir(roaming, "Notely", false),
            dir(roaming, "GoneChat", false),
        ],
    );
    let mut found: Vec<String> = scan(&f, &config())
        .findings
        .into_iter()
        .map(|x| x.app_guess)
        .collect();
    found.sort();
    assert_eq!(found, ["Faded", "GoneChat"]);
}

#[test]
fn a_folder_written_to_after_its_app_was_seen_is_in_doubt() {
    let roaming = r"C:\Users\Ann\AppData\Roaming";
    let path = format!(r"{roaming}\Harbor Mail");
    let mut f = Fake::new();
    let all = vec![dir(roaming, "Harbor Mail", false)];
    f.dirs.insert(roaming.to_lowercase(), all);
    let mut look = |written: &str, seen: &str| {
        let facts = FolderFacts {
            complete: true,
            changed_at: Some("2026-06-30T00:00:00Z".into()),
            written_at: Some(written.into()),
            ..Default::default()
        };
        f.facts.insert(path.to_lowercase(), facts);
        let mut c = config();
        c.history.record(&path, "Harbor Mail", seen, false);
        c.history.trusted = true;
        let r = scan(&f, &c);
        assert_eq!(r.findings.len(), 1);
        let after = |e: &Evidence| e.detail.contains("Something wrote to it on");
        (
            r.findings[0].class,
            r.findings[0].evidence.iter().any(after),
        )
    };
    let (sure, doubt) = ((EvidenceClass::Strong, false), (EvidenceClass::Weak, true));
    let at = "2026-06-10T08:00:00Z";
    assert_eq!(look("2026-06-10T07:59:00Z", at), sure);
    assert_eq!(look("2026-06-10T08:30:00Z", at), sure, "as it was removed");
    assert_eq!(look("2026-06-10T09:30:00Z", at), doubt);
    // An older version only knew the day.
    assert_eq!(look("2026-06-10T23:00:00Z", "2026-06-10"), sure);
    assert_eq!(look("2026-06-12T00:00:00Z", "2026-06-10"), doubt);
}

#[test]
fn a_settings_key_with_the_id_of_an_installed_app() {
    let id = "499c114e-8890-5040-9c02-24abe7d3ebe9";
    let mut f = Fake::new().exists(r"d:\harbor\harbor.exe");
    f.user_keys = vec![id.into(), "0123456789".into()];
    let keys = |f: &Fake| -> Vec<String> {
        let r = scan(f, &config());
        r.findings.iter().map(|x| x.target.display()).collect()
    };
    assert_eq!(keys(&f).len(), 2);
    let mut e = entry(
        "Harbor 3.7",
        r"D:\Harbor\harbor.exe /uninstall",
        r"D:\Harbor",
    );
    e.key_name = id.into();
    f.uninstall.push(e);
    assert_eq!(keys(&f), [r"HKCU\Software\0123456789"]);
}

#[test]
fn the_last_change_counts_at_any_depth() {
    let local = r"C:\Users\Ann\AppData\Local";
    let mut f = Fake::new();
    // Nothing directly in it changed for years, but something deep inside did.
    f.idle
        .insert(format!(r"{local}\Deep Game").to_lowercase(), 900);
    f.dirs
        .insert(local.to_lowercase(), vec![dir(local, "Deep Game", false)]);
    let facts = |complete| FolderFacts {
        bytes: 5 << 20,
        files: 12,
        changed_at: Some(residue_core::time::rfc3339(std::time::SystemTime::now())),
        personal: 2,
        complete,
        ..Default::default()
    };
    let path = format!(r"{local}\Deep Game").to_lowercase();
    f.facts.insert(path.clone(), facts(true));
    let r = scan(&f, &config());
    let x = &r.findings[0];
    let kinds: Vec<_> = x.evidence.iter().map(|e| e.kind).collect();
    assert!(kinds.contains(&EvidenceKind::RecentlyChanged), "{kinds:?}");
    assert!(!kinds.contains(&EvidenceKind::Untouched), "{kinds:?}");
    assert_eq!(x.size_bytes, Some(5 << 20));
    assert_eq!(x.contents.as_ref().unwrap().personal, 2);
    // Read only in part: no size is claimed.
    f.facts.insert(path, facts(false));
    assert_eq!(scan(&f, &config()).findings[0].size_bytes, None);
}

#[test]
fn cloud_test_findings_with_real_apps() {
    let roaming = r"C:\Users\Ann\AppData\Roaming";
    let local = r"C:\Users\Ann\AppData\Local";
    let programs = format!(r"{roaming}\Microsoft\Windows\Start Menu\Programs");
    let mut f = Fake::new()
        .exists(r"C:\Tools\kind")
        .exists(r"C:\Program Files (x86)\pipx_bin");
    // WinMerge's folder was deleted by hand: its Installed apps entry is dead.
    let mut dead = entry(
        "WinMerge",
        r"C:\Program Files\WinMerge\unins000.exe",
        r"C:\Program Files\WinMerge",
    );
    dead.publisher = "Thingamahoochie Software".into();
    f.uninstall = vec![dead];
    f.user_keys = vec!["Thingamahoochie".into()];
    // Its Start menu folder still has a shortcut to the gone help file.
    f.shortcuts = vec![lnk(
        &format!(r"{programs}\WinMerge\User's Guide.lnk"),
        ShortcutPlace::StartMenu,
        r"C:\Program Files\WinMerge\Docs\WinMerge.chm",
        None,
    )];
    // Start menu: an empty app folder, Windows' Startup, and one in use.
    f.dirs.insert(
        programs.to_lowercase(),
        vec![
            dir(&programs, "Old Viewer", false),
            dir(&programs, "Startup", false),
            dir(&programs, "Kept", false),
        ],
    );
    f.file_names.insert(
        format!(r"{programs}\Kept").to_lowercase(),
        vec!["Kept.lnk".into()],
    );
    // Developer tools on PATH.
    f.env_list = vec![(
        "Path".into(),
        r"C:\Windows\System32;C:\Tools\kind;C:\Program Files (x86)\pipx_bin".into(),
    )];
    f.file_names
        .insert(r"c:\tools\kind".into(), vec!["kind.exe".into()]);
    f.file_names.insert(
        r"c:\program files (x86)\pipx_bin".into(),
        vec!["pipx.exe".into()],
    );
    f.dirs.insert(
        local.to_lowercase(),
        vec![
            dir(local, "kind", false),
            dir(local, "pipx", false),
            dir(local, "Kindle Notes", false),
            dir(local, "NuGet", false),
        ],
    );
    let r = scan(&f, &config());
    let find = |name: &str| r.findings.iter().find(|x| x.app_guess == name);
    let shown: Vec<&str> = r.findings.iter().map(|x| x.app_guess.as_str()).collect();
    // 1. The shortcut belongs to WinMerge, not to "User's Guide".
    let sc = r
        .findings
        .iter()
        .find(|x| matches!(x.target, Target::Shortcut { .. }))
        .expect("dead shortcut");
    assert_eq!(sc.app_guess, "WinMerge");
    // 2. The dead entry doesn't hide WinMerge's settings in the same scan.
    assert!(find("Thingamahoochie").is_some(), "{shown:?}");
    // 3. The empty Start menu folder is found; Startup and Kept are not.
    let empty = find("Old Viewer").expect("empty Start menu folder");
    // Whose it was is not known, so it isn't selected.
    assert_eq!(empty.class, EvidenceClass::Strong);
    assert!(empty.protected.is_none(), "{:?}", empty.protected);
    assert!(
        find("Startup").is_none() && find("Kept").is_none(),
        "{shown:?}"
    );
    // 4. Tools on PATH claim their folders by exact name only.
    assert!(
        find("kind").is_none() && find("pipx").is_none(),
        "{shown:?}"
    );
    assert!(find("Kindle Notes").is_some(), "{shown:?}");
    assert!(
        find("NuGet").is_some(),
        "no dotnet or nuget on PATH: {shown:?}"
    );
}

#[test]
fn runtimes_and_owned_data_folders_and_progress() {
    let local = r"C:\Users\Ann\AppData\Local";
    let mut f = Fake::new()
        .exists(r"C:\Program Files\Epic Games\Launcher\uninstall.exe")
        .exists(r"C:\Program Files\Microsoft Visual Studio\setup.exe");
    let mut epic = entry(
        "Epic Games Launcher",
        r"C:\Program Files\Epic Games\Launcher\uninstall.exe",
        r"C:\Program Files\Epic Games\Launcher",
    );
    epic.display_name = "Epic Games Launcher".into();
    let mut vs = entry(
        "Visual Studio Community 2022",
        r"C:\Program Files\Microsoft Visual Studio\setup.exe",
        r"C:\Program Files\Microsoft Visual Studio",
    );
    vs.display_name = "Visual Studio Community 2022".into();
    f.uninstall = vec![epic, vs];
    f.env_list = vec![("ANDROID_HOME".into(), r"D:\nowhere\sdk".into())];
    f.dirs.insert(
        local.to_lowercase(),
        vec![
            dir(local, "babl-0.1", false),
            dir(local, "gtk-3.0", false),
            dir(local, "UnrealEngineLauncher", false),
            dir(local, "AzureFunctionsTools", false),
            dir(local, "Android", false),
            dir(local, "Old Painter", false),
        ],
    );
    let steps = std::cell::RefCell::new(Vec::new());
    let (r, _) =
        residue_scan::scan_with_progress(&f, &config(), &|p, _| steps.borrow_mut().push(p));
    let find = |name: &str| r.findings.iter().find(|x| x.app_guess == name);
    let shown: Vec<&str> = r.findings.iter().map(|x| x.app_guess.as_str()).collect();
    // Runtimes many apps share are left alone, whatever their version.
    for name in ["babl-0.1", "gtk-3.0"] {
        let x = find(name).unwrap_or_else(|| panic!("{name}: {shown:?}"));
        assert!(x.protected.is_some(), "{name}");
    }
    // Data folders named after something else are claimed by their owner.
    for name in ["UnrealEngineLauncher", "AzureFunctionsTools", "Android"] {
        assert!(find(name).is_none(), "{name}: {shown:?}");
    }
    assert!(find("Old Painter").is_some(), "{shown:?}");
    // The progress moves while folders are checked, and never goes back.
    let steps = steps.into_inner();
    assert!(steps.windows(2).all(|w| w[0] <= w[1]), "{steps:?}");
    assert!(
        steps.iter().filter(|p| **p > 0.62 && **p < 0.92).count() >= 3,
        "{steps:?}"
    );
}

/// `%LocalAppData%` is another folder for everyone, so an entry for all of them can still
/// work for someone else.
#[test]
fn entries_for_everyone_that_name_a_place_of_each_person() {
    const PLACE: &str = r"%LocalAppData%\Orbit\orbit.exe";
    const ONE: &str = r"C:\Users\Ann\AppData\Local\Orbit\orbit.exe";
    let pc = |place: &str, mine: bool| {
        let mut f = Fake::new();
        let hive = if mine {
            Hive::CurrentUser
        } else {
            Hive::LocalMachine
        };
        f.run.push(RunValue {
            hive,
            view: RegView::Native64,
            key: r"Software\Microsoft\Windows\CurrentVersion\Run".into(),
            name: "Orbit".into(),
            command: place.into(),
        });
        f.app_paths.push(AppPathEntry {
            hive,
            view: RegView::Native64,
            key: r"Software\Microsoft\Windows\CurrentVersion\App Paths\orbit.exe".into(),
            exe_name: "orbit.exe".into(),
            path: place.into(),
        });
        let mut line = entry("Orbit", place, "");
        line.hive = Some(hive);
        f.uninstall.push(line);
        let menu = match mine {
            true => r"C:\Users\Ann\AppData\Roaming\Microsoft\Windows\Start Menu\Programs",
            false => r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs",
        };
        let shortcut = format!(r"{menu}\Orbit.lnk");
        f.shortcuts
            .push(lnk(&shortcut, ShortcutPlace::StartMenu, place, None));
        f.tasks.push(TaskEntry {
            mine,
            ..task(r"\Orbit", &[place], 0)
        });
        scan(&f, &config()).findings.len()
    };
    assert_eq!(pc(PLACE, true), 5);
    assert_eq!(pc(ONE, false), 5);
    assert_eq!(pc(PLACE, false), 0);
}

/// Most setups that don't say where the app is only leave the uninstaller as a sign, and
/// that can be deleted while the app still works.
#[test]
fn an_uninstaller_that_is_gone_is_not_an_app_that_is_gone() {
    const DIR: &str = r"D:\Apps\Orbit";
    let found = |f: &mut Fake, more: fn(&mut UninstallEntry)| {
        let mut e = entry("Orbit", &format!(r"{DIR}\unins000.exe"), "");
        more(&mut e);
        f.uninstall = vec![e];
        let r = scan(f, &config());
        r.findings.first().map(|f| f.would_preselect)
    };
    let new = || Fake::new();
    assert_eq!(found(&mut new(), |_| {}), Some(true));

    let at = || new().exists(DIR);
    let with = |dir: &str, file: &str| {
        let mut f = at().exists(&format!(r"{dir}\{file}"));
        let files = vec![file.to_string()];
        f.file_names.insert(dir.to_lowercase(), files);
        f
    };
    // The app is there, and an old log is not an app.
    assert_eq!(found(&mut with(DIR, "Orbit.exe"), |_| {}), None);
    assert_eq!(found(&mut with(DIR, "setup.log"), |_| {}), Some(false));
    // It says elsewhere that it is there.
    let elsewhere = || new().exists(r"D:\Orbit\app.exe");
    let icon: fn(&mut UninstallEntry) = |e| e.display_icon = r"D:\Orbit\app.exe,0".into();
    assert_eq!(found(&mut elsewhere(), icon), None);
    assert_eq!(found(&mut new(), icon), Some(true));
    let quiet: fn(&mut UninstallEntry) =
        |e| e.quiet_uninstall_string = r#""D:\Orbit\app.exe" /remove"#.into();
    assert_eq!(found(&mut elsewhere(), quiet), None);
    // Setups are kept there, and people empty it.
    let cache: fn(&mut UninstallEntry) = |e| {
        e.uninstall_string = r#""C:\ProgramData\Package Cache\{1}\setup.exe" /uninstall"#.into();
    };
    assert_eq!(found(&mut new(), cache), None);
}

/// A line in Installed apps that is out of date in one point, of an app that works.
#[test]
fn an_entry_that_names_a_program_that_is_there_is_not_dead() {
    const GONE: &str = "{99999999-1111-1111-1111-111111111111}";
    let dir = r"C:\Program Files\Orbit";
    let unpacked = format!(r#"MsiExec.exe /X "C:\Unpacked\{GONE}\Orbit.msi""#);
    let removed = format!("MsiExec.exe /X{GONE}");
    let of = |uninstall: &str, location: &str, icon: &str| {
        let mut e = entry("Orbit", uninstall, location);
        e.display_icon = icon.into();
        let mut f = Fake::new().exists(dir).exists(&format!(r"{dir}\orbit.exe"));
        f.uninstall.push(e);
        scan(&f, &config()).findings.len()
    };
    let icon = format!(r"{dir}\orbit.exe,0");
    assert_eq!(of(&unpacked, "", ""), 0);
    assert_eq!(of(&removed, "", &icon), 0);
    let before = format!(r"{dir}\1.0");
    let uninstall = format!(r"{before}\uninst.exe");
    assert_eq!(of(&uninstall, &before, &icon), 0);
    assert_eq!(of(&removed, "", ""), 1);
    assert_eq!(of(&uninstall, &before, ""), 1);
}

/// Some setups keep the uninstaller away from the app, in a folder that people empty to save
/// space. The app works on.
#[test]
fn an_app_whose_setup_folder_was_emptied_is_not_surely_gone() {
    let maker = r"C:\Program Files\Quill Works";
    let kept = format!(r"{maker}\Installer2");
    let of = |uninstaller: &str, location: &str, there: &[&str]| {
        let mut f = Fake::new();
        for p in there {
            f = f.exists(p);
        }
        f.uninstall
            .push(entry("Quillmark Driver", uninstaller, location));
        if there.iter().any(|p| p.ends_with("quillmark.exe")) {
            f = f.run("Quill", &format!("\"{}\" -tray", there[0]));
        }
        let found = scan(&f, &config()).findings;
        found.iter().any(|f| f.would_preselect)
    };
    let command = format!(r#"C:\Windows\System32\rundll32.exe "{kept}\Core\setup2.dll",Remove"#);
    assert!(!of(&command, "", &[maker]));
    assert!(!of(&command, &format!(r"{kept}\Driver.1"), &[maker]));
    // An app that starts with the PC, in a folder with its name.
    let app = r"D:\Quillmark Driver\quillmark.exe";
    let gone = r"C:\Program Files\Gone\unins000.exe";
    assert!(!of(gone, "", &[app]));
    assert!(of(gone, "", &[]));
}

/// The short names of a drive can be lost while everything on it stays.
#[test]
fn a_short_name_that_leads_nowhere_says_nothing() {
    let f = Fake::new().run("Orbit", r"C:\PROGRA~1\ORBITT~1\orbit.exe -tray");
    assert!(scan(&f, &config()).findings.is_empty());
}

/// What starts such a task says what `$(Arg0)` is.
#[test]
fn a_task_with_a_part_that_is_filled_in_later() {
    let mut f = Fake::new();
    f.tasks.push(task(r"\Orbit", &[r"C:\Tools\$(Arg0).exe"], 0));
    assert!(scan(&f, &config()).findings.is_empty());
}
