//! The scan: reads sources through a [`SystemView`], runs the detectors and
//! builds the [`Report`]. Read-only: nothing on the machine is changed.
//!
//! [`scan_with_progress`] shows the order: `proofs` looks for things that point to a
//! missing program, `unclaimed` for folders and keys that nothing uses, and the other
//! modules for one kind of leftover each.
#![forbid(unsafe_code)]

use std::collections::HashSet;
use std::time::SystemTime;

use residue_core::cmdline::{resolve, CmdTarget};
use residue_core::paths::{is_judgeable, is_within};
use residue_core::protect::{self, ProtectedRoots};
use residue_core::system::{DriveKind, PathState, SystemView};
use residue_core::*;

pub mod apps;
mod caches;
mod classes;
mod installers;
pub mod known;
mod launchers;
mod links;
mod proofs;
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
    let __p = std::time::Instant::now();
    let inv = Inventory::read(view, progress);
    eprintln!("PROF inventory_read {:?}", __p.elapsed());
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
        started: Default::default(),
        called: Default::default(),
        running: Default::default(),
        remembered: Default::default(),
    }
    .with_recordings();
    s.coverage
        .push(Coverage::read("owner_history", config.history.owners.len()));
    // Without the list of installed apps every app would look uninstalled.
    if let Err(e) = &s.inv.uninstall {
        let e = e.clone();
        s.cover::<()>("uninstall_entries", Err(&e));
        return (s.report(), config.history.clone());
    }
    progress(0.45, "Checking Windows Installer…");
    let mut __q = std::time::Instant::now();
    macro_rules! __t {
        ($n:expr) => {{
            eprintln!("PROF {} {:?}", $n, __q.elapsed());
            __q = std::time::Instant::now();
        }};
    }
    let msi = s.msi_products();
    __t!("msi_products");
    s.run_values();
    __t!("run_values");
    s.uninstall_entries(msi.as_ref());
    __t!("uninstall_entries");
    s.services();
    __t!("services");
    s.shortcuts(msi.as_ref());
    __t!("shortcuts");
    s.tasks();
    __t!("tasks");
    s.app_paths();
    s.shared_dlls();
    s.open_with();
    s.file_types();
    s.fonts();
    __t!("app_paths..fonts");
    links::sounds(&mut s);
    links::firewall(&mut s);
    links::names_of_programs(&mut s);
    links::default_apps(&mut s);
    __t!("links");
    progress(0.55, "Checking folders…");
    unclaimed::detect(&mut s, progress);
    __t!("unclaimed::detect");
    recorded::detect(&mut s);
    __t!("recorded::detect");
    s.of_two_apps();
    __t!("of_two_apps");
    review::placed_by_installed(&mut s);
    __t!("review::placed_by_installed");
    classes::detect(&mut s);
    __t!("classes::detect");
    progress(0.92, "Checking setup files…");
    installers::package_cache(&mut s, msi.as_ref());
    installers::records(&mut s, msi.as_ref());
    __t!("installers");
    progress(0.94, "Checking developer caches…");
    caches::detect(&mut s);
    __t!("caches::detect");
    progress(0.99, "Preparing results…");
    let mut history = std::mem::take(&mut s.history);
    // Residue itself built this one in this scan, so it is its own.
    history.trusted = true;
    (s.report(), history)
}

impl Scan<'_> {
    /// Keeps what an app that is gone used, when it holds something of one that is installed.
    fn of_two_apps(&mut self) {
        let mut all = std::mem::take(&mut self.findings);
        for f in &mut all {
            let by_name = f.evidence.iter().any(|e| {
                [EvidenceKind::OwnerUninstalled, EvidenceKind::KnownAppGone].contains(&e.kind)
            });
            if by_name && f.protected.is_none() {
                f.protected = review::used_inside(self, &f.target, &f.app_guess);
                *f = f.clone().settle();
            }
        }
        self.findings = all;
    }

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
/// that does not exist. Unreadable, network, removable or absent drives give `false`. So
/// does a short name (`C:\PROGRA~1`) that leads nowhere: a drive can lose all of those while
/// everything on it stays.
pub fn surely_missing(view: &dyn SystemView, path: &str) -> bool {
    is_judgeable(path)
        && !has_short_name(path)
        && view.drive_kind(path) == DriveKind::Fixed
        && view.path_state(path) == PathState::Missing
}

fn has_short_name(path: &str) -> bool {
    path.match_indices('~')
        .any(|(i, _)| path[i + 1..].starts_with(|c: char| c.is_ascii_digit()))
}

