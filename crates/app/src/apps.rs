//! The Apps screens: the installed apps, uninstalling one, and what comes after.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use residue_core::app::*;
use residue_core::{Report, Target};
use residue_removal::{Before, OpError, Uninstalled};
use residue_scan::apps::AppList;
use residue_scan::summary::{format_size, initials};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::removal::{self, Left};
use crate::results::{plural, tint};
use crate::{life, win, AppRow, Ask, Ending, MainWindow, Ui};

/// What these screens need: the real thing on Windows, made-up apps elsewhere.
trait Shelf {
    fn apps(&self) -> AppList;
    fn before(&self, app: &InstalledApp) -> Before;
    fn run(
        &self,
        app: &InstalledApp,
        record: &mut AppRecord,
        stop: &dyn Fn() -> bool,
    ) -> Result<Uninstalled, OpError>;
    fn without_uninstaller(&self, record: &mut AppRecord) -> Result<(), OpError>;
    fn report(&self, record: &AppRecord) -> Report;
    fn freed(&self, record: &AppRecord) -> (u64, u64);
    /// Other versions of the app that are still installed.
    fn beside(&self, record: &AppRecord) -> Vec<String>;
    fn catch_up(&self) -> Vec<AppRecord>;
}

#[cfg(windows)]
impl Shelf for residue_removal::Uninstaller {
    fn apps(&self) -> AppList {
        self.apps()
    }
    fn before(&self, app: &InstalledApp) -> Before {
        self.before(app)
    }
    fn run(
        &self,
        app: &InstalledApp,
        record: &mut AppRecord,
        stop: &dyn Fn() -> bool,
    ) -> Result<Uninstalled, OpError> {
        self.run(app, record, stop)
    }
    fn without_uninstaller(&self, record: &mut AppRecord) -> Result<(), OpError> {
        self.without_uninstaller(record)
    }
    fn report(&self, record: &AppRecord) -> Report {
        self.report(record)
    }
    fn freed(&self, record: &AppRecord) -> (u64, u64) {
        self.freed(record)
    }
    fn beside(&self, record: &AppRecord) -> Vec<String> {
        self.others(record).beside
    }
    fn catch_up(&self) -> Vec<AppRecord> {
        self.catch_up()
    }
}

#[cfg(windows)]
fn shelf() -> Option<impl Shelf> {
    residue_removal::Uninstaller::new()
}

#[cfg(not(windows))]
fn shelf() -> Option<impl Shelf> {
    Some(fake::Fake)
}

#[derive(Default)]
struct State {
    list: Vec<InstalledApp>,
    loaded: bool,
    /// The app in the dialog, or being uninstalled.
    current: Option<InstalledApp>,
    record: Option<AppRecord>,
    /// Goes up with every dialog, so that a late answer to an old one is dropped.
    asked: u64,
    folder: Option<PathBuf>,
    /// Uninstalled apps with something left to review; the first is on screen.
    pending: Vec<Left>,
    /// Where the uninstall ended while another screen was open.
    waiting_screen: Option<i32>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

static UNINSTALLING: AtomicBool = AtomicBool::new(false);

pub fn is_uninstalling() -> bool {
    UNINSTALLING.load(Ordering::SeqCst)
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

/// Runs something slow on a thread of its own, then the rest in the window.
fn slow<T: Send + 'static>(
    app: &MainWindow,
    job: impl FnOnce() -> T + Send + 'static,
    after: impl FnOnce(&MainWindow, T) + Send + 'static,
) {
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let _awake = life::stay_awake();
        let result = life::guard("apps", job);
        let _ = weak.upgrade_in_event_loop(move |app| match result {
            Some(r) => after(&app, r),
            None => {
                UNINSTALLING.store(false, Ordering::SeqCst);
                app.set_apps_loading(false);
                if app.get_screen() == 7 {
                    app.set_screen(6);
                }
                life::tell(
                    &app,
                    "This stopped before it finished. Nothing was moved to Quarantine.",
                );
            }
        });
    });
}

fn date(iso: &str) -> Option<String> {
    let n = |a: usize, b: usize| iso.get(a..b)?.parse::<u16>().ok();
    Some(removal::day(n(0, 4)?, n(5, 7)?, n(8, 10)?))
}

