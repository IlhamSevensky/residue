//! The part that runs in the app or the command line itself.

use std::cell::{Cell, RefCell};
use std::fs;
use std::path::PathBuf;

use residue_core::app::AppRecord;
use residue_core::channel::Channel;
use residue_core::history::OwnerHistory;
use residue_core::keep::{self, Kept};
use residue_core::paths::is_within;
use residue_core::{Finding, Report, Target};
use residue_quarantine::{
    same_folder, scope_of, still_found, valid_batch, AllowList, Ended, Fault, Hooks, Listed,
    Manifest, NoSeal, OpError, Picked, Reach, Scope, Seal, SharedPlaces, Step, Store, LESS_SURE,
};
use residue_winops::account::{self, folder};
use residue_winops::machine::{lock_down, RegistrySeal};
use residue_winops::pipe::Helper;
use residue_winops::{inuse, WindowsOps};

use crate::helper::command_line;
use crate::message::*;
use crate::own;
use crate::view::{merge, Entry, Removal, Unfinished};

/// How this PC is scanned, measuring only the folders in `measure` (all when none).
pub(crate) fn scan_config(measure: Option<Vec<String>>) -> residue_scan::ScanConfig {
    let history = owner_history();
    residue_scan::ScanConfig {
        roots: residue_winsys::protected_roots(&known),
        windows_dir: known("SystemRoot"),
        history,
        measure,
        recordings: recordings(),
        known: Default::default(),
    }
}

/// Why a scan came to nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoScan {
    /// Windows had nearly no memory left to give.
    Memory,
    Other(String),
}

