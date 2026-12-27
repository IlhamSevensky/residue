//! Selecting, removing, restoring and deleting: what the window's buttons do.
//! Everything that can take a while runs on a thread of its own.

use residue_text::tr;
use std::cell::RefCell;
use std::collections::HashSet;
use std::path::PathBuf;

use residue_core::app::AppRecord;
use residue_core::{Finding, Report, Target};
use residue_removal::{Ended, Entry, IgnoreList, OpError, Picked};
use slint::{ComponentHandle, SharedString};

use crate::desk::{desk, Kept};
use crate::{win, BusyButton, MainWindow, Pick, Screen};

mod closing;
mod details;
mod moving;
mod quarantine;
mod selection;

pub use closing::{ask_to_stop, is_busy, keeps_open};
pub use details::personal_files;
pub use moving::kind_of;
pub use quarantine::{tidy, when};
pub use selection::{can_still_move, merge, was_cut_off};

use closing::{stop, Asked, Doing};
use details::{choose_only_cache, view, viewed};
use moving::{review, start};
#[cfg(not(windows))]
pub use quarantine::show_refused;
use quarantine::{problem, removal_at, restore, run, save_copy};
use selection::{cut_off, picked_now, refresh, select_safe, show_scan, toggle, toggle_card};

/// What one app left behind, for the results screen.
#[derive(Clone)]
pub struct Left {
    pub record: AppRecord,
    pub report: Report,
    /// Bytes in its folders before and after.
    pub freed: (u64, u64),
    /// Other versions of it that are still installed.
    pub beside: Vec<String>,
}

