//! The uninstall itself, how it ended, and removing an app without its uninstaller.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use residue_core::app::*;
use residue_removal::{OpError, Uninstalled};
use residue_text::{show, tr};
use slint::SharedString;

use super::shelf::{shelf, Shelf};
use super::{go_to_list, review_pending, show_pending, slow, with, UNINSTALLING};
use crate::removal::{self, Left};
use crate::ui::{place, said};
use crate::{Ending, MainWindow, Screen};

/// How an uninstall ended, with what it left when the app is gone.
pub(super) enum End {
    Gone(Box<Left>),
    Other(Result<Uninstalled, OpError>),
}

pub(super) fn what_is_left(shelf: &impl Shelf, record: AppRecord) -> Left {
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

pub(super) fn uninstall(app: &MainWindow, stop: &Arc<AtomicBool>) {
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
        AppSource::Store => (tr!("Windows is removing the app…"), String::new()),
        AppSource::Steam => (
            tr!("Waiting for Steam…"),
            tr!("Confirm in Steam. Residue continues when the game is gone."),
        ),
        AppSource::Epic => (
            tr!("Waiting for the Epic Games Launcher…"),
            tr!("Confirm in the launcher. Residue continues when the game is gone."),
        ),
        _ => (
            tr!("Waiting for the app's uninstaller…"),
            tr!("Follow the steps in its window. Residue continues when it closes."),
        ),
    };
    app.set_uninstall_note(note.into());
    app.set_uninstall_hint(hint.into());
    app.set_uninstall_can_stop(a.identity.source != AppSource::Store);
    app.set_uninstall_stopping(false);
    app.set_notice(SharedString::new());
    app.set_screen(Screen::Uninstalling);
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

pub(super) fn can_remove(l: &Left) -> bool {
    let mut all = l.report.findings.iter();
    all.any(|f| f.protected.is_none() && f.view_only.is_none())
}

/// What stays after an uninstall that left nothing to remove, in one line.
fn what_stays(left: &Left) -> String {
    let items = &left.report.findings;
    if items.is_empty() {
        return match left.beside.as_slice() {
            [] => String::new(),
            others => tr!("Still installed: {0}.", others.join(", ")),
        };
    }
    let mut lines: Vec<String> = items
        .iter()
        .take(3)
        .map(|f| {
            let why = match (&f.protected, &f.view_only) {
                (Some(why), _) => show(why),
                (None, Some(_)) => tr!("can only be viewed"),
                (None, None) => tr!("you chose to ignore it"),
            };
            tr!("{0}: {1}.", place(&f.target), why)
        })
        .collect();
    if items.len() > lines.len() {
        lines.push(tr!("And {0} more.", items.len() - lines.len()));
    }
    lines.join("\n")
}

pub(super) fn ended(app: &MainWindow, end: End) {
    let mut next = 8;
    match end {
        End::Gone(left) if removal::can_still_move(&left) > 0 => {
            with(|s| {
                s.pending.retain(|l| l.record.app.id != left.record.app.id);
                s.pending.insert(0, *left)
            });
            next = 2;
            app.set_ending(Ending::default());
        }
        End::Other(Ok(Uninstalled::StillRunning)) => {
            app.set_apps_notice(
                tr!("The uninstaller is still running. Residue checks again the next time you open Apps.")
                    .into(),
            );
            if app.get_screen() == Screen::Uninstalling {
                go_to_list(app);
            }
            return;
        }
        end => {
            let name = app.get_ask().app;
            app.set_ending(ending_of(&end, &name));
            with(|s| s.end = Some((name, end)));
        }
    }
    // Whoever went to look at something else is not pulled away from it.
    if app.get_screen() != Screen::Uninstalling {
        with(|s| s.waiting_screen = Some(next));
        show_pending(app);
    } else if next == 2 {
        review_pending(app);
    } else {
        app.set_screen(Screen::Uninstalled);
    }
}

/// The screen for an uninstall that left nothing to review.
pub(super) fn ending_of(end: &End, name: &str) -> Ending {
    match end {
        End::Gone(left) => Ending {
            eyebrow: tr!("Uninstall complete").into(),
            heading: if left.report.findings.is_empty() {
                tr!("Nothing left behind").into()
            } else {
                tr!("Nothing to remove").into()
            },
            text: if left.report.findings.is_empty() {
                tr!("{0} is gone and Residue found nothing it left.", name).into()
            } else {
                tr!("{0} is gone. What is still there is not for Residue to remove.", name).into()
            },
            note: what_stays(left).into(),
            ..Default::default()
        },
        End::Other(Ok(Uninstalled::NeedsRestart)) => Ending {
            eyebrow: tr!("Restart needed").into(),
            heading: tr!("Restart to finish").into(),
            text: tr!("Windows removes the last files of {0} during the next restart. Open Residue after that to review what is left.", name).into(),
            note: tr!("Residue doesn't restart your PC. Save your work and restart when it suits you.")
                .into(),
            ..Default::default()
        },
        End::Other(Ok(Uninstalled::OthersLeft(names))) => Ending {
            eyebrow: tr!("Partly uninstalled").into(),
            heading: tr!("{0} is still installed", name).into(),
            text: tr!("What you uninstalled is gone, but the same app is also installed another way. Uninstall that one too to review what is left.").into(),
            note: tr!("Still installed: {0}.", names.join(", ")).into(),
            ..Default::default()
        },
        End::Other(other) => {
            let why = match other {
                Err(e) => said(e),
                Ok(Uninstalled::NotUninstalled(why)) => show(why),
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
                eyebrow: tr!("Not uninstalled").into(),
                heading: tr!("{0} is still installed", name).into(),
                text: tr!("Residue didn't remove anything.").into(),
                note: why.into(),
                can_retry: true,
                can_force: own,
            }
        }
    }
}

/// Goes on without the uninstaller: everything the app has is offered for
/// Quarantine, and nothing is removed before the user picks it.
pub(super) fn force(app: &MainWindow) {
    let Some(mut record) = with(|s| s.record.clone()) else {
        return;
    };
    if removal::is_busy() || UNINSTALLING.swap(true, Ordering::SeqCst) {
        return;
    }
    app.set_uninstall_note(tr!("Checking what belongs to the app…").into());
    app.set_uninstall_hint(SharedString::new());
    app.set_uninstall_can_stop(false);
    app.set_screen(Screen::Uninstalling);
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
