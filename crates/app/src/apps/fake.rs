//! Made-up apps for working on the screens anywhere. Nothing is read or run.

use std::sync::Mutex;

use residue_core::app::*;
use residue_core::{Evidence, EvidenceClass, EvidenceKind, Finding, FolderFacts, Report, Target};
use residue_removal::{Before, Entry, OpError, Uninstalled};
use residue_scan::apps::AppList;

use super::shelf::Shelf;
use crate::desk;

static GONE: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub struct Fake;

fn made_up() -> Vec<InstalledApp> {
    let app = |id: &str, publisher: &str, version: &str, mb: u64, day: &str| InstalledApp {
        identity: AppIdentity {
            id: format!("HKLM:64:{id}"),
            name: id.into(),
            publisher: publisher.into(),
            version: version.into(),
            source: AppSource::Classic,
            all_users: true,
        },
        size_bytes: Some(mb << 20),
        installed_on: Some(day.into()),
        install_dir: Some(format!(r"C:\Program Files\{id}")),
        way: UninstallWay::Command("uninstall.exe".into()),
        refused: None,
    };
    let mut all = vec![
        app("Bluefin Photo Editor", "Bluefin", "7.0", 640, "2024-08-19"),
        app("Lumen Racing 26", "Lumen Games", "", 48_200, "2026-09-14"),
        app("Mica Clock", "Tiny Tools", "3.1.0.0", 42, "2026-12-02"),
        app(
            "Orbitcast Recorder",
            "Orbitcast Labs",
            "4.2.1",
            1240,
            "2026-11-03",
        ),
        app("Quillmark", "Quillmark Software", "9.4", 310, "2025-03-30"),
        app("Tidepool Sync", "Tidepool", "2.2", 95, "2026-01-08"),
        app(
            "Visual C++ 2015-2022 runtime (x64)",
            "Microsoft",
            "14.44",
            22,
            "2026-06-11",
        ),
        app("Windhover Notes", "Windhover", "1.0", 60, "2026-05-05"),
    ];
    all[0].way = UninstallWay::Missing;
    all[1].identity.source = AppSource::Steam;
    all[1].way = UninstallWay::Steam("1".into());
    all[2].identity.source = AppSource::Store;
    all[2].identity.all_users = false;
    all[2].size_bytes = None;
    all[2].way = UninstallWay::Package("x".into());
    all[6].refused = Some("Other apps may need this shared part.".into());
    all
}

fn folder(path: &str, mb: u64, personal: u64, kind: EvidenceKind) -> RecordItem {
    RecordItem {
        doubted: false,
        target: Target::Folder { path: path.into() },
        evidence: vec![Evidence::new(kind, "Belonged to the app")],
        used_by: vec![],
        contents: Some(FolderFacts {
            bytes: mb << 20,
            files: 214,
            changed_at: None,
            personal,
            cloud: 0,
            complete: true,
            ..Default::default()
        }),
    }
}

