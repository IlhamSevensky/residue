//! The scan: reads sources through a [`SystemView`], runs the detectors and
//! builds the [`Report`]. Read-only: nothing on the machine is changed.
//!
//! Milestone 1a: proof detectors for startup (Run/RunOnce) values, Uninstall
//! entries, services, shortcuts (Start menu, desktop, Startup folders), scheduled tasks,
//! App Paths entries and SharedDLLs counters.

use std::collections::HashSet;
use std::time::SystemTime;

use residue_core::cmdline::{resolve, CmdTarget};
use residue_core::names::{clean_app_name, name_from_entry, name_from_path};
use residue_core::paths::expand_env;
use residue_core::paths::{file_name, is_judgeable, is_within};
use residue_core::protect::{self, ProtectedRoots};
use residue_core::system::{DriveKind, PathState, ShortcutPlace, SystemView};
use residue_core::*;

pub mod apps;
mod caches;
mod classes;
mod installers;
pub mod known;
mod launchers;
mod links;
pub mod recorded;
pub mod review;
pub mod summary;
mod unclaimed;

/// Settings for one scan.
#[derive(Debug, Clone, Default)]
pub struct ScanConfig {
    pub roots: ProtectedRoots,
    /// The Windows folder; targets inside it are shown but protected.
    pub windows_dir: Option<String>,
    /// Owner history from earlier scans on this PC.
    pub history: residue_core::history::OwnerHistory,
    /// Look inside these folders only; `None` means all. For the check right
    /// before a removal, which needs no sizes of anything else.
    pub measure: Option<Vec<String>>,
    /// Records of installations that Residue watched.
    pub recordings: Vec<residue_core::app::AppRecord>,
    /// Which folders belong to which app.
    pub known: known::Known,
}

/// Runs every detector and returns the report.
pub fn scan(view: &dyn SystemView, config: &ScanConfig) -> Report {
    scan_with_history(view, config).0
}

/// Runs every detector and returns the report and the updated owner history,
/// for the caller to keep for the next scan.
pub fn scan_with_history(
    view: &dyn SystemView,
    config: &ScanConfig,
) -> (Report, residue_core::history::OwnerHistory) {
    scan_with_progress(view, config, &|_, _| {})
}

/// Like [`scan_with_history`], and tells `progress` how far it is (0.0 to 1.0)
/// and what it is reading, in words for the scan screen.
pub fn scan_with_progress(
    view: &dyn SystemView,
    config: &ScanConfig,
    progress: &dyn Fn(f32, &str),
) -> (Report, residue_core::history::OwnerHistory) {
    // Every source is read once; the detectors and the alive inventory share it.
    let inv = Inventory::read(view, progress);
    let mut history = config.history.clone();
    history.version = residue_core::history::HISTORY_VERSION;
    let mut s = Scan {
        view,
        config,
        inv,
        without: None,
        recorded: Vec::new(),
        history,
        findings: Vec::new(),
        coverage: Vec::new(),
    }
    .with_recordings();
    s.coverage.push(Coverage {
        source: "owner_history".into(),
        status: CoverageStatus::Read,
        items: config.history.owners.len(),
        reason: None,
    });
    // Without the list of installed apps every app would look uninstalled.
    if let Err(e) = &s.inv.uninstall {
        let e = e.clone();
        s.cover::<()>("uninstall_entries", Err(&e));
        return (s.report(), config.history.clone());
    }
    progress(0.45, "Checking Windows Installer…");
    let msi = s.msi_products();
    s.run_values();
    s.uninstall_entries(msi.as_ref());
    s.services();
    s.shortcuts(msi.as_ref());
    s.tasks();
    s.app_paths();
    s.shared_dlls();
    s.open_with();
    s.file_types();
    s.fonts();
    links::sounds(&mut s);
    links::firewall(&mut s);
    progress(0.55, "Checking folders…");
    unclaimed::detect(&mut s, progress);
    recorded::detect(&mut s);
    classes::detect(&mut s);
    progress(0.92, "Checking setup files…");
    installers::package_cache(&mut s, msi.as_ref());
    installers::records(&mut s, msi.as_ref());
    progress(0.94, "Checking developer caches…");
    caches::detect(&mut s);
    progress(0.99, "Preparing results…");
    let history = std::mem::take(&mut s.history);
    (s.report(), history)
}

