//! What is at work right now, and closing the window in the middle of it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};

use residue_removal::Ended;
use residue_text::tr;
use slint::{ComponentHandle, Model};

use super::with;
use crate::{Busy, BusyButton, MainWindow};

pub(super) static BUSY: AtomicBool = AtomicBool::new(false);

/// Whether something is being moved right now.
pub fn is_busy() -> bool {
    BUSY.load(Ordering::SeqCst)
}

/// Why the job at hand should end after its item, once something asked for that.
static STOP: Mutex<Option<Ended>> = Mutex::new(None);

pub(super) fn stop() -> MutexGuard<'static, Option<Ended>> {
    STOP.lock().unwrap_or_else(|e| e.into_inner())
}

/// Ends the job at hand after its item. The first reason counts.
pub fn ask_to_stop(why: Ended) {
    stop().get_or_insert(why);
}

/// What the job at hand is, for someone who closes the window in the middle of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Doing {
    Moving,
    Restoring,
    Deleting,
    Copying,
    /// Writes down what a removal that was cut off left behind.
    Noting,
}

impl Doing {
    fn said(self) -> String {
        match self {
            Doing::Moving => tr!("Moving…"),
            Doing::Restoring => tr!("Restoring…"),
            Doing::Deleting => tr!("Deleting…"),
            Doing::Copying => tr!("Copying…"),
            Doing::Noting => tr!("Saving…"),
        }
    }
}

/// Which button in Quarantine asked for a job: of the removal at `entry`, and for one item
/// the item at `item`.
#[derive(Debug, Clone, Copy)]
pub(super) struct Asked {
    pub entry: i32,
    pub button: BusyButton,
    pub item: i32,
}

impl Asked {
    pub const ELSEWHERE: Asked = Asked {
        entry: -1,
        button: BusyButton::None,
        item: -1,
    };
}

static DOING: Mutex<Option<Doing>> = Mutex::new(None);

fn doing() -> MutexGuard<'static, Option<Doing>> {
    DOING.lock().unwrap_or_else(|e| e.into_inner())
}

/// Starts to follow a job, and says in the window what goes on. The caller has set
/// [`BUSY`].
pub(super) fn begin(app: &MainWindow, what: Doing, asked: Asked) {
    *stop() = None;
    *doing() = Some(what);
    let busy = app.global::<Busy>();
    busy.set_entry(asked.entry);
    busy.set_button(asked.button);
    busy.set_item(asked.item);
    busy.set_what(what.said().into());
}

/// The job is over. Returns whether the window closes now, because it waited for that.
pub(super) fn over(app: &MainWindow) -> bool {
    BUSY.store(false, Ordering::SeqCst);
    *doing() = None;
    app.global::<Busy>().set_what("".into());
    if app.get_closing_open() {
        let _ = app.hide();
        let _ = slint::quit_event_loop();
        return true;
    }
    false
}

/// Keeps the dialog up to date that shows while the window waits to close.
pub(super) fn show_closing(app: &MainWindow, what: Doing, done: usize, all: usize) {
    if !app.get_closing_open() {
        return;
    }
    let left = all.saturating_sub(done + 1);
    app.set_closing_text(closing_text(what, left).into());
    app.set_closing_note(
        match what {
            _ if all < 2 => String::new(),
            Doing::Moving => tr!("{0} of {1} items moved", done, all),
            Doing::Restoring => tr!("{0} of {1} items restored", done, all),
            Doing::Deleting | Doing::Copying | Doing::Noting => String::new(),
        }
        .into(),
    );
    app.set_closing_share(done as f32 / all.max(1) as f32);
}

fn closing_text(what: Doing, left: usize) -> String {
    match (what, left) {
        (Doing::Moving, 0) => tr!("Residue closes by itself when this item is in Quarantine."),
        (Doing::Moving, 1) => tr!("Residue closes by itself when this item is in Quarantine. The other one stays where it is."),
        (Doing::Moving, n) => tr!("Residue closes by itself when this item is in Quarantine. The other {0} stay where they are.", n),
        (Doing::Restoring, 0) => tr!("Residue closes by itself when this item is back in its place."),
        (Doing::Restoring, 1) => tr!("Residue closes by itself when this item is back in its place. The other one stays in Quarantine, and you can restore it later."),
        (Doing::Restoring, n) => tr!("Residue closes by itself when this item is back in its place. The other {0} stay in Quarantine, and you can restore them later.", n),
        (Doing::Deleting, _) => tr!("Residue closes by itself when these items are deleted. That can take a moment."),
        (Doing::Copying, _) => tr!("Residue closes by itself when the copy is saved. That can take a moment."),
        (Doing::Noting, _) => tr!("Residue closes by itself in a moment."),
    }
}

/// Whether the window has to stay for now. Closing it in the middle of an item would
/// leave that one undone, so the job stops after it and the window closes then.
pub fn keeps_open(app: &MainWindow) -> bool {
    let what = *doing();
    let Some(what) = what.filter(|_| is_busy()) else {
        return false;
    };
    if !app.get_closing_open() {
        ask_to_stop(Ended::Closed);
        app.set_closing_keep(
            match what {
                Doing::Moving => tr!("Keep moving"),
                Doing::Restoring => tr!("Keep restoring"),
                Doing::Deleting | Doing::Copying | Doing::Noting => String::new(),
            }
            .into(),
        );
        app.set_closing_open(true);
        let (done, all) = match what {
            Doing::Moving => (
                app.get_work_done() as usize,
                app.get_work_rows().row_count(),
            ),
            _ => with(|s| s.progress),
        };
        show_closing(app, what, done, all);
    }
    true
}