impl Shelf for Fake {
    fn apps(&self) -> AppList {
        crate::desk::fake::pause();
        let gone = GONE.lock().unwrap();
        let mut apps = made_up();
        apps.retain(|a| !gone.contains(&a.identity.id));
        AppList {
            apps,
            not_read: vec![],
        }
    }
    fn before(&self, app: &InstalledApp) -> Before {
        crate::desk::fake::pause();
        let mut record = AppRecord::new(
            app.identity.clone(),
            RecordOrigin::BeforeUninstall,
            "2026-12-26T00:00:00Z".into(),
        );
        let n = &app.identity.name;
        record.items = vec![
            folder(
                &format!(r"C:\Program Files\{n}"),
                86,
                0,
                EvidenceKind::InstallFolder,
            ),
            folder(
                &format!(r"C:\Users\Ann\AppData\Roaming\{n}"),
                443,
                if n.starts_with("Orbit") { 3 } else { 0 },
                EvidenceKind::NamedAfterApp,
            ),
        ];
        Before {
            record,
            running: if n.starts_with("Orbit") {
                vec!["orbitcast.exe".into()]
            } else {
                vec![]
            },
        }
    }
    fn run(
        &self,
        app: &InstalledApp,
        record: &mut AppRecord,
        stop: &dyn Fn() -> bool,
    ) -> Result<Uninstalled, OpError> {
        for _ in 0..4 {
            crate::desk::fake::pause();
            if stop() {
                return Ok(Uninstalled::StillRunning);
            }
        }
        match app.identity.name.split(' ').next().unwrap_or_default() {
            "Tidepool" => return Ok(Uninstalled::NeedsRestart),
            "Mica" => {
                GONE.lock().unwrap().push(app.identity.id.clone());
                return Ok(Uninstalled::OthersLeft(vec![
                    "Mica Clock x64 (Windows)".into()
                ]));
            }
            "Windhover" => {
                return Ok(Uninstalled::NotUninstalled(
                    "The uninstaller stopped before it finished (code 2).".into(),
                ))
            }
            _ => {}
        }
        GONE.lock().unwrap().push(app.identity.id.clone());
        record.state = RecordState::Gone {
            without_uninstaller: false,
        };
        Ok(Uninstalled::Gone)
    }
    fn without_uninstaller(&self, record: &mut AppRecord) -> Result<(), OpError> {
        record.state = RecordState::Gone {
            without_uninstaller: true,
        };
        Ok(())
    }
    fn report(&self, record: &AppRecord) -> Report {
        let n = &record.app.name;
        let mut findings: Vec<Finding> = Vec::new();
        if n.starts_with("Quill") {
            findings.push(Finding::new(
                Target::RegKey {
                    hive: residue_core::Hive::LocalMachine,
                    view: residue_core::RegView::Wow32,
                    key: format!(r"SOFTWARE\WOW6432Node\{n}"),
                },
                n.clone(),
                EvidenceClass::Strong,
                75,
                vec![],
                "Settings of the app.".into(),
            ));
        } else {
            let mut add = |target: Target, class, item: Option<&RecordItem>, text: &str| {
                let mut f = Finding::new(
                    target,
                    n.clone(),
                    class,
                    90,
                    item.map(|i| i.evidence.clone()).unwrap_or_else(|| {
                        vec![Evidence::new(
                            EvidenceKind::StartsAppProgram,
                            "Starts the app's program",
                        )]
                    }),
                    text.into(),
                );
                f.contents = item.and_then(|i| i.contents.clone());
                f.size_bytes = f.contents.as_ref().map(|c| c.bytes);
                findings.push(f.settle());
            };
            add(
                Target::Shortcut {
                    path: format!(r"C:\Users\Public\Desktop\{n}.lnk"),
                },
                EvidenceClass::Proof,
                None,
                "Starts a program that was uninstalled.",
            );
            let i = &record.items;
            add(
                i[0].target.clone(),
                EvidenceClass::Proof,
                Some(&i[0]),
                "The app was installed in this folder.",
            );
            add(
                i[1].target.clone(),
                EvidenceClass::Strong,
                Some(&i[1]),
                "Settings and data of the app. It holds files that may be your own.",
            );
            add(
                Target::RegKey {
                    hive: residue_core::Hive::CurrentUser,
                    view: residue_core::RegView::Native64,
                    key: format!(r"Software\{n}"),
                },
                EvidenceClass::Strong,
                None,
                "Settings of the app.",
            );
            add(
                Target::RegKey {
                    hive: residue_core::Hive::LocalMachine,
                    view: residue_core::RegView::Wow32,
                    key: format!(r"SOFTWARE\WOW6432Node\{}\{n}", record.app.publisher),
                },
                EvidenceClass::Strong,
                None,
                "Settings of the app.",
            );
            add(
                Target::Folder {
                    path: format!(r"C:\ProgramData\{n} Shared"),
                },
                EvidenceClass::Strong,
                None,
                "",
            );
            if let Some(f) = findings.last_mut() {
                f.protected = Some(format!(
                    "May be used by {n} Player, which has the same maker"
                ));
            }
            for ext in [
                "abr", "ase", "bwav", "clr", "dcm", "orb", "orbc", "orbl", "orbx", "scnl", "tally",
                "wavl",
            ] {
                let mut f = Finding::new(
                    Target::RegKey {
                        hive: residue_core::Hive::CurrentUser,
                        view: residue_core::RegView::Native64,
                        key: format!(r"Software\Classes\.{ext}"),
                    },
                    n.clone(),
                    EvidenceClass::Strong,
                    75,
                    vec![],
                    format!("File extension that only {n} opened."),
                );
                f = f.settle();
                findings.push(f);
            }
            let mut task = Finding::new(
                Target::Task {
                    path: format!(r"\{}\Updater", record.app.publisher),
                },
                n.clone(),
                EvidenceClass::Proof,
                90,
                vec![Evidence::new(
                    EvidenceKind::StartsAppProgram,
                    "Starts the app's program",
                )],
                "Starts a program that was uninstalled.".into(),
            );
            task.view_only =
                Some("It belongs to another account, so Residue could not restore it.".into());
            findings.push(task.settle());
        }
        for f in &mut findings {
            if f.target.display().starts_with("HKLM") {
                f.view_only = Some("This settings key can only be viewed.".into());
            }
        }
        // What was moved isn't there any more, and leaves its parent empty.
        let moved = |t: &Target| {
            let all = desk::desk().list();
            all.iter().any(|e| match e {
                Entry::Removal(r) => r.held().any(|(_, i)| i.target == *t),
                Entry::Damaged { .. } => false,
            })
        };
        let before = findings.len();
        findings.retain(|f| !moved(&f.target));
        if before > 0 && moved(&record.items[0].target) {
            let path = format!(r"C:\Program Files\{}", record.app.publisher);
            let parent = Target::Folder { path };
            if !moved(&parent) {
                findings.push(
                    Finding::new(
                        parent,
                        n.clone(),
                        EvidenceClass::Proof,
                        90,
                        vec![Evidence::new(
                            EvidenceKind::EmptyFolder,
                            format!("It is empty, and the folder of {n} was in it"),
                        )],
                        format!("Empty folder that {n} was installed in or kept its data in."),
                    )
                    .settle(),
                );
            }
        }
        for (k, f) in findings.iter_mut().enumerate() {
            f.id = format!("u-{:04}", k + 1);
        }
        Report {
            schema_version: residue_core::SCHEMA_VERSION,
            tool_version: String::new(),
            channel: residue_core::channel::Channel::Staging,
            scanned_at: String::new(),
            machine: residue_core::MachineInfo {
                os: String::new(),
                elevated: false,
            },
            coverage: vec![],
            findings,
        }
    }
    fn freed(&self, _: &AppRecord) -> (u64, u64) {
        (1240 << 20, 529 << 20)
    }
    fn beside(&self, _: &AppRecord) -> Vec<String> {
        Vec::new()
    }
    fn catch_up(&self) -> Vec<AppRecord> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::arrange;
    use crate::apps::ask::ask_text;

