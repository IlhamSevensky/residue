//! Uninstalling one app: record it, run its own uninstaller, see whether it is
//! gone, and find what it left behind.

use std::cell::Cell;
use std::fs;
use std::time::{Duration, Instant, SystemTime};

use residue_core::app::*;
use residue_core::history::OwnerHistory;
use residue_core::paths::is_within;
use residue_core::system::SystemView;
use residue_core::{EvidenceKind, Finding, Target};
use residue_quarantine::OpError;
use residue_scan::apps::{self, AppList, Others};
use residue_scan::review;
use residue_winops::inuse;
use residue_winops::launch::{self, Ended, Follow};
use residue_winsys::WindowsView;

use crate::engine::{data_dir, scan_config};
use crate::uninstall::*;

/// How long the installed apps may take to notice that an app is gone.
const SETTLE: Duration = Duration::from_secs(5);
/// How often they are read while a launcher is at work.
const LOOK: Duration = Duration::from_secs(2);

pub struct Uninstaller {
    records: Records,
    view: WindowsView,
}

impl Uninstaller {
    /// `None` when Windows doesn't say where app data is kept.
    pub fn new() -> Option<Self> {
        Some(Uninstaller {
            records: Records::new(&data_dir()?),
            view: WindowsView::new(),
        })
    }

    pub fn apps(&self) -> AppList {
        apps::installed_apps(&self.view, &scan_config(Some(Vec::new())))
    }

    /// Reads what belongs to the app. Changes nothing.
    pub fn before(&self, app: &InstalledApp) -> Before {
        let mut record = apps::record_app(&self.view, &scan_config(None), app);
        // A recording of its installation knows more, also after a first try to
        // uninstall it was saved over that recording.
        if let Some(mut old) = self.records.load(&app.identity.id) {
            if old.origin != RecordOrigin::InstallRecording {
                old.items.retain(|i| {
                    let seen = [
                        EvidenceKind::CreatedDuringInstall,
                        EvidenceKind::LinkedDuringInstall,
                        EvidenceKind::AppearedDuringInstall,
                    ];
                    i.evidence.iter().any(|e| seen.contains(&e.kind))
                });
            }
            record.take_over(old);
        }
        let mut running: Vec<String> = Vec::new();
        for i in &record.items {
            if let Target::Folder { path } = &i.target {
                running.extend(inuse::names(&inuse::running_inside(path)));
            }
        }
        running.sort();
        running.dedup();
        Before { record, running }
    }

    /// Runs the app's own uninstaller and waits. `seen` is the app as it was
    /// shown to the user: when its command is another by now, nothing is started.
    pub fn run(
        &self,
        seen: &InstalledApp,
        record: &mut AppRecord,
        stop: &dyn Fn() -> bool,
    ) -> Result<Uninstalled, OpError> {
        let list = self.apps();
        let now = list
            .apps
            .iter()
            .find(|a| a.identity.id == seen.identity.id)
            .ok_or_else(|| OpError::Refused("It is no longer among the installed apps.".into()))?;
        if now.way != seen.way {
            return Err(OpError::Refused(
                "Its uninstall command changed since you opened it. Open it again.".into(),
            ));
        }
        if let Some(why) = &now.refused {
            return Err(OpError::Refused(why.clone()));
        }
        // On disk before anything starts: afterwards nobody can tell any more.
        record.state = RecordState::Uninstalling;
        self.keep(record)?;
        let waiting_before = self.restart_changes(record);

        let answer = self.start(now, record, stop);
        let answer = match answer {
            Ok(a) => a,
            Err(e) => {
                record.state = RecordState::Installed;
                self.keep(record)?;
                return Err(e);
            }
        };
        let since = Instant::now();
        let mut installed = self.installed(&record.app);
        let mut others = self.others(record).same;
        while (installed != Some(false) || !others.is_empty())
            && answer != Answer::NotAllowed
            && answer != Answer::Left
            && since.elapsed() < SETTLE
        {
            std::thread::sleep(Duration::from_millis(500));
            installed = self.installed(&record.app);
            others = self.others(record).same;
        }
        let waiting = self.restart_changes(record) > waiting_before;
        if installed == Some(false) && others.is_empty() {
            self.look_again(record);
        }
        let result = judge(record.app.source, answer, installed, waiting, others);
        record.state = match &result {
            Uninstalled::Gone => RecordState::Gone {
                without_uninstaller: false,
            },
            Uninstalled::NeedsRestart => RecordState::AwaitingRestart {
                booted_at: residue_core::time::rfc3339(booted_at()),
            },
            Uninstalled::NotUninstalled(_) => RecordState::Installed,
            // The review comes when the last of them is gone.
            Uninstalled::StillRunning | Uninstalled::OthersLeft(_) => RecordState::Uninstalling,
        };
        self.keep(record)?;
        Ok(result)
    }

    fn start(
        &self,
        app: &InstalledApp,
        record: &AppRecord,
        stop: &dyn Fn() -> bool,
    ) -> Result<Answer, OpError> {
        let dir = app
            .install_dir
            .clone()
            .or_else(|| review::folders(record).into_iter().next());
        let follow = Follow {
            app_dir: dir.as_deref(),
            stop,
            normal: !app.identity.all_users,
        };
        let ended = |e: Ended| match e {
            Ended::Finished { code } => Answer::Ended(code),
            Ended::NotAllowed => Answer::NotAllowed,
            Ended::LeftRunning => Answer::Left,
        };
        match (&app.way, app.identity.source) {
            (UninstallWay::Msi(code), _) => launch::msi(code, &follow).map(ended),
            (UninstallWay::Package(name), _) => {
                launch::package(name).map(|()| Answer::Ended(Some(0)))
            }
            (UninstallWay::Steam(id), _) => {
                launch::open(&format!("steam://uninstall/{id}"))?;
                Ok(self.watch_list(&record.app, stop))
            }
            // The launcher itself stays open, so only the list can tell.
            (UninstallWay::Command(c), AppSource::Epic) => {
                if !launch::start_only(c)? {
                    return Ok(Answer::NotAllowed);
                }
                Ok(self.watch_list(&record.app, stop))
            }
            (UninstallWay::EpicLauncher, _) => {
                launch::open("com.epicgames.launcher://")?;
                Ok(self.watch_list(&record.app, stop))
            }
            (UninstallWay::Command(c), _) => launch::command(c, &follow).map(ended),
            (UninstallWay::Missing, _) => {
                Err(OpError::Refused("Its uninstaller is missing.".into()))
            }
        }
    }