/// `Orbitcast Labs · 4.2.1 · Steam`
fn about(a: &InstalledApp, last: Option<String>) -> String {
    let i = &a.identity;
    [
        Some(i.publisher.clone()),
        Some(i.version.clone()),
        Some(a.identity.source.label().to_string()),
        last,
    ]
    .into_iter()
    .flatten()
    .filter(|p| !p.trim().is_empty())
    .collect::<Vec<_>>()
    .join(" · ")
}

/// Which apps to show and in which order: 0 by name, 1 the largest first, 2 the
/// newest first. What has no size or date comes last.
fn arrange(list: &[InstalledApp], query: &str, sort: i32) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    let mut out: Vec<usize> = (0..list.len())
        .filter(|&i| {
            let id = &list[i].identity;
            [&id.name, &id.publisher]
                .iter()
                .any(|t| t.to_lowercase().contains(&q))
        })
        .collect();
    // The list comes sorted by name, and these sorts keep that among equals.
    match sort {
        1 => out.sort_by_key(|&i| std::cmp::Reverse(list[i].size_bytes)),
        2 => out.sort_by(|&a, &b| list[b].installed_on.cmp(&list[a].installed_on)),
        _ => {}
    }
    out
}

fn show_rows(app: &MainWindow) {
    let (query, sort) = (app.get_apps_query(), app.get_apps_sort());
    let rows: Vec<AppRow> = with(|s| {
        arrange(&s.list, &query, sort)
            .into_iter()
            .map(|i| {
                let a = &s.list[i];
                AppRow {
                    id: i as i32,
                    app: a.identity.name.clone().into(),
                    ini: initials(&a.identity.name).into(),
                    tint: tint(&a.identity.name),
                    sub: about(a, a.installed_on.as_deref().and_then(date)).into(),
                    size: a.size_bytes.map(format_size).unwrap_or_default().into(),
                    missing: a.way == UninstallWay::Missing,
                    refused: a.refused.clone().unwrap_or_default().into(),
                }
            })
            .collect()
    });
    app.set_app_rows(ModelRc::new(VecModel::from(rows)));
}

/// Reads the installed apps again.
fn load(app: &MainWindow) {
    if !with(|s| s.loaded) {
        app.set_apps_total("Installed apps".into());
    }
    app.set_apps_loading(true);
    slow(
        app,
        || shelf().map(|s| s.apps()).unwrap_or_default(),
        |app, list| {
            app.set_apps_loading(false);
            app.set_apps_total(plural(list.apps.len(), "app", "apps").into());
            app.set_apps_note(if list.not_read.is_empty() {
                SharedString::new()
            } else {
                "Some apps may be missing here, because part of Windows' list couldn't be read."
                    .into()
            });
            with(|s| {
                s.list = list.apps;
                s.loaded = true;
            });
            show_rows(app);
        },
    );
}

/// Uninstalled apps that still have something to review, by place in the list.
/// What was moved to Quarantine doesn't count, and does again once it is back.
fn open_reviews() -> Vec<usize> {
    let all = with(|s| s.pending.clone());
    (0..all.len())
        .filter(|&i| removal::can_still_move(&all[i]) > 0)
        .collect()
}

pub fn show_pending(app: &MainWindow) {
    let open = open_reviews();
    let text = with(|s| {
        open.first().map(|&i| {
            let l = &s.pending[i];
            let name = &l.record.app.name;
            match l.record.state {
                RecordState::Gone {
                    without_uninstaller: true,
                } => format!("You can still review what {name} has on this PC."),
                _ => format!("{name} was uninstalled. You can still review what it left."),
            }
        })
    });
    app.set_apps_pending(text.unwrap_or_default().into());
    // The one on screen right now needs no reminder.
    let seen = usize::from(app.get_of_app() && app.get_screen() == 2);
    let more = open.len().saturating_sub(seen) + usize::from(with(|s| s.waiting_screen == Some(8)));
    app.set_apps_badge(more as i32);
}

/// Looks again at what uninstalled apps left, after something was moved or came
/// back: the folder that held an app's folder can be empty now.
pub fn look_again(app: &MainWindow) {
    let records: Vec<AppRecord> = with(|s| s.pending.iter().map(|l| l.record.clone()).collect());
    if records.is_empty() {
        return;
    }
    slow(
        app,
        move || {
            let shelf = shelf()?;
            Some(
                records
                    .into_iter()
                    .map(|r| (shelf.report(&r), r.app.id))
                    .collect::<Vec<_>>(),
            )
        },
        |app, found| {
            for (report, id) in found.into_iter().flatten() {
                with(|s| {
                    let mine = s.pending.iter_mut().find(|l| l.record.app.id == id);
                    if let Some(l) = mine {
                        removal::merge(&mut l.report, report);
                    }
                });
            }
            show_again(app);
        },
    );
}