    #[test]
    fn the_list_is_searched_and_sorted() {
        let all = made_up();
        let names = |q: &str, sort| -> Vec<String> {
            arrange(&all, q, sort)
                .into_iter()
                .map(|i| all[i].identity.name.clone())
                .collect()
        };
        assert_eq!(names("", 0).len(), 8);
        assert_eq!(names(" LUMEN ga", 0), ["Lumen Racing 26"]);
        // Not across the name and the maker.
        assert!(names("editorbluefin", 0).is_empty());
        assert_eq!(names("", 1)[0], "Lumen Racing 26");
        assert_eq!(names("", 1)[7], "Mica Clock", "no size comes last");
        assert_eq!(names("", 2)[0], "Mica Clock");
    }

    #[test]
    fn the_dialog_says_first_what_cannot_be_undone() {
        let all = made_up();
        let orbit = &all[3];
        let early = ask_text(orbit, None, false);
        assert!(!early.ready && early.admin);
        let b = Fake.before(orbit);
        let t = ask_text(orbit, Some(&b), true);
        assert!(t.ready && !t.admin && t.can_open);
        assert_eq!(t.running, "orbitcast.exe is running.");
        assert!(t.personal.starts_with("3 documents"), "{}", t.personal);
        assert_eq!(t.warn_title, "This can't be undone.");
        let gone = ask_text(&all[0], None, false);
        assert!(gone.missing);
        assert!(gone.warn.contains("Quarantine"));
    }
}
