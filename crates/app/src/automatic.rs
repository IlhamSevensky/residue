//! Recording new apps on its own: the switch, and what the service is doing. The service
//! itself is `residue-recorder`; the window only asks how it goes and picks up what it
//! wrote down.

use std::cell::{Cell, RefCell};
use std::time::Duration;

use residue_core::release;
use residue_record::Automatic;
use residue_removal::{OpError, Quiet};
use residue_text::tr;
use slint::{ComponentHandle, Timer, TimerMode};

use crate::own::{self, Role};
use crate::ui::said;
use crate::{life, recording, tape, win, Auto, MainWindow, Recorder, Screen};

/// How often the window asks. An installation takes minutes.
const EVERY: Duration = Duration::from_secs(5);

thread_local! {
    static TIMER: RefCell<Option<Timer>> = const { RefCell::new(None) };
    static LOOKING: Cell<bool> = const { Cell::new(false) };
}

fn auto(app: &MainWindow) -> Auto<'_> {
    app.global::<Auto>()
}

/// The time of day, as `15:02`.
fn clock(ms: u64) -> String {
    let at = std::time::UNIX_EPOCH + Duration::from_millis(ms);
    let at = win::local_time(&residue_core::time::rfc3339(at));
    at.map_or_else(String::new, |[.., h, m]| format!("{h:02}:{m:02}"))
}

fn show(app: &MainWindow, now: Automatic) {
    let a = auto(app);
    a.set_state(match now {
        // Its service needs a folder that only administrators can change.
        Automatic::Off if own::role() != Role::Installed => Recorder::Portable,
        Automatic::Off => Recorder::Off,
        Automatic::On => Recorder::On,
        Automatic::Trouble => Recorder::Trouble,
        Automatic::Busy { setup, since } => {
            a.set_setup(setup.into());
            a.set_since(clock(since).into());
            Recorder::Busy
        }
    });
}

/// Asks how the service is doing and picks up what it has recorded, on another thread.
pub fn look(app: &MainWindow) {
    if LOOKING.replace(true) {
        return;
    }
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let found = life::guard("looking at the recorder", || {
            (tape::pick_up(), tape::automatic())
        });
        let _ = weak.upgrade_in_event_loop(move |app| {
            LOOKING.set(false);
            let Some((new, now)) = found else { return };
            if !auto(&app).get_changing() {
                show(&app, now);
            }
            if new > 0 {
                recording::refresh(&app);
            }
        });
    });
}

fn switch(app: &MainWindow, on: bool) {
    auto(app).set_wanted(on);
    auto(app).set_changing(true);
    auto(app).set_trouble("".into());
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let done = life::guard("switching the recorder", || own::record_apps(on, &Quiet))
            .unwrap_or_else(|| Err(life::broken()));
        let now = life::guard("looking at the recorder", tape::automatic);
        let _ = weak.upgrade_in_event_loop(move |app| {
            auto(&app).set_changing(false);
            if let Some(now) = now {
                show(&app, now);
            }
            switched(&app, on, done);
        });
    });
}

fn switched(app: &MainWindow, on: bool, done: Result<(), OpError>) {
    match done {
        Ok(()) if on => recording::say(app, tr!("The service is running. New apps are recorded.")),
        Ok(()) => recording::say(app, tr!("The service was removed. Your recordings stay.")),
        Err(e) => auto(app).set_trouble(said(&e).into()),
    }
}

pub fn connect(app: &MainWindow) {
    let a = auto(app);
    on!(app, a.on_set, |app, on| switch(app, on));
    a.on_get_installed(|| {
        let _ = own::open(&format!("{}/releases", release::PROJECT));
    });
    look(app);
    let timer = Timer::default();
    let weak = app.as_weak();
    timer.start(TimerMode::Repeated, EVERY, move || {
        let Some(app) = weak.upgrade() else { return };
        let quiet = matches!(auto(&app).get_state(), Recorder::Off | Recorder::Portable);
        if !quiet || app.get_screen() == Screen::Record {
            look(&app);
        }
    });
    TIMER.set(Some(timer));
}