/// Like [`surely_missing`], but when the command used `%ProgramFiles%` it also
/// needs the `Program Files (x86)` spelling to be gone, because a 32-bit program
/// sees that variable as the x86 folder.
///
/// And an entry for everyone that names a place each person has their own of, such as
/// `%LocalAppData%`, can still work for someone else.
fn gone(view: &dyn SystemView, whose: Whose, raw: &str, path: &str) -> bool {
    if whose == Whose::Everyones && residue_core::paths::names_own_place(raw)
        || !surely_missing(view, path)
    {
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

/// Who an entry is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Whose {
    /// The person whose Residue this is.
    Mine,
    /// Everyone on this PC, or someone else.
    Everyones,
}

impl Whose {
    pub(crate) fn of(hive: Option<Hive>) -> Self {
        match hive {
            Some(Hive::CurrentUser) => Whose::Mine,
            _ => Whose::Everyones,
        }
    }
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
    named: std::cell::OnceCell<Source<residue_core::system::NamedFiles>>,
    firewall: std::cell::OnceCell<Source<residue_core::system::FirewallRule>>,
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
            named: Default::default(),
            firewall: Default::default(),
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
    /// What starts programs, with the names in its path, see `proofs::seems_there`.
    started: std::cell::OnceCell<Vec<(String, String)>>,
    /// What the things of an app on a record are called, see `apps::record::names_of`.
    called: std::cell::RefCell<Option<apps::Called>>,
    /// The programs running now, read once: a scan asks for them many times (every leftover
    /// entry checks whether something above its folder still runs), and enumerating them is not
    /// free.
    running: std::cell::OnceCell<Result<Vec<String>, residue_core::system::SourceError>>,
    /// The programs this user opened before (MuiCache and the like), read once for the same
    /// reason: the read is large and a scan asks for it many times.
    remembered: std::cell::OnceCell<Vec<String>>,
}

impl Scan<'_> {
    /// The programs running now, read from the machine once and kept for the rest of the scan.
    pub(crate) fn running_programs(
        &self,
    ) -> &Result<Vec<String>, residue_core::system::SourceError> {
        self.running.get_or_init(|| self.view.running_programs())
    }
    /// The programs this user opened before, read from the machine once and kept.
    pub(crate) fn remembered_programs(&self) -> &[String] {
        self.remembered
            .get_or_init(|| self.view.remembered_programs())
    }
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
            started: Default::default(),
            called: Default::default(),
            running: Default::default(),
            remembered: Default::default(),
        }
    }
}

impl Scan<'_> {
    /// Whether a program belongs to the app that is looked past. A folder that only a recording
    /// names can be that of a tool which came with the app, and which the person uses.
    pub(crate) fn past(&self, program: &str) -> bool {
        self.without.is_some_and(|r| {
            r.items.iter().any(|i| {
                let more = |e: &Evidence| !e.kind.is_from_a_recording();
                matches!(&i.target, Target::Folder { path } if is_within(program, path))
                    && i.evidence.iter().any(more)
            })
        })
    }

    pub(crate) fn resolve(&self, cmd: &str) -> CmdTarget {
        let env = |n: &str| self.view.env(n);
        let exists = |p: &str| self.view.path_state(p);
        resolve(cmd, &env, &exists)
    }

    /// What is inside a folder, unless this scan leaves it out.
    pub(crate) fn facts(&self, path: &str) -> Option<FolderFacts> {
        self.wants_measured(path)
            .then(|| self.view.folder_facts(path))
            .flatten()
    }

    /// Whether this scan is set to measure the folder at `path`. When it is, [`facts`] coming
    /// back empty means the folder could not be read, not that it was left out.
    pub(crate) fn wants_measured(&self, path: &str) -> bool {
        self.config
            .measure
            .as_ref()
            .is_none_or(|m| m.iter().any(|p| p.eq_ignore_ascii_case(path)))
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

    /// What Windows keeps about programs, with the files it names.
    pub(crate) fn named_files(&self) -> &Source<residue_core::system::NamedFiles> {
        self.inv.named.get_or_init(|| self.view.named_files())
    }

    pub(crate) fn firewall_rules(&self) -> &Source<residue_core::system::FirewallRule> {
        self.inv.firewall.get_or_init(|| self.view.firewall_rules())
    }

    pub(crate) fn cover<T>(
        &mut self,
        source: &str,
        read: Result<&residue_core::system::Read<T>, &residue_core::system::SourceError>,
    ) {
        let c = match read {
            Ok(r) if r.errors.is_empty() => Coverage::read(source, r.items.len()),
            Ok(r) => Coverage {
                source: source.into(),
                status: CoverageStatus::Partial,
                items: r.items.len(),
                reason: Some(r.errors.join("; ")),
            },
            Err(e) => Coverage::skipped(source, e.reason.clone()),
        };
        self.coverage.push(c);
    }

    fn msi_products(&mut self) -> Option<HashSet<String>> {
        match self.view.msi_product_codes() {
            Ok(codes) => {
                self.coverage
                    .push(Coverage::read("msi_products", codes.len()));
                Some(codes.into_iter().map(|c| c.to_uppercase()).collect())
            }
            Err(e) => {
                self.coverage
                    .push(Coverage::skipped("msi_products", e.reason));
                None
            }
        }
    }

    /// Applies the protected rules (plus an extra reason, if any) and stores the finding.
    pub(crate) fn add_with(&mut self, mut f: Finding, extra: Option<String>) {
        f.protected = protect::check(&f.target, &self.config.roots).or(extra);
        self.findings.push(f.settle());
    }
}