impl std::fmt::Display for NoScan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NoScan::Memory => write!(
                f,
                "Windows has no memory left for the scan. Close some apps, then scan again. Nothing on this PC was changed."
            ),
            NoScan::Other(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for NoScan {}

/// When Windows can give less than this, a scan stops. Rust ends the program when it
/// gets no memory, and nothing can catch that afterwards.
const ENOUGH_MEMORY: u64 = 300 * 1024 * 1024;

fn memory_is_low() -> bool {
    let for_test = cfg!(debug_assertions) && std::env::var_os("RESIDUE_LOW_MEMORY").is_some();
    for_test || residue_winops::life::memory_left() < ENOUGH_MEMORY
}

/// Scans this PC and keeps the owner history for the next scan. An error says why
/// nothing could be looked for.
pub fn full_scan(progress: &dyn Fn(f32, &str)) -> Result<Report, NoScan> {
    struct Low;
    let watched = |done: f32, what: &str| {
        if memory_is_low() {
            // Straight out of whatever the scan is doing, without counting as an error.
            std::panic::resume_unwind(Box::new(Low));
        }
        progress(done, what);
    };
    let scan = std::panic::AssertUnwindSafe(|| scan_all(&watched));
    std::panic::catch_unwind(scan).unwrap_or_else(|e| {
        if e.is::<Low>() {
            Err(NoScan::Memory)
        } else {
            std::panic::resume_unwind(e)
        }
    })
}

fn scan_all(progress: &dyn Fn(f32, &str)) -> Result<Report, NoScan> {
    let may_save = history_is_free();
    let config = scan_config(None);
    let view = residue_winsys::WindowsView::for_scan();
    let (mut report, history) = residue_scan::scan_with_progress(&view, &config, progress);
    if let Some(why) = report.stopped() {
        return Err(NoScan::Other(format!(
            "Windows' list of installed apps couldn't be read ({why}). Without it Residue can't tell what is a leftover, so it stopped. Nothing was changed."
        )));
    }
    Engine::new().mark_view_only(&mut report, None);
    if may_save {
        save_history(&history);
    }
    Ok(report)
}

/// The owner history's file name, which is also how its seal is kept.
const HISTORY_SEAL: &str = "history.json";

fn history_path() -> Option<PathBuf> {
    data_dir().map(|d| d.join(HISTORY_SEAL))
}

/// Something may hold the history file just now. A scan works without it, but what is
/// learned then must not take the place of what is in there.
fn history_is_free() -> bool {
    history_path().is_none_or(|p| !matches!(keep::read(&p, OwnerHistory::parse), Kept::Busy(_)))
}

/// Adds to the history, outside of a scan.
pub(crate) fn add_to_history(add: impl FnOnce(&mut OwnerHistory)) {
    if history_is_free() {
        let mut history = owner_history();
        add(&mut history);
        save_history(&history);
    }
}

fn save_history(history: &OwnerHistory) {
    if let (Some(path), Ok(text)) = (history_path(), serde_json::to_vec_pretty(history)) {
        // Seal it as Residue's own, so the next scan can tell it from one a program forged.
        if keep::write(&path, &text, |b| OwnerHistory::parse(b).is_some()).is_ok() {
            residue_core::app::AppRecord::seal(HISTORY_SEAL, &text);
        }
    }
}

/// Which installed app used which folder, as earlier scans saw it. Trusted only when sealed as
/// Residue's own, because the file sits where a program of the person's could write it.
pub fn owner_history() -> OwnerHistory {
    let Some(p) = history_path() else {
        return OwnerHistory::default();
    };
    keep::read(&p, |b| {
        let mut h = OwnerHistory::parse(b)?;
        h.trusted = residue_core::app::blob_is_ours(HISTORY_SEAL, b);
        Some(h)
    })
    .or_new()
}

/// Forgets it. The next scan starts a new one.
pub fn clear_owner_history() {
    residue_core::app::AppRecord::forget_seal(HISTORY_SEAL);
    if let Some(p) = history_path() {
        let _ = keep::forget(&p);
    }
}

/// The records of installations that Residue watched.
pub fn recordings() -> Vec<AppRecord> {
    let mut all = data_dir()
        .map(|d| crate::uninstall::Records::new(&d).all())
        .unwrap_or_default();
    all.retain(|r| !r.installs.is_empty());
    // Any program of the person can write one, and what a scan says of a folder can be read by
    // all of them.
    let seen = account::with_usual_rights(|| {
        for r in &mut all {
            r.items.retain(|i| crate::uninstaller::may_see(&i.target));
        }
        Ok(())
    });
    match seen {
        Ok(()) => all,
        Err(_) => Vec::new(),
    }
}

/// A new scan that measures only the folders among `picked`. For what an
/// uninstalled app left behind, `app` is its record, and only that is looked at.
pub fn fresh_scan(picked: &[Picked], app: Option<&AppRecord>) -> Report {
    let measure = picked
        .iter()
        .filter_map(|p| match p.listed() {
            Target::Folder { path } => Some(path),
            _ => None,
        })
        .collect();
    let config = scan_config(Some(measure));
    let view = residue_winsys::WindowsView::for_scan();
    match app {
        None => residue_scan::scan(&view, &config),
        Some(rec) => residue_scan::review::report(&view, &config, rec),
    }
}

/// Windows' own answer first, the environment only for what it has none for.
fn known(name: &str) -> Option<String> {
    folder(name).or_else(|| std::env::var(name).ok())
}

/// `%LOCALAPPDATA%\Residue`, or `Residue Staging`.
pub fn data_dir() -> Option<PathBuf> {
    Some(PathBuf::from(folder("LOCALAPPDATA")?).join(Channel::current().data_dir_name()))
}

/// Where a person keeps files of their own.
pub fn documents() -> PathBuf {
    folder("Documents").map(PathBuf::from).unwrap_or_default()
}

/// `%ProgramData%\Residue`, or `Residue Staging`; only administrators write there.
pub(crate) fn machine_dir() -> Option<PathBuf> {
    Some(PathBuf::from(folder("ProgramData")?).join(Channel::current().data_dir_name()))
}

/// Every `Maker\App` folder of the known apps list, at its place on this PC.
fn known_nested() -> std::sync::Arc<[String]> {
    use residue_scan::known::{Known, Place};
    static ALL: std::sync::OnceLock<std::sync::Arc<[String]>> = std::sync::OnceLock::new();
    ALL.get_or_init(|| {
        let known = Known::default();
        let mut out = Vec::new();
        for (place, inside) in known.nested() {
            let bases: &[&str] = match place {
                Place::Local | Place::Programs => &["LOCALAPPDATA"],
                Place::Roaming => &["APPDATA"],
                Place::LocalLow => &["LOCALLOW"],
                Place::ProgramData => &["ProgramData"],
                Place::ProgramFiles => &["ProgramFiles", "ProgramFiles(x86)"],
            };
            for base in bases.iter().filter_map(|b| folder(b)) {
                out.push(match place {
                    Place::Programs => format!(r"{base}\Programs\{inside}"),
                    _ => format!(r"{base}\{inside}"),
                });
            }
        }
        out.into()
    })
    .clone()
}

fn allow_list() -> AllowList {
    let pick = |names: &[&str]| names.iter().filter_map(|n| folder(n)).collect::<Vec<_>>();
    let mut parents = pick(&[
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramData",
        "APPDATA",
        "LOCALAPPDATA",
        "LOCALLOW",
    ]);
    // Store app data, apps installed for one user, and what setups keep.
    if let Some(local) = folder("LOCALAPPDATA") {
        parents.extend(["Packages", "Programs", "Package Cache"].map(|d| format!(r"{local}\{d}")));
    }
    if let Some(all) = folder("ProgramData") {
        parents.push(format!(r"{all}\Package Cache"));
    }
    let caches = residue_core::caches::CACHES
        .iter()
        .filter_map(|c| Some(c.full_path(&folder(c.base.variable())?)))
        .collect();
    let mut protected = residue_winsys::protected_roots(&known);
    protected
        .never_exact
        .extend(pick(&["DOCUMENTS", "DESKTOP", "SAVEDGAMES", "LOCALLOW"]));
    // Residue's own folders, where the quarantine itself is.
    for base in ["LOCALAPPDATA", "ProgramData", "ProgramFiles"] {
        for channel in [Channel::Prod, Channel::Staging] {
            let name = channel.data_dir_name();
            let own = folder(base).map(|b| format!(r"{b}\{name}"));
            protected.never_inside.extend(own);
        }
    }
    AllowList {
        reach: Reach::Scan,
        shared: SharedPlaces {
            common_files: pick(&["CommonProgramFiles", "CommonProgramFiles(x86)"]),
            temp: folder("LOCALAPPDATA")
                .map(|l| format!(r"{l}\Temp"))
                .unwrap_or_default(),
            profile: folder("USERPROFILE").unwrap_or_default(),
            crash_reports: folder("LOCALAPPDATA")
                .map(|l| format!(r"{l}\CrashDumps"))
                .unwrap_or_default(),
        },
        protected,
        folder_parents: parents,
        known_nested: known_nested(),
        caches,
        menu_roots: pick(&["PROGRAMS", "COMMONPROGRAMS"]),
        shortcut_roots: pick(&[
            "PROGRAMS",
            "COMMONPROGRAMS",
            "STARTUP",
            "COMMONSTARTUP",
            "DESKTOP",
            "PUBLICDESKTOP",
        ]),
    }
}

pub struct Engine {
    allow: AllowList,
    /// The profile, then the person's folders that can lie elsewhere.
    own: Vec<String>,
    elevated: bool,
    /// Whether HKCU and AppData here are those of the person at the desktop.
    own_account: bool,
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

impl Engine {
    pub fn new() -> Self {
        use residue_core::system::SystemView;
        Engine {
            allow: allow_list(),
            // Any program of the person can move these somewhere else.
            own: [
                "USERPROFILE",
                "DESKTOP",
                "PROGRAMS",
                "STARTUP",
                "APPDATA",
                "LOCALAPPDATA",
                "LOCALLOW",
            ]
            .into_iter()
            .filter_map(folder)
            .collect(),
            elevated: residue_winsys::WindowsView::new().is_elevated() && !helper_for_test(),
            own_account: account::is_desktop_user(),
        }
    }

    /// Uses the administrator helper even when it isn't needed, to test it.
    pub fn always_ask(mut self) -> Self {
        self.elevated = false;
        self
    }

    /// Whether this program may change the machine's part without a helper.
    pub fn is_elevated(&self) -> bool {
        self.elevated
    }

    /// False when Residue runs as administrator in another account than the
    /// person at the desktop uses. Its scan is then about that other account.
    pub fn is_own_account(&self) -> bool {
        self.own_account
    }

    pub fn scope(&self, target: &Target) -> Scope {
        scope_of(target, &self.own)
    }

    /// Whether removing this shows Windows' administrator question.
    pub fn asks_for_admin(&self, target: &Target) -> bool {
        !self.elevated && self.scope(target) == Scope::Machine
    }

    /// Why an item can't be selected, or `None` when it can.
    pub fn blocked(&self, f: &Finding) -> Option<String> {
        self.blocked_for(f, None)
    }

    /// Notes which items are only listed: things of a kind or in a place Residue
    /// doesn't remove, and tasks and services it could not restore. `app` as in [`Engine::blocked_for`].
    pub fn mark_view_only(&self, report: &mut Report, app: Option<&AppRecord>) {
        for f in report.findings.iter_mut().filter(|f| f.protected.is_none()) {
            let why = match self.guard(&f.target, reach_of(app)) {
                Err(e) => Some(e.to_string()),
                Ok(()) => self
                    .on_another_drive(&f.target)
                    .or_else(|| residue_winops::never_moves(&f.target)),
            };
            if why.is_some() {
                f.view_only = why;
                f.would_preselect = false;
            }
        }
        // What starts a program in a folder that stays has to stay too.
        let stays = report.findings.iter().filter(|f| f.view_only.is_some());
        let stays: Vec<String> = stays
            .filter_map(|f| match &f.target {
                Target::Folder { path } => Some(path.clone()),
                _ => None,
            })
            .collect();
        for f in report.findings.iter_mut().filter(|f| f.protected.is_none()) {
            let used = |dir: &&String| f.starts.iter().any(|p| is_within(p, dir));
            if let Some(dir) = stays.iter().find(used) {
                f.protected = Some(format!("Starts a program in {dir}, which stays"));
                f.would_preselect = false;
            }
        }
    }

    /// Why a folder can't be moved as a whole: Quarantine is on another drive.
    fn on_another_drive(&self, target: &Target) -> Option<String> {
        let Target::Folder { path } = target else {
            return None;
        };
        let store = match self.scope(target) {
            Scope::User => data_dir(),
            Scope::Machine => machine_dir(),
        }?;
        let drive = |p: &str| p.chars().next().map(|c| c.to_ascii_lowercase());
        (drive(path) != drive(&store.to_string_lossy()))
            .then(|| "It is on another drive than Quarantine, so it can only be viewed.".into())
    }

    /// Like [`Engine::blocked`], for what the app on a record left behind.
    pub fn blocked_for(&self, f: &Finding, app: Option<&AppRecord>) -> Option<String> {
        if let Some(why) = &f.protected {
            return Some(format!("Protected: {why}."));
        }
        if f.view_only.is_some() {
            return f.view_only.clone();
        }
        if let Err(e) = self.guard(&f.target, reach_of(app)) {
            return Some(e.to_string());
        }
        if let Some(why) = self.on_another_drive(&f.target) {
            return Some(why);
        }
        match (&f.target, &f.contents) {
            (Target::Folder { .. }, Some(c)) if c.cloud > 0 => {
                Some("Some files in it are only in the cloud.".into())
            }
            (Target::Folder { .. }, Some(c)) if c.complete => None,
            (Target::Folder { .. }, _) if self.elevated => {
                Some("Some files in it can't be read.".into())
            }
            (Target::Folder { .. }, _) => {
                Some("Some files in it can't be read. Run as administrator and scan again.".into())
            }
            _ => None,
        }
    }

    pub(crate) fn guard(&self, target: &Target, reach: Reach) -> Result<(), OpError> {
        if self.scope(target) == Scope::User && !self.own_account {
            return Err(OpError::Refused(
                "Residue runs as another account, so it leaves your own items alone.".into(),
            ));
        }
        let allow = AllowList {
            reach,
            ..self.allow.clone()
        };
        allow.check(target)
    }

    /// Runs `f` with one of the two stores, while no other Residue changes it. The
    /// person's own store is worked on with the person's usual rights.
    fn with_store<T>(
        &self,
        scope: Scope,
        change: bool,
        reach: Reach,
        f: impl FnOnce(&Store) -> Result<T, OpError>,
    ) -> Result<T, OpError> {
        let work = || self.in_store(scope, change, reach, f);
        match scope {
            Scope::User => account::with_usual_rights(work),
            Scope::Machine => work(),
        }
    }

    fn in_store<T>(
        &self,
        scope: Scope,
        change: bool,
        reach: Reach,
        f: impl FnOnce(&Store) -> Result<T, OpError>,
    ) -> Result<T, OpError> {
        let no_folder = || OpError::Io("Windows did not say where app data is kept.".into());
        let (base, sealed): (PathBuf, Box<dyn Seal>) = match scope {
            Scope::User => (data_dir().ok_or_else(no_folder)?, Box::new(NoSeal)),
            Scope::Machine => (
                machine_dir().ok_or_else(no_folder)?,
                Box::new(RegistrySeal::current()),
            ),
        };
        if change && scope == Scope::Machine {
            lock_down(&base)?;
        }
        let store = Store {
            root: base.join("quarantine"),
            scope,
            ops: &WindowsOps,
            seal: sealed.as_ref(),
            guard: &|t| {
                // Until December 2026 a desktop outside the profile counted as everyone's.
                let old = scope_of(t, &self.own[..self.own.len().min(1)]);
                if self.scope(t) != scope && old != scope {
                    return Err(OpError::Refused(
                        "It belongs to the other quarantine.".into(),
                    ));
                }
                self.guard(t, reach.clone())
            },
        };
        // Threads of this program take turns; another program is told to wait.
        static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _turn = change.then(|| TURN.lock().unwrap_or_else(|e| e.into_inner()));
        let _busy = if change {
            Some(lock(&store.root, scope)?)
        } else {
            None
        };
        f(&store)
    }

    /// Removes items of one scope in this very process. `strict` also compares
    /// how strong the evidence is with what the user saw.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn remove_here(
        &self,
        scope: Scope,
        (group, partner): (&str, Option<&str>),
        picked: &[Picked],
        fresh: &Report,
        app: Option<&AppRecord>,
        strict: bool,
        watch: &dyn Watch,
    ) -> Result<Manifest, OpError> {
        self.with_store(scope, true, reach_of(app), |store| {
            store.remove_with(
                group,
                partner,
                picked,
                &Hooks {
                    // Only looks, and has to see as much as the scan did.
                    verify: &|p| residue_winsys::own_rights(|| check_now(fresh, p, strict)),
                    progress: &|m| watch.progress(m),
                    stop: &|| watch.stop().then(|| watch.why()),
                    step: &|s| step_for_test(s),
                },
            )
        })
    }

    /// Removes the items: checks everything again, moves the user's own items,
    /// then asks for an administrator when something else is left.
    pub fn remove(&self, picked: Vec<Picked>, watch: &dyn Watch) -> Outcome {
        self.remove_for(None, picked, watch)
    }

    /// Like [`Engine::remove`], for what the app on a record left behind.
    pub fn remove_for(
        &self,
        app: Option<&AppRecord>,
        picked: Vec<Picked>,
        watch: &dyn Watch,
    ) -> Outcome {
        let mut out = Outcome {
            group: new_group(),
            ..Default::default()
        };
        watch.phase(Phase::Checking);
        let fresh = fresh_scan(&picked, app);
        let mut user = Vec::new();
        let mut machine = Vec::new();
        for p in in_order(picked) {
            // Checked before anyone is asked for permission.
            match self
                .guard(&p.target, reach_of(app))
                .and_then(|()| check_now(&fresh, &p, true))
            {
                Err(e) => out.refused.push((p, e)),
                Ok(()) if self.scope(&p.target) == Scope::User => user.push(p),
                Ok(()) => machine.push(p),
            }
        }
        for (scope, items) in [(Scope::User, user), (Scope::Machine, machine)] {
            if items.is_empty() {
                continue;
            }
            if watch.stop() {
                let e = OpError::Refused("Stopped before this item.".into());
                out.refused
                    .extend(items.into_iter().map(|p| (p, e.clone())));
                continue;
            }
            let partner = out.records.first().map(|m| m.batch.clone());
            let result = if scope == Scope::User || self.elevated {
                watch.phase(Phase::Working);
                let group = (out.group.as_str(), partner.as_deref());
                self.remove_here(scope, group, &items, &fresh, app, true, watch)
            } else {
                let job = Job::Remove {
                    group: out.group.clone(),
                    partner,
                    picked: items.clone(),
                    app: app.cloned().map(Box::new),
                };
                self.ask_helper(&job, watch)
                    .and_then(|r| r.manifest.ok_or_else(|| lost("the removal")))
            };
            match result {
                Ok(m) => out.records.push(m),
                Err(e) => out
                    .refused
                    .extend(items.into_iter().map(|p| (p, e.clone()))),
            }
        }
        out
    }

    /// Everything in quarantine. Reading never needs an administrator. A quarantine that
    /// can't be looked at now is an entry too: whoever deletes one has to know that it isn't
    /// empty.
    pub fn list(&self) -> Vec<Entry> {
        let read = |scope| {
            let list = self.with_store(scope, false, Reach::Scan, |s| s.list());
            list.unwrap_or_else(|_| {
                let base = match scope {
                    Scope::User => data_dir(),
                    Scope::Machine => machine_dir(),
                };
                vec![Listed::Damaged {
                    batch: String::new(),
                    folder: base.unwrap_or_default().join("quarantine"),
                    why: residue_quarantine::unread().to_string(),
                    fault: Fault::Unread,
                }]
            })
        };
        let mut lists = Vec::new();
        for scope in [Scope::User, Scope::Machine] {
            if scope == Scope::Machine || self.own_account {
                lists.push((scope, read(scope)));
            }
        }
        merge(lists)
    }

    /// What is left of removals that are done with, where this program may change it.
    fn left_over(&self) -> Vec<(Scope, String)> {
        let mut out = Vec::new();
        for scope in [Scope::User, Scope::Machine] {
            let may = match scope {
                Scope::User => self.own_account,
                Scope::Machine => self.elevated,
            };
            let found = self.with_store(scope, false, Reach::Restore, |s| Ok(s.left_over()));
            out.extend(
                found
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|_| may)
                    .map(|b| (scope, b)),
            );
        }
        out
    }

    pub fn needs_tidying(&self) -> bool {
        !self.left_over().is_empty()
    }

    /// Finishes deletions that were cut off. It can take a while, so the quarantine is
    /// free again between two of them.
    pub fn tidy(&self) {
        for (scope, batch) in self.left_over() {
            let _ = self.with_store(scope, true, Reach::Restore, |s| {
                s.tidy(&batch);
                Ok(())
            });
        }
    }

    /// How a removal, or a restore of it, was cut off. Changes nothing.
    pub fn unfinished(&self, r: &Removal) -> Option<Unfinished> {
        r.unfinished(|m| self.settled(m), |m| self.restarted_since(m))
    }

    /// What really happened to the items of a record that broke off.
    pub fn settled(&self, m: &Manifest) -> Option<Manifest> {
        self.with_store(m.scope, false, Reach::Restore, |s| s.settled(&m.batch))
            .ok()
    }

    /// Copies the files of these items to `to`, or everything that is left of a removal
    /// whose record can't be used. Returns how many there are, and how many could not be
    /// copied.
    pub fn save_copy(
        &self,
        scope: Scope,
        batch: &str,
        items: Option<&[u32]>,
        to: &std::path::Path,
    ) -> Result<(u64, usize), OpError> {
        // Residue's own folders go when Residue is removed.
        let real = |p: &std::path::Path| {
            let real = fs::canonicalize(p).unwrap_or(p.into());
            real.to_string_lossy().into_owned()
        };
        let own = [data_dir(), machine_dir()];
        if own.iter().flatten().any(|o| is_within(&real(to), &real(o))) {
            return Err(OpError::Refused(
                "This folder belongs to Residue. Choose another one, such as Documents.".into(),
            ));
        }
        // The person can choose any folder, also one that another program can change. Only
        // administrators can look into the quarantine for everyone.
        let write = |f: &mut dyn FnMut() -> std::io::Result<()>| {
            let mut why = None;
            let done = account::with_usual_rights(|| {
                why = f().err();
                Ok(())
            });
            match why {
                Some(e) => Err(e),
                None => done.map_err(|e| std::io::Error::other(e.to_string())),
            }
        };
        self.with_store(scope, false, Reach::Restore, |s| {
            s.copy_out(batch, items, to, &write)
                .map(|(n, left)| (n, left.len()))
        })
    }

    /// Whether Windows has started again since this record was last written.
    fn restarted_since(&self, m: &Manifest) -> bool {
        let written = self
            .folder_of(m)
            .and_then(|d| fs::metadata(d.join("manifest.json")).ok())
            .and_then(|m| m.modified().ok());
        written.is_some_and(|t| t < residue_winsys::started())
    }

    pub(crate) fn run(&self, scope: Scope, job: Job, watch: &dyn Watch) -> Result<Reply, OpError> {
        if scope == Scope::User || self.elevated {
            watch.phase(Phase::Working);
            self.run_here(scope, job, watch)
        } else {
            self.ask_helper(&job, watch)
        }
    }

    pub(crate) fn run_here(
        &self,
        scope: Scope,
        job: Job,
        watch: &dyn Watch,
    ) -> Result<Reply, OpError> {
        match job {
            // The helper scans for itself and does not know what the user's own
            // programs use, so there it only has to find the items at all.
            Job::Remove {
                group,
                partner,
                picked,
                app,
            } => {
                watch.phase(Phase::Checking);
                let app = app.as_deref();
                let fresh = fresh_scan(&picked, app);
                watch.phase(Phase::Working);
                let m = self.remove_here(
                    scope,
                    (&group, partner.as_deref()),
                    &picked,
                    &fresh,
                    app,
                    false,
                    watch,
                )?;
                Ok(Reply {
                    manifest: Some(m),
                    ..Reply::default()
                })
            }
            Job::Restore { batch, items } => self.with_store(scope, true, Reach::Restore, |s| {
                let hooks = Hooks {
                    progress: &|m| watch.progress(m),
                    stop: &|| watch.stop().then(|| watch.why()),
                    step: &|s| step_for_test(s),
                    ..Hooks::none()
                };
                // The person's entries can start what is in a folder for everyone.
                let beside = || match scope {
                    Scope::User => self.with_store(Scope::Machine, false, Reach::Restore, |s| {
                        s.free_names(None, &batch)
                    }),
                    Scope::Machine => Ok(Vec::new()),
                };
                let (m, problems) = s.restore_beside(&batch, items.as_deref(), &beside, &hooks)?;
                Ok(Reply {
                    manifest: Some(m),
                    problems,
                    ..Reply::default()
                })
            }),
            Job::Delete { batch } => self.with_store(scope, true, Reach::Restore, |s| {
                s.delete(&batch).map(|()| Reply::default())
            }),
            Job::Discard { batch } => self.with_store(scope, true, Reach::Restore, |s| {
                s.discard(&batch).map(|()| Reply::default())
            }),
            Job::Settle { batch } => self.with_store(scope, true, Reach::Restore, |s| {
                Ok(Reply {
                    manifest: Some(s.dismiss(&batch)?),
                    ..Reply::default()
                })
            }),
            Job::Install {
                dir,
                desktop,
                record,
                sha256,
            } => {
                let wanted = own::Wanted {
                    dir: &dir,
                    desktop,
                    record,
                };
                own::install_here(&wanted, Some(&sha256), &[], watch).map(|aside| Reply {
                    aside,
                    ..Reply::default()
                })
            }
            Job::Record { on } => own::record_apps_here(on).map(|()| Reply::default()),
            Job::Update { feed, from } => {
                own::update_here(feed.as_deref(), from, watch).map(|()| Reply::default())
            }
            Job::Uninstall {
                held,
                batches,
                program,
                keep,
                from,
            } => own::uninstall_here(self, (held, &batches), program, keep, from, watch)
                .map(|()| Reply::default()),
        }
    }

    /// Restores a whole removal, or only the items in `which`. The result says
    /// what could not be restored.
    pub fn restore(
        &self,
        removal: &Removal,
        which: Option<&[(Scope, u32)]>,
        watch: &dyn Watch,
    ) -> Vec<Problem> {
        let mut problems = Vec::new();
        // The folders for everyone first: the person's own entries can start what is in them.
        let mut records: Vec<&Manifest> = removal.records.iter().collect();
        records.sort_by_key(|m| m.scope != Scope::Machine);
        for m in records {
            let items: Option<Vec<u32>> = which.map(|w| {
                w.iter()
                    .filter(|(s, _)| *s == m.scope)
                    .map(|(_, n)| *n)
                    .collect()
            });
            if items.as_ref().is_some_and(Vec::is_empty) {
                continue;
            }
            let job = Job::Restore {
                batch: m.batch.clone(),
                items,
            };
            match self.run(m.scope, job, watch) {
                Ok(r) => problems.extend(r.problems.into_iter().map(|(n, why)| Problem {
                    scope: m.scope,
                    n: Some(n),
                    why,
                })),
                Err(why) => problems.push(Problem {
                    scope: m.scope,
                    n: None,
                    why,
                }),
            }
        }
        problems
    }

    /// Deletes a removal permanently.
    pub fn delete(&self, removal: &Removal, watch: &dyn Watch) -> Result<(), OpError> {
        for m in &removal.records {
            let batch = m.batch.clone();
            self.run(m.scope, Job::Delete { batch }, watch)?;
        }
        Ok(())
    }

    /// Deletes a removal whose record is damaged, with everything it holds.
    pub fn discard(&self, scope: Scope, batch: &str, watch: &dyn Watch) -> Result<(), OpError> {
        let batch = batch.to_string();
        self.run(scope, Job::Discard { batch }, watch).map(|_| ())
    }

    /// Finishes the record of an interrupted removal or restore, and forgets that it was
    /// cut off. Moves nothing.
    pub fn settle(&self, removal: &Removal, watch: &dyn Watch) -> Result<(), OpError> {
        let cut = |m: &&Manifest| m.interrupted() || m.ended.is_some();
        for m in removal.records.iter().filter(cut) {
            let batch = m.batch.clone();
            self.run(m.scope, Job::Settle { batch }, watch)?;
        }
        Ok(())
    }

    fn ask_helper(&self, job: &Job, watch: &dyn Watch) -> Result<Reply, OpError> {
        watch.phase(Phase::AskingForAdmin);
        let text = serde_json::to_string(job).map_err(|e| OpError::Io(e.to_string()))?;
        let mut helper = Helper::start(|pipe| command_line(pipe, &text)).map_err(|e| {
            if e == OpError::AccessDenied {
                OpError::Refused("Administrator permission was not given.".into())
            } else {
                e
            }
        })?;
        helper.pipe.send(&text)?;
        let stopped = Cell::new(false);
        let last = RefCell::new(None);
        let mut ours = None;
        loop {
            if watch.stop() && !stopped.replace(true) {
                let _ = helper.pipe.send(&text_of(&ToHelper::Stop(watch.why())));
            }
            match helper.pipe.poll() {
                Ok(Some(line)) => match serde_json::from_str(&line) {
                    Ok(FromHelper::Phase(p)) => watch.phase(p),
                    Ok(FromHelper::Progress(m)) => {
                        watch.progress(&m);
                        *last.borrow_mut() = Some(m);
                    }
                    Ok(FromHelper::Share(done, what)) => watch.share(done, &what),
                    Ok(FromHelper::BeforeLast) => {
                        ours = watch.before_last().err();
                        helper.pipe.send(&text_of(&match ours {
                            None => ToHelper::Go,
                            Some(_) => ToHelper::Stop(Ended::Asked),
                        }))?;
                    }
                    Ok(FromHelper::Done(r)) => return ours.map_or(r, Err),
                    Err(_) => return Err(lost("the administrator step")),
                },
                Ok(None) if helper.is_running() => {
                    std::thread::sleep(std::time::Duration::from_millis(30));
                }
                // Ended without an answer: what it wrote down is what counts.
                _ => {
                    return match last.take() {
                        Some(m) => Ok(Reply {
                            manifest: self.reread(&m).or(Some(m)),
                            ..Reply::default()
                        }),
                        None => Err(lost("the administrator step")),
                    }
                }
            }
        }
    }

    fn reread(&self, m: &Manifest) -> Option<Manifest> {
        self.with_store(m.scope, false, Reach::Scan, |s| s.load(&m.batch))
            .ok()
    }

    /// Folder of a removal's items, to show it in File Explorer.
    pub fn folder_of(&self, m: &Manifest) -> Option<PathBuf> {
        let base = match m.scope {
            Scope::User => data_dir(),
            Scope::Machine => machine_dir(),
        }?;
        valid_batch(&m.batch).then(|| base.join("quarantine").join(&m.batch))
    }

    /// Where the list of ignored items is kept.
    pub fn ignore_path(&self) -> Option<PathBuf> {
        data_dir().map(|d| d.join("ignored.json"))
    }
}