/// Gives the open review its new list, but not under an open dialog, whose
/// buttons are about the old one.
fn show_again(app: &MainWindow) {
    if app.get_details_open() || app.get_review_open() || removal::is_busy() {
        let weak = app.as_weak();
        slint::Timer::single_shot(std::time::Duration::from_millis(500), move || {
            if let Some(app) = weak.upgrade() {
                show_again(&app);
            }
        });
        return;
    }
    removal::update_left(app, &with(|s| s.pending.clone()));
    show_pending(app);
}

fn go_to_list(app: &MainWindow) {
    app.set_screen(6);
    show_pending(app);
    load(app);
}

fn show_apps(app: &MainWindow) {
    if removal::is_busy() || app.get_screen() == 1 {
        return;
    }
    if is_uninstalling() {
        app.set_screen(7);
        return;
    }
    match with(|s| s.waiting_screen.take()) {
        Some(8) => {
            app.set_screen(8);
            show_pending(app);
        }
        Some(_) => review_pending(app),
        None => {
            app.set_apps_notice(SharedString::new());
            go_to_list(app);
        }
    }
}

fn review_pending(app: &MainWindow) {
    if let Some(&i) = open_reviews().first() {
        app.set_notice(SharedString::new());
        let left = with(|s| s.pending[i].clone());
        removal::show_left(app, left);
        show_pending(app);
    }
}

/// Leaves the review. What is still there can be reviewed later.
fn back_to_apps(app: &MainWindow) {
    go_to_list(app);
}

fn dismiss_pending() {
    if let Some(&i) = open_reviews().first() {
        with(|s| s.pending.remove(i));
    }
}

/// The text of the dialog, before and after the app's folders were read.
fn ask_text(a: &InstalledApp, before: Option<&Before>, elevated: bool) -> Ask {
    let id = &a.identity;
    let store = id.source == AppSource::Store;
    let missing = a.way == UninstallWay::Missing;
    let warn = if missing {
        "Residue can move the app's folder, shortcuts and entries to Quarantine. It can't undo changes that only the uninstaller knew about, such as a driver."
    } else if store {
        "Windows removes the app and deletes its data."
    } else {
        "The app's own uninstaller runs next and may delete settings and saved data. Residue can only restore what it moves to Quarantine itself."
    };
    let personal: u64 = before.map_or(0, |b| {
        b.record
            .items
            .iter()
            .filter(|i| i.used_by.is_empty())
            .filter_map(|i| i.contents.as_ref())
            .map(|c| c.personal)
            .sum()
    });
    // Launchers ask in their own way, if at all.
    let own = matches!(id.source, AppSource::Classic | AppSource::WindowsInstaller);
    let asks = own && id.all_users && !elevated;
    let mut sub = about(a, a.size_bytes.map(format_size));
    if sub.is_empty() {
        sub = a.identity.source.label().into();
    }
    Ask {
        app: id.name.clone().into(),
        ini: initials(&id.name).into(),
        tint: tint(&id.name),
        sub: sub.into(),
        ready: before.is_some(),
        missing,
        warn_title: if missing {
            "The uninstaller is missing.".into()
        } else {
            "This can't be undone.".into()
        },
        warn: warn.into(),
        dir: if store {
            "Managed by Windows".into()
        } else {
            a.install_dir.clone().unwrap_or_default().into()
        },
        who: match (id.all_users, asks) {
            (true, true) => "Everyone on this PC. Windows will ask for permission.",
            (true, false) => "Everyone on this PC",
            _ => "You",
        }
        .into(),
        admin: asks,
        personal: match personal {
            _ if store => "Windows deletes this app's data with it".into(),
            0 => "None found".into(),
            n => format!(
                "{} that may be yours",
                plural(
                    n as usize,
                    "document, photo, video or saved game",
                    "documents, photos, videos or saved games"
                )
            )
            .into(),
        },
        can_open: personal > 0,
        running: match before.map(|b| b.running.as_slice()).unwrap_or_default() {
            [] => SharedString::new(),
            [one] => format!("{one} is running.").into(),
            [one, more @ ..] => format!(
                "{one} and {} are running.",
                plural(more.len(), "other program", "other programs")
            )
            .into(),
        },
        launcher: match id.source {
            AppSource::Steam => "Steam opens and asks you to confirm.",
            AppSource::Epic if a.way == UninstallWay::EpicLauncher => {
                "The Epic Games Launcher opens. Uninstall the game there from its library."
            }
            AppSource::Epic => "The Epic Games Launcher opens and asks you to confirm.",
            _ => "",
        }
        .into(),
    }
}