    fn watch_list(&self, app: &AppIdentity, stop: &dyn Fn() -> bool) -> Answer {
        let mut last = Instant::now();
        loop {
            if stop() {
                return Answer::Left;
            }
            if last.elapsed() >= LOOK {
                if self.installed(app) == Some(false) {
                    return Answer::Ended(None);
                }
                last = Instant::now();
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    fn installed(&self, app: &AppIdentity) -> Option<bool> {
        apps::still_installed(&self.view, &scan_config(Some(Vec::new())), app)
    }

    /// Other lines in Installed apps that are the same app.
    pub fn others(&self, record: &AppRecord) -> Others {
        apps::others(&self.view, &scan_config(Some(Vec::new())), record)
    }

    /// Treats the app as gone though it is still listed, because its uninstaller
    /// is missing or did not work. Changes nothing but the record.
    pub fn without_uninstaller(&self, record: &mut AppRecord) -> Result<(), OpError> {
        self.look_again(record);
        record.state = RecordState::Gone {
            without_uninstaller: true,
        };
        self.keep(record)
    }

    /// What the app left behind; empty while it is still installed.
    pub fn leftovers(&self, record: &AppRecord) -> Vec<Finding> {
        review::leftovers(&self.view, &scan_config(None), record)
    }

    /// [`Uninstaller::leftovers`] as a report, for `Engine::remove_for`.
    pub fn report(&self, record: &AppRecord) -> residue_core::Report {
        let mut report = review::report(&self.view, &scan_config(None), record);
        crate::Engine::new().mark_view_only(&mut report, Some(record));
        report
    }

    /// Adds what is only found now that the app is gone.
    fn look_again(&self, record: &mut AppRecord) {
        apps::look_again(&self.view, &scan_config(Some(Vec::new())), record);
    }

    pub fn records(&self) -> &Records {
        &self.records
    }

    /// Bytes in the app's folders when it was recorded, and now.
    pub fn freed(&self, record: &AppRecord) -> (u64, u64) {
        review::freed(&self.view, record)
    }

    /// Uninstalls that ended while Residue was not looking: apps that are gone
    /// now and can be reviewed. Called when the app starts.
    pub fn catch_up(&self) -> Vec<AppRecord> {
        let mut out = Vec::new();
        for mut r in self.records.unfinished() {
            let restarted = match &r.state {
                RecordState::AwaitingRestart { booted_at: then } => {
                    residue_core::time::rfc3339(booted_at() - Duration::from_secs(60)) > *then
                }
                _ => true,
            };
            if !restarted {
                continue;
            }
            match self.installed(&r.app) {
                Some(false) if !self.others(&r).same.is_empty() => {}
                Some(false) => {
                    self.look_again(&mut r);
                    r.state = RecordState::Gone {
                        without_uninstaller: false,
                    };
                    if self.keep(&r).is_ok() {
                        out.push(r);
                    }
                }
                // Still at work, perhaps. After a day it was called off.
                Some(true)
                    if r.recorded_at
                        < residue_core::time::rfc3339(
                            SystemTime::now() - Duration::from_secs(86_400),
                        ) =>
                {
                    r.state = RecordState::Installed;
                    let _ = self.keep(&r);
                }
                _ => {}
            }
        }
        out
    }

    /// How many changes to the app's folders wait for a restart.
    fn restart_changes(&self, record: &AppRecord) -> usize {
        let folders = review::folders(record);
        self.view
            .restart_changes()
            .iter()
            .filter(|p| folders.iter().any(|f| is_within(p, f)))
            .count()
    }

    fn keep(&self, record: &AppRecord) -> Result<(), OpError> {
        self.records
            .save(record)
            .map_err(|e| OpError::Io(format!("The app's record could not be saved: {e}")))?;
        // So that a normal scan months from now still knows whose folder it was.
        // Only a help: without it that scan just says less.
        let done = Cell::new(false);
        let _ = data_dir().map(|d| d.join("history.json")).map(|p| {
            let mut h = fs::read_to_string(&p)
                .map(|t| OwnerHistory::from_json(&t))
                .unwrap_or_default();
            let today: String = record.recorded_at.chars().take(10).collect();
            for i in record.items.iter().filter(|i| i.used_by.is_empty()) {
                if let Target::Folder { path } = &i.target {
                    let name = residue_core::names::clean_app_name(&record.app.name);
                    h.record(path, &name, &today);
                    done.set(true);
                }
            }
            if done.get() {
                if let Ok(t) = serde_json::to_string_pretty(&h) {
                    let _ = fs::write(&p, t);
                }
            }
        });
        Ok(())
    }
}

/// When Windows last started. Counted from its uptime, which keeps running over
/// "Shut down" with fast startup, exactly like the changes that wait for a real
/// restart.
fn booted_at() -> SystemTime {
    // SAFETY: only reads a counter.
    let up = unsafe { windows::Win32::System::SystemInformation::GetTickCount64() };
    SystemTime::now() - Duration::from_millis(up)
}
