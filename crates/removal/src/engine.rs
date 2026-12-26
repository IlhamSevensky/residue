//! The part that runs in the app or the command line itself.

use std::cell::{Cell, RefCell};
use std::fs;
use std::path::PathBuf;

use residue_core::channel::Channel;
use residue_core::history::OwnerHistory;
use residue_core::{Finding, Report, Target};
use residue_quarantine::{
    same_folder, scope_of, still_found, valid_batch, AllowList, Hooks, Manifest, NoSeal, OpError,
    Picked, Scope, Seal, Step, Store,
};
use residue_winops::account::{self, folder};
use residue_winops::machine::{lock_down, RegistrySeal};
use residue_winops::pipe::Helper;
use residue_winops::{inuse, WindowsOps};

use crate::helper::command_line;
use crate::message::*;
use crate::view::{merge, Entry, Removal};

/// A new scan that measures only the folders among `picked`.
pub fn fresh_scan(picked: &[Picked]) -> Report {
    let history = data_dir()
        .and_then(|d| fs::read_to_string(d.join("history.json")).ok())
        .map(|t| OwnerHistory::from_json(&t))
        .unwrap_or_default();
    let measure = picked
        .iter()
        .filter_map(|p| match &p.target {
            Target::Folder { path } => Some(path.clone()),
            _ => None,
        })
        .collect();
    let config = residue_scan::ScanConfig {
        roots: residue_winsys::protected_roots(&known),
        windows_dir: known("SystemRoot"),
        history,
        measure: Some(measure),
    };
    residue_scan::scan(&residue_winsys::WindowsView::new(), &config)
}

/// Windows' own answer first, the environment only for what it has none for.
fn known(name: &str) -> Option<String> {
    folder(name).or_else(|| std::env::var(name).ok())
}

/// `%LOCALAPPDATA%\Residue`, or `Residue Staging`.
fn data_dir() -> Option<PathBuf> {
    Some(PathBuf::from(folder("LOCALAPPDATA")?).join(Channel::current().data_dir_name()))
}