fn ask(app: &MainWindow, i: usize) {
    if is_uninstalling() || removal::is_busy() {
        return;
    }
    let Some(a) = with(|s| s.list.get(i).cloned()) else {
        return;
    };
    if a.refused.is_some() {
        return;
    }
    app.set_ask(ask_text(&a, None, app.global::<Ui>().get_elevated()));
    app.set_ask_open(true);
    with(|s| s.current = Some(a));
    look(app);
}

/// Reads what belongs to the app in the dialog.
fn look(app: &MainWindow) {
    let Some((a, asked)) = with(|s| {
        s.asked += 1;
        s.record = None;
        s.folder = None;
        s.current.clone().map(|a| (a, s.asked))
    }) else {
        return;
    };
    slow(
        app,
        move || (shelf().map(|s| s.before(&a)), a, asked),
        |app, (before, a, asked)| {
            let Some(b) = before.filter(|_| with(|s| s.asked == asked)) else {
                return;
            };
            app.set_ask(ask_text(&a, Some(&b), app.global::<Ui>().get_elevated()));
            with(|s| {
                // The folder with the most files that may be theirs.
                s.folder = b
                    .record
                    .items
                    .iter()
                    .filter(|i| i.used_by.is_empty())
                    .filter_map(|i| match (&i.target, &i.contents) {
                        (Target::Folder { path }, Some(c)) if c.personal > 0 => {
                            Some((c.personal, PathBuf::from(path)))
                        }
                        _ => None,
                    })
                    .max_by_key(|(n, _)| *n)
                    .map(|(_, p)| p);
                s.record = Some(b.record);
            });
        },
    );
}

/// How an uninstall ended, with what it left when the app is gone.
enum End {
    Gone(Box<Left>),
    Other(Result<Uninstalled, OpError>),
}

fn what_is_left(shelf: &impl Shelf, record: AppRecord) -> Left {
    Left {
        report: shelf.report(&record),
        freed: shelf.freed(&record),
        beside: shelf.beside(&record),
        record,
    }
}

fn no_data_folder() -> OpError {
    OpError::Io("Windows doesn't say where app data is kept.".into())
}

fn uninstall(app: &MainWindow, stop: &Arc<AtomicBool>) {
    let (a, record) = with(|s| (s.current.clone(), s.record.clone()));
    let (Some(a), Some(mut record)) = (a, record) else {
        return;
    };
    app.set_ask_open(false);
    if a.way == UninstallWay::Missing {
        force(app);
        return;
    }
    if removal::is_busy() || UNINSTALLING.swap(true, Ordering::SeqCst) {
        return;
    }
    stop.store(false, Ordering::SeqCst);
    let (note, hint) = match a.identity.source {
        AppSource::Store => ("Windows is removing the app…", ""),
        AppSource::Steam => (
            "Waiting for Steam…",
            "Confirm in Steam. Residue continues when the game is gone.",
        ),
        AppSource::Epic => (
            "Waiting for the Epic Games Launcher…",
            "Confirm in the launcher. Residue continues when the game is gone.",
        ),
        _ => (
            "Waiting for the app's uninstaller…",
            "Follow the steps in its window. Residue continues when it closes.",
        ),
    };
    app.set_uninstall_note(note.into());
    app.set_uninstall_hint(hint.into());
    app.set_uninstall_can_stop(a.identity.source != AppSource::Store);
    app.set_uninstall_stopping(false);
    app.set_notice(SharedString::new());
    app.set_screen(7);
    let stop = stop.clone();
    slow(
        app,
        move || {
            let Some(shelf) = shelf() else {
                return End::Other(Err(no_data_folder()));
            };
            match shelf.run(&a, &mut record, &|| stop.load(Ordering::SeqCst)) {
                Ok(Uninstalled::Gone) => End::Gone(Box::new(what_is_left(&shelf, record))),
                other => End::Other(other),
            }
        },
        |app, end| {
            UNINSTALLING.store(false, Ordering::SeqCst);
            ended(app, end);
        },
    );
}

fn can_remove(l: &Left) -> bool {
    let mut all = l.report.findings.iter();
    all.any(|f| f.protected.is_none() && f.view_only.is_none())
}