/// What the allow-list adds: the things on the record of the app, if any.
fn reach_of(app: Option<&AppRecord>) -> Reach {
    match app {
        None => Reach::Scan,
        Some(r) => Reach::App(r.items.iter().map(|i| i.target.clone()).collect()),
    }
}

/// Something that could not be restored. `n` is `None` when a whole half of the
/// removal could not even be opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub scope: Scope,
    pub n: Option<u32>,
    pub why: OpError,
}

fn text_of(m: &ToHelper) -> String {
    serde_json::to_string(m).unwrap_or_default()
}

fn lost(what: &str) -> OpError {
    OpError::Io(format!(
        "Residue lost contact with {what}. Open Quarantine to see what was moved."
    ))
}

/// Says which app has a file of the folder open, when that is why Residue is less sure.
fn who_has_it_open(p: &Picked, e: OpError) -> OpError {
    let Target::Folder { path } = &p.target else {
        return e;
    };
    if e != OpError::Refused(LESS_SURE.into()) {
        return e;
    }
    match residue_winsys::who_has_open(path.as_ref(), 1_000, true) {
        names if names.is_empty() => e,
        names => OpError::InUse(names),
    }
}

/// The item itself, right now: still found, whole, unchanged and not running.
fn check_now(fresh: &Report, p: &Picked, strict: bool) -> Result<(), OpError> {
    if strict {
        still_found(fresh, p).map_err(|e| who_has_it_open(p, e))?;
    } else {
        still_found(
            fresh,
            &Picked {
                class: residue_core::EvidenceClass::Weak,
                ..p.clone()
            },
        )?;
    }
    if let Target::Folder { path } = &p.target {
        let facts = residue_winsys::folder_facts(path);
        same_folder(p, facts.as_ref())?;
        // A Start menu folder goes only while it is empty.
        let in_menu = allow_list().is_menu_folder(path);
        if in_menu && facts.is_none_or(|c| c.files > 0) {
            return Err(OpError::Refused("There is something in it again.".into()));
        }
        let inside = inuse::running_inside(path);
        if !inside.is_empty() {
            return Err(OpError::InUse(inuse::names(&inside)));
        }
    }
    Ok(())
}