#[derive(Default)]
struct State {
    /// The scan as it was; what is exported.
    full: Option<Report>,
    /// What an uninstalled app left, while the results screen shows that instead.
    left: Option<Left>,
    /// Deleted from Quarantine since these lists were made.
    deleted: Vec<Target>,
    /// Without what is in quarantine or ignored; what the screen shows. Numbers
    /// in the window are positions in here.
    shown: Vec<Finding>,
    blocked: Vec<Option<String>>,
    /// The findings behind each card.
    cards: Vec<Vec<usize>>,
    /// Ids of selected findings, and of folders whose details were viewed.
    picked: HashSet<String>,
    /// Ids of folders of which only the cache goes.
    only_cache: HashSet<String>,
    seen: HashSet<String>,
    entries: Vec<Entry>,
    details: Option<usize>,
    skipped: Vec<Picked>,
    /// The last removal, as its screen shows it.
    done: Option<moving::Done>,
    last_group: Option<String>,
    conflict_copy: Option<PathBuf>,
    conflict_kept: Option<Kept>,
    /// How many items of the restore at hand are back, and how many were asked for.
    progress: (usize, usize),
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

/// Writes every text of these screens again, in the language of now.
pub fn say_again(app: &MainWindow) {
    app.set_notice(SharedString::new());
    let done = with(|s| s.done.take());
    if let Some(done) = done {
        moving::show_done(app, &done);
        with(|s| s.done = Some(done));
    }
    refresh(app);
}

pub fn last_report() -> Option<Report> {
    with(|s| s.full.clone())
}

fn ignore_list() -> Option<IgnoreList> {
    desk().ignore_path().map(|p| IgnoreList::load(&p))
}

/// A scan has finished: only what is safe to remove starts selected.
pub fn new_report(app: &MainWindow, report: Report) {
    with(|s| {
        s.full = Some(report);
        s.left = None;
        s.deleted.clear();
        select_safe(s);
    });
    app.set_has_results(true);
    refresh(app);
}

/// Shows what an uninstalled app left, in place of the last scan.
pub fn show_left(app: &MainWindow, left: Left) {
    with(|s| {
        s.left = Some(left);
        select_safe(s);
    });
    refresh(app);
    app.set_screen(Screen::Results);
}

/// How many items of the app being reviewed can still be removed.
pub fn left_over() -> usize {
    with(|s| match s.left {
        Some(_) => s.blocked.iter().filter(|b| b.is_none()).count(),
        None => 0,
    })
}

/// Shows the newer list of the app under review, if there is one. What was
/// selected or viewed stays so.
pub fn update_left(app: &MainWindow, all: &[Left]) {
    let changed = with(|s| {
        let now = s.left.as_mut()?;
        let new = all
            .iter()
            .find(|l| l.record.app.id == now.record.app.id)?
            .clone();
        let targets =
            |r: &Report| -> Vec<Target> { r.findings.iter().map(|f| f.target.clone()).collect() };
        if targets(&now.report) == targets(&new.report) {
            return None;
        }
        let old = std::mem::replace(&mut now.report, new.report.clone()).findings;
        let moved = |ids: &HashSet<String>| -> HashSet<String> {
            let kept = |f: &&Finding| {
                old.iter()
                    .any(|o| o.target == f.target && ids.contains(&o.id))
            };
            let ids = new.report.findings.iter().filter(kept);
            ids.map(|f| f.id.clone()).collect()
        };
        s.picked = moved(&s.picked);
        s.only_cache = moved(&s.only_cache);
        s.seen = moved(&s.seen);
        Some(())
    });
    if changed.is_some() {
        refresh(app);
    }
}

/// The reason of an item that was never tried, as the store writes it down.
const BEFORE: &str = "Stopped before this item.";

/// Connects the window's buttons.
pub fn connect(app: &MainWindow) {
    let pick = app.global::<Pick>();
    on!(app, pick.on_toggle, |app, i| toggle(app, i as usize));
    on!(app, pick.on_toggle_card, |app, i| toggle_card(
        app, i as usize
    ));
    on!(app, pick.on_view, |app, i| view(app, i as usize));
    on!(app, app.on_review, |app| review(app));
    on!(app, app.on_details_only_cache, |app, on| choose_only_cache(
        app, on
    ));
    on!(app, app.on_details_ignore, |app| {
        if let (Some(f), Some(mut list)) = (viewed(), ignore_list()) {
            let saved = list
                .add(&f.target, &f.app_guess)
                .map_err(|e| OpError::Io(e.to_string()));
            refresh(app);
            problem(
                app,
                tr!("Couldn't save this."),
                saved,
                tr!(
                    "{0} is ignored and won't appear in later scans.",
                    f.app_guess
                ),
            );
        }
    });
    on!(app, app.on_stop_ignoring, |app| {
        if let Some(mut list) = ignore_list() {
            for i in list.items.clone() {
                let _ = list.remove(&i.target);
            }
            refresh(app);
        }
    });
    app.on_details_open_folder(|| {
        if let Some(Target::Folder { path }) = viewed().map(|f| f.target) {
            win::open_folder(path.as_ref());
        }
    });
    on!(app, app.on_start_removal, |app| start(app, picked_now()));
    on!(app, app.on_retry_removal, |app| {
        let again = with(|s| s.skipped.clone());
        start(app, again)
    });
    on!(app, app.on_stop_removal, |app| {
        ask_to_stop(Ended::Asked);
        app.set_work_stopping(true)
    });
    on!(app, app.on_keep_going, |app| {
        *stop() = None;
        app.set_closing_open(false)
    });
    on!(app, app.on_save_copy, |app, e| {
        let of = with(|s| match s.entries.get(e as usize) {
            Some(Entry::Damaged { scope, batch, .. }) => Some(Kept {
                scope: *scope,
                batch: batch.clone(),
                items: None,
            }),
            _ => None,
        });
        if let Some(what) = of {
            save_copy(app, what, Some(e));
        }
    });
    on!(app, app.on_save_conflict_copy, |app| {
        app.set_conflict_open(false);
        if let Some(what) = with(|s| s.conflict_kept.take()) {
            save_copy(app, what, None);
        }
    });
    on!(app, app.on_undo_removal, |app| {
        let last = with(|s| {
            let g = s.last_group.clone()?;
            s.entries.iter().find_map(|e| match e {
                Entry::Removal(r) if r.group == g => Some(r.clone()),
                _ => None,
            })
        });
        if let Some(r) = last {
            restore(app, r, None);
        }
    });
    on!(app, app.on_back_to_results, |app| {
        if !is_busy() {
            app.set_notice(SharedString::new());
            if app.get_of_app() && left_over() == 0 {
                app.invoke_back_to_apps();
            } else {
                app.set_screen(Screen::Results);
            }
        }
    });
    on!(app, app.on_show_leftovers, |app| {
        if !is_busy() && app.get_screen() != Screen::Scanning {
            app.set_notice(SharedString::new());
            show_scan(app);
            app.set_screen(if app.get_has_results() {
                Screen::Results
            } else {
                Screen::Home
            });
        }
    });
    on!(app, app.on_show_quarantine, |app| {
        if !is_busy() && app.get_screen() != Screen::Scanning {
            app.set_notice(SharedString::new());
            refresh(app);
            app.set_screen(Screen::Quarantine);
        }
    });
    on!(app, app.on_restore_item, |app, e, n| {
        if let Some(r) = removal_at(e) {
            let item = r.held().nth(n as usize).map(|(s, i)| (s, i.n));
            if let Some(item) = item {
                restore(app, r, Some(vec![item]));
            }
        }
    });
    on!(app, app.on_restore_removal, |app, e| {
        if let Some(r) = removal_at(e) {
            restore(app, r, None);
        }
    });
    on!(app, app.on_delete_removal, |app, e| {
        let Some(entry) = with(|s| s.entries.get(e as usize).cloned()) else {
            return;
        };
        let gone: Vec<Target> = match &entry {
            Entry::Removal(r) => r.held().map(|(_, i)| i.target.clone()).collect(),
            Entry::Damaged { .. } => Vec::new(),
        };
        run(
            app,
            Doing::Deleting,
            0,
            Asked {
                entry: e,
                button: BusyButton::Delete,
                item: -1,
            },
            move |note| match &entry {
                Entry::Removal(r) => desk().delete(r, note),
                Entry::Damaged { scope, batch, .. } => desk().discard(*scope, batch, note),
            },
            move |app, r| {
                if r.is_ok() {
                    // Else the lists would show them again: they are no longer
                    // in Quarantine, and nothing was scanned since.
                    with(|s| s.deleted.extend(gone));
                    refresh(app);
                }
                problem(
                    app,
                    tr!("Couldn't delete everything."),
                    r,
                    tr!("Deleted permanently."),
                )
            },
        )
    });
    app.on_open_quarantined(|e| {
        let folder = with(|s| match s.entries.get(e as usize) {
            Some(Entry::Damaged { folder, .. }) => Some(folder.clone()),
            _ => None,
        });
        if let Some(f) = folder {
            win::open_folder(&f);
        }
    });
    app.on_open_conflict_copy(|| {
        if let Some(p) = with(|s| s.conflict_copy.clone()) {
            win::open_folder(&p);
        }
    });
    let interrupted = || with(|s| cut_off(&s.entries).cloned());
    on!(app, app.on_interrupted_restore, |app| {
        if let Some(r) = interrupted() {
            // A restore goes on with what it was asked for, and nothing else.
            let left = r.to_restore();
            // There it shows how far it is; the other screens don't.
            app.set_screen(Screen::Quarantine);
            app.set_interrupted(SharedString::new());
            restore(app, r, (!left.is_empty()).then_some(left));
        }
    });
    on!(app, app.on_interrupted_dismiss, |app| {
        if let Some(r) = interrupted() {
            run(
                app,
                Doing::Noting,
                0,
                Asked::ELSEWHERE,
                move |note| desk().settle(&r, note),
                |app, r| problem(app, tr!("Couldn't update the record."), r, String::new()),
            );
        }
    });
    refresh(app);
}

#[cfg(all(test, not(windows)))]
mod tests {
    use residue_core::EvidenceClass;
    use residue_removal::Watch;

