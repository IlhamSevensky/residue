//! The Apps screens: the installed apps, uninstalling one, and what comes after.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use residue_core::app::*;
use residue_scan::summary::initials;
use residue_text::{bytes as size_of, day, show, tr, trn};
use slint::{ComponentHandle, SharedString};

use crate::removal::{self, Left};
use crate::results::tint;
use crate::ui::list;
use crate::{life, win, AppRow, MainWindow, Screen};

mod ask;
mod ending;
#[cfg(not(windows))]
mod fake;
mod shelf;

use ask::{ask, look};
use ending::{can_remove, force, uninstall, what_is_left};
use shelf::{shelf, Shelf};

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
    /// The last uninstall that left nothing to review, as its screen shows it.
    end: Option<(SharedString, ending::End)>,
    /// Part of Windows' list of apps couldn't be read.
    not_all: bool,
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
                if app.get_screen() == Screen::Uninstalling {
                    app.set_screen(Screen::Apps);
                }
                stopped(&app);
            }
        });
    });
}

/// Says that something broke off. A dialog that still waits for it would wait forever.
fn stopped(app: &MainWindow) {
    if app.get_ask_open() && !app.get_ask().ready {
        app.set_ask_open(false);
    }
    life::tell(
        app,
        tr!("This stopped before it finished. Nothing was moved to Quarantine."),
    );
}

fn date(iso: &str) -> Option<String> {
    let n = |a: usize, b: usize| iso.get(a..b)?.parse::<u16>().ok();
    Some(day(n(0, 4)?, n(5, 7)?, n(8, 10)?))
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
                    size: a.size_bytes.map(size_of).unwrap_or_default().into(),
                    missing: a.way == UninstallWay::Missing,
                    refused: a.refused.as_deref().map(show).unwrap_or_default().into(),
                }
            })
            .collect()
    });
    app.set_app_rows(list(rows));
}

fn show_total(app: &MainWindow) {
    let (count, not_all) = with(|s| (s.loaded.then_some(s.list.len()), s.not_all));
    app.set_apps_total(match count {
        Some(n) => trn!(n, "{n} app", "{n} apps").into(),
        None => tr!("Installed apps").into(),
    });
    app.set_apps_note(match not_all {
        true => {
            tr!("Some apps may be missing here, because part of Windows' list couldn't be read.")
                .into()
        }
        false => SharedString::new(),
    });
}

/// Writes every text of these screens again, in the language of now.
pub fn say_again(app: &MainWindow) {
    app.set_apps_notice(SharedString::new());
    show_total(app);
    show_rows(app);
    show_pending(app);
    let ending = with(|s| {
        let (name, end) = s.end.as_ref()?;
        Some(ending::ending_of(end, name))
    });
    if let Some(ending) = ending {
        app.set_ending(ending);
    }
}

/// Reads the installed apps again.
fn load(app: &MainWindow) {
    show_total(app);
    app.set_apps_loading(true);
    slow(
        app,
        || shelf().map(|s| s.apps()).unwrap_or_default(),
        |app, list| {
            app.set_apps_loading(false);
            with(|s| {
                s.not_all = !list.not_read.is_empty();
                s.list = list.apps;
                s.loaded = true;
            });
            show_total(app);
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
                } => tr!("You can still review what {0} has on this PC.", name),
                _ => tr!(
                    "{0} was uninstalled. You can still review what it left.",
                    name
                ),
            }
        })
    });
    app.set_apps_pending(text.unwrap_or_default().into());
    // The one on screen right now needs no reminder.
    let seen = usize::from(app.get_of_app() && app.get_screen() == Screen::Results);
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
    app.set_screen(Screen::Apps);
    show_pending(app);
    load(app);
}

fn show_apps(app: &MainWindow) {
    if removal::is_busy() || app.get_screen() == Screen::Scanning {
        return;
    }
    if is_uninstalling() {
        app.set_screen(Screen::Uninstalling);
        return;
    }
    match with(|s| s.waiting_screen.take()) {
        Some(8) => {
            app.set_screen(Screen::Uninstalled);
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
            if starting
                && app.get_screen() == Screen::Home
                && app.global::<crate::About>().get_open() == 0
            {
                review_pending(app);
            }
        },
    );
}

/// Connects the buttons of these screens.
pub fn connect(app: &MainWindow) {
    let stop = Arc::new(AtomicBool::new(false));
    on!(app, app.on_show_apps, |app| {
        show_apps(app);
        if app.get_screen() == Screen::Apps {
            catch_up(app, false);
        }
    });
    on!(app, app.on_back_to_apps, |app| back_to_apps(app));
    on!(app, app.on_apps_changed, |app| show_rows(app));
    on!(app, app.on_ask_uninstall, |app, i| ask(app, i as usize));
    on!(app, app.on_ask_check_again, |app| look(app));
    on!(app, app.on_ask_dismiss, |app| {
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
        on!(app, app.on_uninstall, |app| uninstall(app, &stop));
    }
    {
        let stop = stop.clone();
        // The record from before the first try still holds, and `run` reads the
        // app's entry again before it starts anything.
        on!(app, app.on_retry_uninstall, |app| uninstall(app, &stop));
    }
    on!(app, app.on_stop_waiting, |app| {
        app.set_uninstall_stopping(true);
        stop.store(true, Ordering::SeqCst)
    });
    on!(app, app.on_force_uninstall, |app| force(app));
    on!(app, app.on_pending_review, |app| {
        if !is_uninstalling() {
            review_pending(app)
        }
    });
    on!(app, app.on_pending_dismiss, |app| {
        dismiss_pending();
        show_pending(app)
    });
    catch_up(app, true);
}