/// `%ProgramData%\Residue`, or `Residue Staging`; only administrators write there.
fn machine_dir() -> Option<PathBuf> {
    Some(PathBuf::from(folder("ProgramData")?).join(Channel::current().data_dir_name()))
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
    if let Some(local) = folder("LOCALAPPDATA") {
        parents.push(format!(r"{local}\Packages"));
    }
    let mut protected = residue_winsys::protected_roots(&known);
    protected
        .never_exact
        .extend(pick(&["DOCUMENTS", "DESKTOP", "SAVEDGAMES", "LOCALLOW"]));
    // Residue's own folders, where the quarantine itself is.
    protected.never_inside.extend(
        [data_dir(), machine_dir()]
            .into_iter()
            .flatten()
            .map(|d| d.to_string_lossy().into_owned()),
    );
    AllowList {
        protected,
        folder_parents: parents,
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
    profile: String,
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
            profile: folder("USERPROFILE").unwrap_or_default(),
            elevated: residue_winsys::WindowsView::new().is_elevated(),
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
        scope_of(target, &self.profile)
    }

    /// Whether removing this shows Windows' administrator question.
    pub fn asks_for_admin(&self, target: &Target) -> bool {
        !self.elevated && self.scope(target) == Scope::Machine
    }

    /// Why an item can't be selected, or `None` when it can.
    pub fn blocked(&self, f: &Finding) -> Option<String> {
        if let Some(why) = &f.protected {
            return Some(format!("Protected: {why}."));
        }
        if let Err(e) = self.guard(&f.target) {
            return Some(e.to_string());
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

    pub(crate) fn guard(&self, target: &Target) -> Result<(), OpError> {
        if self.scope(target) == Scope::User && !self.own_account {
            return Err(OpError::Refused(
                "Residue runs as another account, so it leaves your own items alone.".into(),
            ));
        }
        self.allow.check(target)
    }

    /// Runs `f` with one of the two stores, while no other Residue changes it.
    fn with_store<T>(
        &self,
        scope: Scope,
        change: bool,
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
                if self.scope(t) != scope {
                    return Err(OpError::Refused(
                        "It belongs to the other quarantine.".into(),
                    ));
                }
                self.guard(t)
            },
        };
        let _busy = if change {
            Some(lock(&store.root)?)
        } else {
            None
        };
        f(&store)
    }

    /// Removes items of one scope in this very process. `strict` also compares
    /// how strong the evidence is with what the user saw.
    pub(crate) fn remove_here(
        &self,
        scope: Scope,
        group: &str,
        picked: &[Picked],
        fresh: &Report,
        strict: bool,
        watch: &dyn Watch,
    ) -> Result<Manifest, OpError> {
        self.with_store(scope, true, |store| {
            store.remove(
                group,
                picked,
                &Hooks {
                    verify: &|p| check_now(fresh, p, strict),
                    progress: &|m| watch.progress(m),
                    stop: &|| watch.stop(),
                    step: &|s| crash_for_test(s),
                },
            )
        })
    }

    /// Removes the items: checks everything again, moves the user's own items,
    /// then asks for an administrator when something else is left.
    pub fn remove(&self, picked: Vec<Picked>, watch: &dyn Watch) -> Outcome {
        let mut out = Outcome {
            group: new_group(),
            ..Default::default()
        };
        watch.phase(Phase::Checking);
        let fresh = fresh_scan(&picked);
        let mut user = Vec::new();
        let mut machine = Vec::new();
        for p in in_order(picked) {
            // Checked before anyone is asked for permission.
            match self
                .guard(&p.target)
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
            let result = if scope == Scope::User || self.elevated {
                watch.phase(Phase::Working);
                self.remove_here(scope, &out.group, &items, &fresh, true, watch)
            } else {
                let job = Job::Remove {
                    group: out.group.clone(),
                    picked: items.clone(),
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

    /// Everything in quarantine. Reading never needs an administrator.
    pub fn list(&self) -> Vec<Entry> {
        let read = |scope| {
            self.with_store(scope, false, |s| Ok(s.list()))
                .unwrap_or_default()
        };
        let mut lists = Vec::new();
        for scope in [Scope::User, Scope::Machine] {
            if scope == Scope::Machine || self.own_account {
                lists.push((scope, read(scope)));
            }
        }
        merge(lists)
    }

    fn run(&self, scope: Scope, job: Job, watch: &dyn Watch) -> Result<Reply, OpError> {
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
            Job::Remove { group, picked } => {
                watch.phase(Phase::Checking);
                let fresh = fresh_scan(&picked);
                watch.phase(Phase::Working);
                let m = self.remove_here(scope, &group, &picked, &fresh, false, watch)?;
                Ok(Reply {
                    manifest: Some(m),
                    problems: Vec::new(),
                })
            }
            Job::Restore { batch, items } => self.with_store(scope, true, |s| {
                let (m, problems) = s.restore(&batch, items.as_deref())?;
                Ok(Reply {
                    manifest: Some(m),
                    problems,
                })
            }),
            Job::Delete { batch } => {
                self.with_store(scope, true, |s| s.delete(&batch).map(|()| Reply::default()))
            }
            Job::Discard { batch } => self.with_store(scope, true, |s| {
                s.discard(&batch).map(|()| Reply::default())
            }),
            Job::Settle { batch } => self.with_store(scope, true, |s| {
                Ok(Reply {
                    manifest: Some(s.settle(&batch)?),
                    problems: Vec::new(),
                })
            }),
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
        for m in &removal.records {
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
                items: items.clone(),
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

    /// Finishes the record of an interrupted removal. Moves nothing.
    pub fn settle(&self, removal: &Removal, watch: &dyn Watch) -> Result<(), OpError> {
        for m in removal.records.iter().filter(|m| m.interrupted()) {
            let batch = m.batch.clone();
            self.run(m.scope, Job::Settle { batch }, watch)?;
        }
        Ok(())
    }

    fn ask_helper(&self, job: &Job, watch: &dyn Watch) -> Result<Reply, OpError> {
        watch.phase(Phase::AskingForAdmin);
        let exe = std::env::current_exe().map_err(|e| OpError::Io(e.to_string()))?;
        let text = serde_json::to_string(job).map_err(|e| OpError::Io(e.to_string()))?;
        let mut helper = Helper::start(&exe, |pipe| command_line(pipe, &text)).map_err(|e| {
            if e == OpError::AccessDenied {
                OpError::Refused("Administrator permission was not given.".into())
            } else {
                e
            }
        })?;
        helper.pipe.send(&text)?;
        let stopped = Cell::new(false);
        let last = RefCell::new(None);
        loop {
            if watch.stop() && !stopped.replace(true) {
                let _ = helper.pipe.send(STOP);
            }
            match helper.pipe.poll() {
                Ok(Some(line)) => match serde_json::from_str(&line) {
                    Ok(FromHelper::Phase(p)) => watch.phase(p),
                    Ok(FromHelper::Progress(m)) => {
                        watch.progress(&m);
                        *last.borrow_mut() = Some(m);
                    }
                    Ok(FromHelper::Done(r)) => return r,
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
                            problems: Vec::new(),
                        }),
                        None => Err(lost("the administrator step")),
                    }
                }
            }
        }
    }

    fn reread(&self, m: &Manifest) -> Option<Manifest> {
        self.with_store(m.scope, false, |s| s.load(&m.batch)).ok()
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

/// Something that could not be restored. `n` is `None` when a whole half of the
/// removal could not even be opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub scope: Scope,
    pub n: Option<u32>,
    pub why: OpError,
}

fn lost(what: &str) -> OpError {
    OpError::Io(format!(
        "Residue lost contact with {what}. Open Quarantine to see what was moved."
    ))
}

/// The item itself, right now: still found, whole, unchanged and not running.
fn check_now(fresh: &Report, p: &Picked, strict: bool) -> Result<(), OpError> {
    if strict {
        still_found(fresh, p)?;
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
        same_folder(p, residue_winsys::folder_facts(path).as_ref())?;
        let inside = inuse::running_inside(path);
        if !inside.is_empty() {
            return Err(OpError::InUse(inuse::names(&inside)));
        }
    }
    Ok(())
}

/// What points to something goes before the thing itself, folders last.
fn in_order(mut picked: Vec<Picked>) -> Vec<Picked> {
    picked.sort_by_key(|p| match p.target {
        Target::Task { .. } => 0,
        Target::Service { .. } => 1,
        Target::RegValue { .. } => 2,
        Target::Shortcut { .. } | Target::File { .. } => 3,
        Target::RegKey { .. } => 4,
        Target::Folder { .. } => 5,
    });
    picked
}

/// Debug builds end at the step named in `RESIDUE_CRASH_AT`, as a power cut
/// would, so tests can look at what is left. Release builds have none of this.
fn crash_for_test(step: Step) {
    #[cfg(debug_assertions)]
    if std::env::var("RESIDUE_CRASH_AT").is_ok_and(|at| at == format!("{step:?}")) {
        std::process::exit(99);
    }
    let _ = step;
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
fn lock(root: &std::path::Path) -> Result<fs::File, OpError> {
    use std::os::windows::fs::OpenOptionsExt;
    fs::create_dir_all(root).map_err(|e| OpError::Io(e.to_string()))?;
    fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .share_mode(0)
        .open(root.join("busy.lock"))
        .map_err(|e| match e.raw_os_error() {
            Some(32) => OpError::Refused("Another Residue window is still working.".into()),
            Some(5) => OpError::AccessDenied,
            _ => OpError::Io(e.to_string()),
        })
}