    use super::*;
    use residue_core::app::{AppIdentity, AppSource, RecordOrigin};

    struct Quiet;
    impl Watch for Quiet {}

    fn report(paths: &[&str]) -> Report {
        let finding = |(n, p): (usize, &&str)| {
            let target = Target::Folder { path: (*p).into() };
            let class = EvidenceClass::Strong;
            let mut f = Finding::new(target, "Reel".into(), class, 60, vec![], String::new());
            f.id = format!("u-{:04}", n + 1);
            f
        };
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
            findings: paths.iter().enumerate().map(finding).collect(),
        }
    }

    #[test]
    fn what_is_in_quarantine_is_not_left_to_review_until_it_is_back() {
        std::env::set_var("RESIDUE_PREVIEW_PACE", "0");
        let app = AppIdentity {
            id: "HKLM:64:Reel".into(),
            name: "Reel".into(),
            publisher: "Pinecone Studio".into(),
            version: String::new(),
            source: AppSource::Classic,
            all_users: true,
        };
        let (own, data) = (r"C:\Program Files\Pinecone\Reel", r"C:\ProgramData\Reel");
        let up = r"C:\Program Files\Pinecone";
        let mut left = Left {
            record: AppRecord::new(app, RecordOrigin::BeforeUninstall, String::new()),
            report: report(&[own, data]),
            freed: (0, 0),
            beside: vec![],
        };
        assert_eq!(can_still_move(&left), 2);
        let all = left.report.findings.iter().map(Picked::from).collect();
        assert_eq!(desk().remove(None, all, &Quiet).records.len(), 1);
        with(|s| s.entries = desk().list());
        assert_eq!(can_still_move(&left), 0, "all of it was moved");

        // The new look finds the emptied parent, and keeps what can come back.
        merge(&mut left.report, report(&[up]));
        let ids: Vec<&str> = left.report.findings.iter().map(|f| f.id.as_str()).collect();
        assert_eq!(ids, ["u-0001", "u-0002", "u-0003"]);
        assert_eq!(can_still_move(&left), 1);
        with(|s| s.entries.clear());
        assert_eq!(can_still_move(&left), 3, "restored");

        // Deleted for good: not found and not in Quarantine.
        merge(&mut left.report, report(&[]));
        assert_eq!(can_still_move(&left), 0);
    }
}