/// What stays after an uninstall that left nothing to remove, in one line.
fn what_stays(left: &Left) -> String {
    let items = &left.report.findings;
    if items.is_empty() {
        return match left.beside.as_slice() {
            [] => String::new(),
            others => format!("Still installed: {}.", others.join(", ")),
        };
    }
    let mut lines: Vec<String> = items
        .iter()
        .take(3)
        .map(|f| {
            let why = match (&f.protected, &f.view_only) {
                (Some(why), _) => why.as_str(),
                (None, Some(_)) => "can only be viewed",
                (None, None) => "you chose to ignore it",
            };
            format!("{}: {why}.", f.target.display())
        })
        .collect();
    if items.len() > lines.len() {
        lines.push(format!("And {} more.", items.len() - lines.len()));
    }
    lines.join("\n")
}

fn ended(app: &MainWindow, end: End) {
    let name = app.get_ask().app;
    let mut show = 8;
    let ending = match end {
        End::Gone(left) if removal::can_still_move(&left) > 0 => {
            with(|s| {
                s.pending.retain(|l| l.record.app.id != left.record.app.id);
                s.pending.insert(0, *left)
            });
            show = 2;
            Ending::default()
        }
        End::Gone(left) => Ending {
            eyebrow: "Uninstall complete".into(),
            heading: if left.report.findings.is_empty() {
                "Nothing left behind".into()
            } else {
                "Nothing to remove".into()
            },
            text: if left.report.findings.is_empty() {
                format!("{name} is gone and Residue found nothing it left.").into()
            } else {
                format!("{name} is gone. What is still there is not for Residue to remove.").into()
            },
            note: what_stays(&left).into(),
            ..Default::default()
        },
        End::Other(Ok(Uninstalled::NeedsRestart)) => Ending {
            eyebrow: "Restart needed".into(),
            heading: "Restart to finish".into(),
            text: format!("Windows removes the last files of {name} during the next restart. Open Residue after that to review what is left.").into(),
            note: "Residue doesn't restart your PC. Save your work and restart when it suits you."
                .into(),
            ..Default::default()
        },
        End::Other(Ok(Uninstalled::OthersLeft(names))) => Ending {
            eyebrow: "Partly uninstalled".into(),
            heading: format!("{name} is still installed").into(),
            text: "What you uninstalled is gone, but the same app is also installed another way. Uninstall that one too to review what is left.".into(),
            note: format!("Still installed: {}.", names.join(", ")).into(),
            ..Default::default()
        },
        End::Other(Ok(Uninstalled::StillRunning)) => {
            app.set_apps_notice(
                "The uninstaller is still running. Residue checks again the next time you open Apps."
                    .into(),
            );
            if app.get_screen() == 7 {
                go_to_list(app);
            }
            return;
        }
        End::Other(other) => {
            let why = match other {
                Err(e) => e.to_string(),
                Ok(Uninstalled::NotUninstalled(why)) => why,
                Ok(_) => String::new(),
            };
            let own = with(|s| {
                s.current.as_ref().is_some_and(|a| {
                    matches!(
                        a.identity.source,
                        AppSource::Classic | AppSource::WindowsInstaller
                    )
                })
            });
            Ending {
                eyebrow: "Not uninstalled".into(),
                heading: format!("{name} is still installed").into(),
                text: "Residue didn't remove anything.".into(),
                note: why.into(),
                can_retry: true,
                can_force: own,
            }
        }
    };
    app.set_ending(ending);
    // Whoever went to look at something else is not pulled away from it.
    if app.get_screen() != 7 {
        with(|s| s.waiting_screen = Some(show));
        show_pending(app);
    } else if show == 2 {
        review_pending(app);
    } else {
        app.set_screen(8);
    }
}

/// Goes on without the uninstaller: everything the app has is offered for
/// Quarantine, and nothing is removed before the user picks it.
fn force(app: &MainWindow) {
    let Some(mut record) = with(|s| s.record.clone()) else {
        return;
    };
    if removal::is_busy() || UNINSTALLING.swap(true, Ordering::SeqCst) {
        return;
    }
    app.set_uninstall_note("Checking what belongs to the app…".into());
    app.set_uninstall_hint(SharedString::new());
    app.set_uninstall_can_stop(false);
    app.set_screen(7);
    slow(
        app,
        move || {
            let Some(shelf) = shelf() else {
                return Err(no_data_folder());
            };
            shelf.without_uninstaller(&mut record)?;
            Ok(what_is_left(&shelf, record))
        },
        |app, left| {
            UNINSTALLING.store(false, Ordering::SeqCst);
            ended(
                app,
                match left {
                    Ok(l) if can_remove(&l) => End::Gone(Box::new(l)),
                    Ok(_) => End::Other(Err(OpError::Refused(
                        "Residue found nothing of this app that it can remove.".into(),
                    ))),
                    Err(e) => End::Other(Err(e)),
                },
            );
        },
    );
}

