//! The dialog before an uninstall: what will happen, and what can't be checked.
use std::path::PathBuf;

use residue_core::app::*;
use residue_core::Target;
use residue_removal::Before;
use residue_scan::summary::initials;
use residue_text::{bytes as size_of, tr, trn};
use slint::{ComponentHandle, SharedString};

use super::shelf::{shelf, Shelf};
use super::{about, is_uninstalling, slow, stopped, with};
use crate::removal;
use crate::removal::personal_files;
use crate::results::tint;
use crate::{Ask, MainWindow, Ui};

/// The text of the dialog, before and after the app's folders were read.
pub(super) fn ask_text(a: &InstalledApp, before: Option<&Before>, elevated: bool) -> Ask {
    let id = &a.identity;
    let store = id.source == AppSource::Store;
    let missing = a.way == UninstallWay::Missing;
    let warn = if missing {
        tr!("Residue can move the app's folder, shortcuts and entries to Quarantine. It can't undo changes that only the uninstaller knew about, such as a driver.")
    } else if store {
        tr!("Windows removes the app and deletes its data.")
    } else {
        tr!("The app's own uninstaller runs next and may delete settings and saved data. Residue can only restore what it moves to Quarantine itself.")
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
    let mut sub = about(a, a.size_bytes.map(size_of));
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
            tr!("The uninstaller is missing.").into()
        } else {
            tr!("This can't be undone.").into()
        },
        warn: warn.into(),
        dir: if store {
            tr!("Managed by Windows").into()
        } else {
            a.install_dir.clone().unwrap_or_default().into()
        },
        who: match (id.all_users, asks) {
            (true, true) => tr!("Everyone on this PC. Windows will ask for permission."),
            (true, false) => tr!("Everyone on this PC"),
            _ => tr!("You"),
        }
        .into(),
        admin: asks,
        personal: match personal {
            _ if store => tr!("Windows deletes this app's data with it").into(),
            0 => tr!("None found").into(),
            n => personal_files(n as usize).into(),
        },
        can_open: personal > 0,
        running: match before.map(|b| b.running.as_slice()).unwrap_or_default() {
            [] => SharedString::new(),
            [one] => tr!("{0} is running.", one).into(),
            [one, more @ ..] => trn!(
                more.len(),
                "{0} and {n} other program are running.",
                "{0} and {n} other programs are running.",
                one
            )
            .into(),
        },
        launcher: match id.source {
            AppSource::Steam => tr!("Steam opens and asks you to confirm."),
            AppSource::Epic if a.way == UninstallWay::EpicLauncher => {
                tr!("The Epic Games Launcher opens. Uninstall the game there from its library.")
            }
            AppSource::Epic => tr!("The Epic Games Launcher opens and asks you to confirm."),
            _ => String::new(),
        }
        .into(),
    }
}

pub(super) fn ask(app: &MainWindow, i: usize) {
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
pub(super) fn look(app: &MainWindow) {
    let Some((a, asked)) = with(|s| {
        s.asked += 1;
        s.record = None;
        s.folder = None;
        s.current.clone().map(|a| (a, s.asked))
    }) else {
        return;
    };
    // Nothing can be uninstalled while the app is read again.
    let mut shown = app.get_ask();
    shown.ready = false;
    app.set_ask(shown);
    slow(
        app,
        move || (shelf().map(|s| s.before(&a)), a, asked),
        |app, (before, a, asked)| {
            if with(|s| s.asked != asked) {
                return;
            }
            let Some(b) = before else {
                stopped(app);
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