/// Debug builds end at the step named in `RESIDUE_CRASH_AT`, as a power cut
/// would, so tests can look at what is left. `RESIDUE_SLOW` makes each item take that
/// many milliseconds. Release builds have none of this.
fn step_for_test(step: Step) {
    #[cfg(debug_assertions)]
    {
        if std::env::var("RESIDUE_CRASH_AT").is_ok_and(|at| at == format!("{step:?}")) {
            std::process::exit(99);
        }
        let slow = std::env::var("RESIDUE_SLOW")
            .ok()
            .and_then(|ms| ms.parse().ok());
        if let (Some(ms), Step::RecordWritten | Step::RestoreWritten) = (slow, step) {
            std::thread::sleep(std::time::Duration::from_millis(ms));
        }
    }
    let _ = step;
}

/// Debug builds use the administrator helper where it isn't needed when a test asks
/// for it. The helper itself has to know that it is an administrator.
fn helper_for_test() -> bool {
    cfg!(debug_assertions)
        && std::env::var_os("RESIDUE_USE_HELPER").is_some()
        && std::env::args().nth(1).as_deref() != Some(crate::HELPER_ARG)
}

fn new_group() -> String {
    let now = std::time::SystemTime::now();
    let nanos = now
        .duration_since(std::time::SystemTime::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    format!("{}-{nanos:08x}", residue_core::time::file_stamp(now))
}

/// Held while a store is changed; a second Residue then says so and waits its turn.
pub(crate) fn lock(root: &std::path::Path, scope: Scope) -> Result<fs::File, OpError> {
    use residue_quarantine::Ops;
    use std::os::windows::fs::OpenOptionsExt;
    fs::create_dir_all(root).map_err(|e| OpError::Io(e.to_string()))?;
    // Whoever may open the file can keep everyone out for as long as they like, so in the
    // administrators' quarantine nobody else may.
    let root = &match scope {
        Scope::User => root.to_path_buf(),
        Scope::Machine => root.join("lock"),
    };
    if scope == Scope::Machine && !root.is_dir() {
        let made = WindowsOps.make_private(root);
        made.map_err(|e| OpError::Io(e.to_string()))?;
    }
    fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .share_mode(0)
        .open(root.join("busy.lock"))
        .map_err(|e| match e.raw_os_error() {
            Some(32) => OpError::Refused("Another Residue window is still working.".into()),
            Some(5) => OpError::AccessDenied,
            Some(112) => OpError::Full,
            _ => OpError::Io(e.to_string()),
        })
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// Any program can tell Windows that they are somewhere else, where an administrator can
    /// do more than the person.
    #[test]
    fn the_persons_data_is_theirs_wherever_it_is() {
        let e = Engine::new();
        for name in ["APPDATA", "LOCALAPPDATA", "LOCALLOW"] {
            assert!(e.own.contains(&folder(name).unwrap()), "{name}");
        }
    }

    #[test]
    fn nothing_of_residue_itself_can_be_moved() {
        let roots = allow_list().protected;
        for base in ["LOCALAPPDATA", "ProgramData", "ProgramFiles"] {
            for name in ["Residue", "Residue Staging"] {
                let at = format!(r"{}\{name}", folder(base).unwrap());
                assert!(roots.never_inside.contains(&at), "{at}");
            }
        }
    }
}