/// Apps whose uninstall ended while Residue was closed or not waiting any more.
fn catch_up(app: &MainWindow, starting: bool) {
    slow(
        app,
        || {
            let Some(shelf) = shelf() else {
                return Vec::new();
            };
            shelf
                .catch_up()
                .into_iter()
                .map(|r| what_is_left(&shelf, r))
                .filter(can_remove)
                .collect()
        },
        move |app, mut found: Vec<Left>| {
            let known =
                |l: &Left| with(|s| s.pending.iter().any(|p| p.record.app.id == l.record.app.id));
            found.retain(|l| !known(l));
            if found.is_empty() {
                return;
            }
            with(|s| s.pending.extend(found));
            show_pending(app);
            // After the restart Windows asked for, the review opens by itself,
            // unless something else was started already.
            if starting && app.get_screen() == 0 && app.global::<crate::About>().get_open() == 0 {
                review_pending(app);
            }
        },
    );
}

/// Connects the buttons of these screens.
pub fn connect(app: &MainWindow) {
    let stop = Arc::new(AtomicBool::new(false));
    macro_rules! on {
        ($set:ident, |$app:ident $(, $arg:ident)*| $body:expr) => {{
            let weak = app.as_weak();
            app.$set(move |$($arg),*| {
                if let Some($app) = weak.upgrade() {
                    let $app = &$app;
                    $body;
                }
            });
        }};
    }
    on!(on_show_apps, |app| {
        show_apps(app);
        if app.get_screen() == 6 {
            catch_up(app, false);
        }
    });
    on!(on_back_to_apps, |app| back_to_apps(app));
    on!(on_apps_changed, |app| show_rows(app));
    on!(on_ask_uninstall, |app, i| ask(app, i as usize));
    on!(on_ask_check_again, |app| look(app));
    on!(on_ask_dismiss, |app| {
        app.set_ask_open(false);
        with(|s| s.asked += 1);
    });
    app.on_ask_open_folder(|| {
        if let Some(p) = with(|s| s.folder.clone()) {
            win::open_folder(&p);
        }
    });
    {
        let stop = stop.clone();
        on!(on_uninstall, |app| uninstall(app, &stop));
    }
    {
        let stop = stop.clone();
        // The record from before the first try still holds, and `run` reads the
        // app's entry again before it starts anything.
        on!(on_retry_uninstall, |app| uninstall(app, &stop));
    }
    on!(on_stop_waiting, |app| {
        app.set_uninstall_stopping(true);
        stop.store(true, Ordering::SeqCst)
    });
    on!(on_force_uninstall, |app| force(app));
    on!(on_pending_review, |app| {
        if !is_uninstalling() {
            review_pending(app)
        }
    });
    on!(on_pending_dismiss, |app| {
        dismiss_pending();
        show_pending(app)
    });
    catch_up(app, true);
}

#[cfg(not(windows))]
mod fake {
    //! Made-up apps for working on the screens anywhere. Nothing is read or run.

    use super::*;
    use crate::desk;
    use residue_core::{Evidence, EvidenceClass, EvidenceKind, Finding, FolderFacts};
    use residue_removal::Entry;
    use std::sync::Mutex;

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
            target: Target::Folder { path: path.into() },
            evidence: vec![Evidence {
                kind,
                detail: "Belonged to the app".into(),
            }],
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
                            vec![Evidence {
                                kind: EvidenceKind::StartsAppProgram,
                                detail: "Starts the app's program".into(),
                            }]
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
                let mut task = Finding::new(
                    Target::Task {
                        path: format!(r"\{}\Updater", record.app.publisher),
                    },
                    n.clone(),
                    EvidenceClass::Proof,
                    90,
                    vec![Evidence {
                        kind: EvidenceKind::StartsAppProgram,
                        detail: "Starts the app's program".into(),
                    }],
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
                            vec![Evidence {
                                kind: EvidenceKind::EmptyFolder,
                                detail: format!("It is empty, and the folder of {n} was in it"),
                            }],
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