impl Scan<'_> {
    /// Sorts and numbers what was found.
    fn report(self) -> Report {
        let mut findings = self.findings;
        findings.sort_by(|a, b| {
            a.class
                .cmp(&b.class)
                .then(b.score.cmp(&a.score))
                .then(a.app_guess.cmp(&b.app_guess))
        });
        for (i, f) in findings.iter_mut().enumerate() {
            f.id = format!("f-{:04}", i + 1);
        }
        Report {
            schema_version: SCHEMA_VERSION,
            tool_version: residue_core::channel::version(),
            channel: residue_core::channel::Channel::current(),
            scanned_at: residue_core::time::rfc3339(SystemTime::now()),
            machine: MachineInfo {
                os: self.view.os_description(),
                elevated: self.view.is_elevated(),
            },
            coverage: self.coverage,
            findings,
        }
    }
}

/// Whether a file is surely gone: a full local path on a present fixed drive
/// that does not exist. Unreadable, network, removable or absent drives give `false`.
pub fn surely_missing(view: &dyn SystemView, path: &str) -> bool {
    is_judgeable(path)
        && view.drive_kind(path) == DriveKind::Fixed
        && view.path_state(path) == PathState::Missing
}

/// Like [`surely_missing`], but when the command used `%ProgramFiles%` it also
/// needs the `Program Files (x86)` spelling to be gone, because a 32-bit program
/// sees that variable as the x86 folder.
fn gone(view: &dyn SystemView, raw: &str, path: &str) -> bool {
    if !surely_missing(view, path) {
        return false;
    }
    let raw_l = raw.to_lowercase();
    if raw_l.contains("%programfiles%") || raw_l.contains("%commonprogramfiles%") {
        let l = path.to_lowercase();
        if let Some(i) = l.find(r"\program files\") {
            let (Some(head), Some(tail)) =
                (path.get(..i), path.get(i + r"\program files\".len()..))
            else {
                return false;
            };
            return surely_missing(view, &format!(r"{head}\Program Files (x86)\{tail}"));
        }
    }
    true
}

pub(crate) type Source<T> =
    Result<residue_core::system::Read<T>, residue_core::system::SourceError>;

/// What the machine holds, read once per scan.
#[derive(Clone)]
pub(crate) struct Inventory {
    pub run: Source<residue_core::system::RunValue>,
    pub uninstall: Source<residue_core::system::UninstallEntry>,
    pub services: Source<residue_core::system::ServiceEntry>,
    pub shortcuts: Source<residue_core::system::ShortcutEntry>,
    pub tasks: Source<residue_core::system::TaskEntry>,
    pub app_paths: Source<residue_core::system::AppPathEntry>,
    pub shared: Source<residue_core::system::SharedDllEntry>,
    pub open_with: Source<residue_core::system::OpenWithEntry>,
    pub file_types: Source<residue_core::system::ProgIdEntry>,
    /// Only read when a removed app is known: there are many of them.
    classes: std::cell::OnceCell<Source<residue_core::system::ClassEntry>>,
    pub fonts: Source<residue_core::system::FontEntry>,
}

impl Inventory {
    /// Reads every source once, telling `progress` what it is at.
    pub(crate) fn read(view: &dyn SystemView, progress: &dyn Fn(f32, &str)) -> Self {
        progress(0.02, "Checking startup apps…");
        let run = view.run_values();
        progress(0.06, "Checking installed apps…");
        let uninstall = view.uninstall_entries();
        progress(0.12, "Checking services…");
        let services = view.services();
        progress(0.18, "Checking Start menu and desktop shortcuts…");
        let shortcuts = view.shortcuts();
        progress(0.30, "Checking scheduled tasks…");
        let tasks = view.tasks();
        progress(0.40, "Checking registry entries…");
        Inventory {
            run,
            uninstall,
            services,
            shortcuts,
            tasks,
            app_paths: view.app_paths(),
            shared: view.shared_dlls(),
            open_with: view.open_with(),
            file_types: view.user_file_types(),
            classes: Default::default(),
            fonts: view.fonts(),
        }
    }
}

pub(crate) struct Scan<'a> {
    view: &'a dyn SystemView,
    config: &'a ScanConfig,
    inv: Inventory,
    /// Look past this app, as if nothing on its record were there.
    without: Option<&'a residue_core::app::AppRecord>,
    /// The recordings, and whether their apps are still there.
    recorded: Vec<(residue_core::app::AppRecord, Option<bool>)>,
    history: residue_core::history::OwnerHistory,
    findings: Vec<Finding>,
    coverage: Vec<Coverage>,
}

impl<'a> Scan<'a> {
    /// A scan that only looks things up, without findings of its own.
    pub(crate) fn looking(
        view: &'a dyn SystemView,
        config: &'a ScanConfig,
        inv: Inventory,
    ) -> Self {
        Scan {
            view,
            config,
            inv,
            without: None,
            recorded: Vec::new(),
            history: config.history.clone(),
            findings: Vec::new(),
            coverage: Vec::new(),
        }
    }
}

impl Scan<'_> {
    /// Whether a program belongs to the app that is looked past.
    pub(crate) fn past(&self, program: &str) -> bool {
        self.without.is_some_and(|r| {
            r.items
                .iter()
                .any(|i| matches!(&i.target, Target::Folder { path } if is_within(program, path)))
        })
    }

    pub(crate) fn resolve(&self, cmd: &str) -> CmdTarget {
        let env = |n: &str| self.view.env(n);
        let exists = |p: &str| self.view.path_state(p);
        resolve(cmd, &env, &exists)
    }

    /// What is inside a folder, unless this scan leaves it out.
    pub(crate) fn facts(&self, path: &str) -> Option<FolderFacts> {
        let wanted = self
            .config
            .measure
            .as_ref()
            .is_none_or(|m| m.iter().any(|p| p.eq_ignore_ascii_case(path)));
        wanted.then(|| self.view.folder_facts(path)).flatten()
    }

    pub(crate) fn in_windows_dir(&self, path: &str) -> bool {
        self.config
            .windows_dir
            .as_deref()
            .is_some_and(|w| is_within(path, w))
    }

    /// Components, file types and menu entries for everyone.
    pub(crate) fn classes(&self) -> &Source<residue_core::system::ClassEntry> {
        let read = || self.view.class_entries();
        self.inv.classes.get_or_init(read)
    }

    pub(crate) fn cover<T>(
        &mut self,
        source: &str,
        read: Result<&residue_core::system::Read<T>, &residue_core::system::SourceError>,
    ) {
        let c = match read {
            Ok(r) if r.errors.is_empty() => Coverage {
                source: source.into(),
                status: CoverageStatus::Read,
                items: r.items.len(),
                reason: None,
            },
            Ok(r) => Coverage {
                source: source.into(),
                status: CoverageStatus::Partial,
                items: r.items.len(),
                reason: Some(r.errors.join("; ")),
            },
            Err(e) => Coverage {
                source: source.into(),
                status: CoverageStatus::Skipped,
                items: 0,
                reason: Some(e.reason.clone()),
            },
        };
        self.coverage.push(c);
    }

    fn msi_products(&mut self) -> Option<HashSet<String>> {
        match self.view.msi_product_codes() {
            Ok(codes) => {
                self.coverage.push(Coverage {
                    source: "msi_products".into(),
                    status: CoverageStatus::Read,
                    items: codes.len(),
                    reason: None,
                });
                Some(codes.into_iter().map(|c| c.to_uppercase()).collect())
            }
            Err(e) => {
                self.coverage.push(Coverage {
                    source: "msi_products".into(),
                    status: CoverageStatus::Skipped,
                    items: 0,
                    reason: Some(e.reason),
                });
                None
            }
        }
    }

    /// Run and RunOnce values whose program is gone.
    fn run_values(&mut self) {
        let read = self.inv.run.clone();
        self.cover("startup_run_values", read.as_ref());
        let Ok(read) = read else { return };
        for v in read.items {
            let CmdTarget::Path(exe) = self.resolve(&v.command) else {
                continue;
            };
            if !gone(self.view, &v.command, &exe) {
                continue;
            }
            let app = if v.name.trim().is_empty() {
                name_from_path(&exe)
            } else {
                clean_app_name(&v.name)
            };
            let f = Finding::new(
                Target::RegValue {
                    hive: v.hive,
                    view: v.view,
                    key: v.key.clone(),
                    name: v.name.clone(),
                },
                app,
                EvidenceClass::Proof,
                100,
                vec![Evidence {
                    kind: EvidenceKind::TargetMissing,
                    detail: format!("Starts {exe}, which no longer exists"),
                }],
                "Starts a program that no longer exists when you sign in.".into(),
            );
            let extra = self
                .in_windows_dir(&exe)
                .then(|| "Points into the Windows folder".to_string());
            self.add_with(f, extra);
        }
    }

    /// Applies the protected rules (plus an extra reason, if any) and stores the finding.
    pub(crate) fn add_with(&mut self, mut f: Finding, extra: Option<String>) {
        f.protected = protect::check(&f.target, &self.config.roots).or(extra);
        self.findings.push(f.settle());
    }

    /// Uninstall entries whose uninstaller and install folder are both gone.
    fn uninstall_entries(&mut self, msi: Option<&HashSet<String>>) {
        let read = self.inv.uninstall.clone();
        self.cover("uninstall_entries", read.as_ref());
        let Ok(read) = read else { return };
        for e in read.items {
            if e.is_update {
                continue;
            }
            let mut evidence = Vec::new();
            let uninstaller_gone = match self.resolve(&e.uninstall_string) {
                CmdTarget::Path(p) if gone(self.view, &e.uninstall_string, &p) => {
                    evidence.push(Evidence {
                        kind: EvidenceKind::UninstallerMissing,
                        detail: format!("The uninstaller {p} no longer exists"),
                    });
                    true
                }
                CmdTarget::MsiProduct(code) => match msi {
                    Some(set) if !set.contains(&code) => {
                        evidence.push(Evidence {
                            kind: EvidenceKind::MsiProductNotRegistered,
                            detail: format!(
                                "Windows Installer product {code} is no longer registered"
                            ),
                        });
                        true
                    }
                    _ => false,
                },
                _ if e.uninstall_string.trim().is_empty() && e.windows_installer => {
                    let code = e.key_name.to_uppercase();
                    match msi {
                        Some(set) if code.len() == 38 && !set.contains(&code) => {
                            evidence.push(Evidence {
                                kind: EvidenceKind::MsiProductNotRegistered,
                                detail: format!(
                                    "Windows Installer product {code} is no longer registered"
                                ),
                            });
                            true
                        }
                        _ => false,
                    }
                }
                _ => false,
            };
            if !uninstaller_gone {
                continue;
            }
            let loc = e.install_location.trim().trim_matches('"');
            let location_gone = if loc.is_empty() {
                true
            } else if surely_missing(self.view, loc) {
                evidence.push(Evidence {
                    kind: EvidenceKind::InstallLocationMissing,
                    detail: format!("The install folder {loc} no longer exists"),
                });
                true
            } else {
                false
            };
            if !location_gone {
                continue;
            }
            let app = if e.display_name.trim().is_empty() {
                e.key_name.clone()
            } else {
                clean_app_name(&e.display_name)
            };
            let (Some(hive), Some(view)) = (e.hive, e.view) else {
                continue;
            };
            let f = Finding::new(
                Target::RegKey {
                    hive,
                    view,
                    key: e.key.clone(),
                },
                app,
                EvidenceClass::Proof,
                95,
                evidence,
                "Listed in Installed apps, but the app is no longer on this PC.".into(),
            );
            self.add_with(f, None);
        }
    }

    /// Services (not drivers) whose program file is gone.
    fn services(&mut self) {
        let read = self.inv.services.clone();
        self.cover("services", read.as_ref());
        let Ok(read) = read else { return };
        for s in read.items {
            if s.is_driver {
                continue;
            }
            let CmdTarget::Path(exe) = self.resolve(&s.image_path) else {
                continue;
            };
            let binary = if file_name(&exe).eq_ignore_ascii_case("svchost.exe") {
                if s.service_dll.trim().is_empty() {
                    continue;
                }
                match self.resolve(&s.service_dll) {
                    CmdTarget::Path(dll) => dll,
                    _ => continue,
                }
            } else {
                exe
            };
            if !gone(self.view, &s.image_path, &binary) {
                continue;
            }
            let app = if s.display_name.trim().is_empty() {
                s.name.clone()
            } else {
                clean_app_name(&s.display_name)
            };
            let f = Finding::new(
                Target::Service { name: s.name.clone() },
                app,
                EvidenceClass::Proof,
                95,
                vec![Evidence { kind: EvidenceKind::ServiceBinaryMissing, detail: format!("The program {binary} no longer exists") }],
                "Service for a program that no longer exists. It fails each time it tries to start.".into(),
            );
            let extra = self
                .in_windows_dir(&binary)
                .then(|| "Points into the Windows folder; may be a Windows feature".to_string());
            self.add_with(f, extra);
        }
    }

    /// Shortcuts whose target file is gone, or whose Windows Installer product
    /// is no longer registered.
    fn shortcuts(&mut self, msi: Option<&HashSet<String>>) {
        let read = self.inv.shortcuts.clone();
        self.cover("shortcuts", read.as_ref());
        let Ok(read) = read else { return };
        for sc in read.items {
            let app = shortcut_app(&sc);
            let (evidence, pointed) = if let Some(code) = &sc.msi_product {
                let code = code.to_uppercase();
                match msi {
                    Some(set) if code.len() == 38 && !set.contains(&code) => (
                        Evidence {
                            kind: EvidenceKind::MsiProductNotRegistered,
                            detail: format!(
                                "Windows Installer product {code} is no longer registered"
                            ),
                        },
                        None,
                    ),
                    _ => continue,
                }
            } else {
                let raw = sc.target.trim().trim_matches('"');
                let target = expand_env(raw, &|n| self.view.env(n));
                // Unknown variables stay as %NAME%: then the path can't be judged.
                if raw.is_empty() || target.contains('%') || !gone(self.view, raw, &target) {
                    continue;
                }
                (
                    Evidence {
                        kind: EvidenceKind::TargetMissing,
                        detail: format!("Opens {target}, which no longer exists"),
                    },
                    Some(target),
                )
            };
            let verdict = match sc.place {
                ShortcutPlace::Startup => "Startup shortcut to a program that no longer exists.",
                ShortcutPlace::Desktop => "Desktop shortcut to a program that no longer exists.",
                ShortcutPlace::StartMenu => {
                    "Start menu shortcut to a program that no longer exists."
                }
            };
            let f = Finding::new(
                Target::Shortcut {
                    path: sc.path.clone(),
                },
                app,
                EvidenceClass::Proof,
                95,
                vec![evidence],
                verdict.into(),
            );
            let extra = pointed
                .filter(|t| self.in_windows_dir(t))
                .map(|_| "Points into the Windows folder; may be a Windows feature".to_string());
            self.add_with(f, extra);
        }
    }

    /// Scheduled tasks whose every action starts a program that is gone.
    fn tasks(&mut self) {
        let read = self.inv.tasks.clone();
        self.cover("scheduled_tasks", read.as_ref());
        let Ok(read) = read else { return };
        'task: for t in read.items {
            if t.programs.is_empty() || t.other_actions > 0 {
                continue;
            }
            let mut gone_programs = Vec::new();
            for raw in &t.programs {
                let quoted = format!("\"{}\"", raw.trim().trim_matches('"'));
                let CmdTarget::Path(exe) = self.resolve(&quoted) else {
                    continue 'task;
                };
                if !gone(self.view, raw, &exe) {
                    continue 'task;
                }
                gone_programs.push(exe);
            }
            let name = t.path.rsplit('\\').next().unwrap_or(&t.path).to_string();
            let evidence = gone_programs
                .iter()
                .map(|exe| Evidence {
                    kind: EvidenceKind::TargetMissing,
                    detail: format!("Starts {exe}, which no longer exists"),
                })
                .collect();
            let f = Finding::new(
                Target::Task {
                    path: t.path.clone(),
                },
                clean_app_name(&name),
                EvidenceClass::Proof,
                95,
                evidence,
                "Scheduled task for a program that no longer exists. It fails each time it runs."
                    .into(),
            );
            let extra = gone_programs
                .iter()
                .any(|e| self.in_windows_dir(e))
                .then(|| "Points into the Windows folder; may be a Windows feature".to_string());
            self.add_with(f, extra);
        }
    }

    /// App Paths entries whose program is gone.
    fn app_paths(&mut self) {
        let read = self.inv.app_paths.clone();
        self.cover("app_paths", read.as_ref());
        let Ok(read) = read else { return };
        for e in read.items {
            let raw = e.path.trim().trim_matches('"');
            if raw.is_empty() {
                continue;
            }
            let CmdTarget::Path(exe) = self.resolve(&format!("\"{raw}\"")) else {
                continue;
            };
            if !gone(self.view, raw, &exe) {
                continue;
            }
            let f = Finding::new(
                Target::RegKey {
                    hive: e.hive,
                    view: e.view,
                    key: e.key.clone(),
                },
                name_from_entry(&e.exe_name, &e.path),
                EvidenceClass::Proof,
                90,
                vec![Evidence {
                    kind: EvidenceKind::TargetMissing,
                    detail: format!("Points to {exe}, which no longer exists"),
                }],
                "Tells Windows where to find a program that no longer exists.".into(),
            );
            let extra = self
                .in_windows_dir(&exe)
                .then(|| "Points into the Windows folder; may be a Windows feature".to_string());
            self.add_with(f, extra);
        }
    }

    /// SharedDLLs counters for files that are gone.
    fn shared_dlls(&mut self) {
        let read = self.inv.shared.clone();
        self.cover("shared_dlls", read.as_ref());
        let Ok(read) = read else { return };
        for e in read.items {
            let raw = e.path.trim().trim_matches('"');
            let path = expand_env(raw, &|n| self.view.env(n));
            if path.contains('%') || !gone(self.view, raw, &path) {
                continue;
            }
            let f = Finding::new(
                Target::RegValue {
                    hive: e.hive,
                    view: e.view,
                    key: e.key.clone(),
                    name: e.path.clone(),
                },
                name_from_path(&path),
                EvidenceClass::Proof,
                90,
                vec![Evidence {
                    kind: EvidenceKind::TargetMissing,
                    detail: format!("Counts uses of {path}, which no longer exists"),
                }],
                "Shared DLL entry for a file that no longer exists.".into(),
            );
            let extra = self
                .in_windows_dir(&path)
                .then(|| "A file in the Windows folder; left to Windows".to_string());
            self.add_with(f, extra);
        }
    }

    /// "Open with" entries whose every command starts a program that is gone.
    fn open_with(&mut self) {
        let read = self.inv.open_with.clone();
        self.cover("open_with", read.as_ref());
        let Ok(read) = read else { return };
        'entry: for e in read.items {
            if e.commands.is_empty() {
                continue;
            }
            let mut gone_programs = Vec::new();
            for cmd in &e.commands {
                let CmdTarget::Path(exe) = self.resolve(cmd) else {
                    continue 'entry;
                };
                if !gone(self.view, cmd, &exe) {
                    continue 'entry;
                }
                if !gone_programs.contains(&exe) {
                    gone_programs.push(exe);
                }
            }
            let evidence = gone_programs
                .iter()
                .map(|exe| Evidence {
                    kind: EvidenceKind::TargetMissing,
                    detail: format!("Opens files with {exe}, which no longer exists"),
                })
                .collect();
            let f = Finding::new(
                Target::RegKey {
                    hive: e.hive,
                    view: e.view,
                    key: e.key.clone(),
                },
                name_from_path(&e.exe_name),
                EvidenceClass::Proof,
                90,
                evidence,
                "\"Open with\" option for a program that no longer exists.".into(),
            );
            let extra = gone_programs
                .iter()
                .any(|e| self.in_windows_dir(e))
                .then(|| "Points into the Windows folder; may be a Windows feature".to_string());
            self.add_with(f, extra);
        }
    }

    /// The current user's file types whose every command starts a program that
    /// is gone. File types can be shared between apps, so these are likely leftovers.
    fn file_types(&mut self) {
        let read = self.inv.file_types.clone();
        self.cover("user_file_types", read.as_ref());
        let Ok(read) = read else { return };
        'entry: for e in read.items {
            if e.commands.is_empty() {
                continue;
            }
            let mut gone_programs = Vec::new();
            for cmd in &e.commands {
                let CmdTarget::Path(exe) = self.resolve(cmd) else {
                    continue 'entry;
                };
                if !gone(self.view, cmd, &exe) {
                    continue 'entry;
                }
                if !gone_programs.contains(&exe) {
                    gone_programs.push(exe);
                }
            }
            let app = gone_programs
                .first()
                .map(|p| name_from_path(p))
                .unwrap_or_else(|| e.name.clone());
            let evidence = gone_programs
                .iter()
                .map(|exe| Evidence {
                    kind: EvidenceKind::TargetMissing,
                    detail: format!("Opens files with {exe}, which no longer exists"),
                })
                .collect();
            let f = Finding::new(
                Target::RegKey { hive: Hive::CurrentUser, view: RegView::Native64, key: e.key.clone() },
                app,
                EvidenceClass::Strong,
                60,
                evidence,
                format!("File type \"{}\" that opens with a program that no longer exists. Another app might still use this file type.", e.name),
            );
            let why = protect::shared_link(&f.target);
            self.add_with(f, why);
        }
    }

    /// Font entries whose font file (given as a full path) is gone.
    fn fonts(&mut self) {
        let read = self.inv.fonts.clone();
        self.cover("fonts", read.as_ref());
        let Ok(read) = read else { return };
        for e in read.items {
            let raw = e.file.trim().trim_matches('"');
            // A bare file name lives in the Windows Fonts folder: Windows' business.
            if !is_judgeable(raw) || !gone(self.view, raw, raw) {
                continue;
            }
            let f = Finding::new(
                Target::RegValue {
                    hive: e.hive,
                    view: e.view,
                    key: e.key.clone(),
                    name: e.name.clone(),
                },
                e.name.clone(),
                EvidenceClass::Proof,
                90,
                vec![Evidence {
                    kind: EvidenceKind::TargetMissing,
                    detail: format!("The font file {raw} no longer exists"),
                }],
                "Font entry for a font file that no longer exists.".into(),
            );
            let extra = self
                .in_windows_dir(raw)
                .then(|| "A font in the Windows folder; left to Windows".to_string());
            self.add_with(f, extra);
        }
    }
}

/// The app a shortcut belongs to: a Start menu shortcut is named after its
/// folder there (WinMerge's "User's Guide" belongs to WinMerge); otherwise
/// after the shortcut, or after its program's folder when that name says
/// nothing (setup, uninstall).
fn shortcut_app(sc: &residue_core::system::ShortcutEntry) -> String {
    if sc.place == ShortcutPlace::StartMenu {
        if let Some(dir) = residue_core::paths::parent(&sc.path) {
            let folder = residue_core::paths::file_name(&dir);
            if !matches!(
                folder.to_lowercase().as_str(),
                "programs" | "start menu" | "startup"
            ) {
                return folder.to_string();
            }
        }
    }
    name_from_entry(&sc.path, sc.target.trim().trim_matches('"'))
}
