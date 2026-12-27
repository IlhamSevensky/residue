//! Pictures of every screen, for a look at texts and layout: with
//! `RESIDUE_PREVIEW_PICTURES` set to a folder, the preview goes through the app by itself,
//! saves what it shows and ends. `.claude/skills/take-screenshots` says how to use it.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, SharedString, Timer};

use residue_record::Automatic;

use crate::{About, Busy, BusyButton, MainWindow, Pick, Rec, Screen, Setup, SetupWindow};

/// Does something, gives it time, and takes a picture unless the name is empty.
struct Step<T> {
    name: &'static str,
    wait: u64,
    act: Box<dyn Fn(&T)>,
}

fn step<T>(name: &'static str, wait: u64, act: impl Fn(&T) + 'static) -> Step<T> {
    Step {
        name,
        wait,
        act: Box::new(act),
    }
}

fn main(name: &'static str, wait: u64, act: impl Fn(&MainWindow) + 'static) -> Step<MainWindow> {
    step(name, wait, act)
}

fn setup(name: &'static str, wait: u64, act: impl Fn(&SetupWindow) + 'static) -> Step<SetupWindow> {
    step(name, wait, act)
}

fn folder() -> Option<PathBuf> {
    std::env::var_os("RESIDUE_PREVIEW_PICTURES").map(PathBuf::from)
}

fn picture<T: ComponentHandle>(window: &T, to: PathBuf) {
    let shot = window.window().take_snapshot().expect("a picture");
    let file = std::fs::File::create(to).expect("a file for the picture");
    let mut png = png::Encoder::new(std::io::BufWriter::new(file), shot.width(), shot.height());
    png.set_color(png::ColorType::Rgba);
    let mut png = png.write_header().expect("a picture");
    png.write_image_data(shot.as_bytes()).expect("a picture");
}

fn go<T: ComponentHandle + 'static>(window: &T, steps: Vec<Step<T>>) {
    let Some(folder) = folder() else { return };
    std::fs::create_dir_all(&folder).expect("the folder for pictures");
    next(window.as_weak(), Rc::new(RefCell::new(steps)), 0, folder);
}

fn next<T: ComponentHandle + 'static>(
    weak: slint::Weak<T>,
    steps: Rc<RefCell<Vec<Step<T>>>>,
    at: usize,
    folder: PathBuf,
) {
    let wait = steps.borrow().get(at).map(|s| s.wait);
    let Some(wait) = wait else {
        let _ = slint::quit_event_loop();
        return;
    };
    if let Some(w) = weak.upgrade() {
        (steps.borrow()[at].act)(&w);
    }
    Timer::single_shot(Duration::from_millis(wait), move || {
        let name = steps.borrow()[at].name;
        if let Some(w) = weak.upgrade().filter(|_| !name.is_empty()) {
            picture(&w, folder.join(format!("{name}.png")));
        }
        next(weak, steps, at + 1, folder);
    });
}

/// Every screen of the main window. Starts with a report from `RESIDUE_PREVIEW_REPORT`.
pub fn main_window(app: &MainWindow) {
    let view = |i: i32| move |a: &MainWindow| a.global::<Pick>().invoke_view(i);
    let recorder = |now: Automatic| {
        move |a: &MainWindow| {
            crate::tape::pretend(now.clone());
            crate::automatic::look(a);
        }
    };
    let setup_runs = Automatic::Busy {
        setup: "Lumen Racing Setup.exe".into(),
        since: 1_798_000_000_000,
    };
    let about = |n: i32| move |a: &MainWindow| a.global::<About>().set_open(n);
    // What a longer job in Quarantine looks like; the preview's own are over too soon.
    let busy = |button: BusyButton| {
        move |a: &MainWindow| {
            let what = match button {
                BusyButton::None => "",
                BusyButton::Delete => "Deleting…",
                BusyButton::Copy => "Copying…",
                _ => "Restoring…",
            };
            let what: SharedString = residue_text::show(what).into();
            let busy = a.global::<Busy>();
            busy.set_entry(0);
            busy.set_item(0);
            busy.set_button(button);
            busy.set_what(what.clone());
            a.set_notice(what);
        }
    };
    let steps = vec![
        main("home", 400, |a| a.set_screen(Screen::Home)),
        main("scanning", 200, |a| {
            a.set_progress(0.4);
            a.set_scan_where(residue_text::show("Checking scheduled tasks…").into());
            a.set_screen(Screen::Scanning)
        }),
        main("memory", 200, |a| a.set_screen(Screen::NoMemory)),
        main("results", 900, |a| a.set_screen(Screen::Results)),
        main("details-1", 300, view(0)),
        main("details-2", 300, view(5)),
        main("details-3", 300, view(9)),
        main("details-cache", 300, view(12)),
        main("", 100, |a| a.set_details_open(false)),
        main("review", 300, |a| a.invoke_review()),
        main("moving", 900, |a| {
            a.set_review_open(false);
            a.invoke_start_removal()
        }),
        main("moved", 4000, |_| {}),
        main("quarantine", 300, |a| a.invoke_show_quarantine()),
        main("quarantine-restoring", 900, busy(BusyButton::Restore)),
        main(
            "quarantine-restoring-all",
            900,
            busy(BusyButton::RestoreAll),
        ),
        main("quarantine-deleting", 900, busy(BusyButton::Delete)),
        main("quarantine-copying", 900, busy(BusyButton::Copy)),
        main("", 300, busy(BusyButton::None)),
        main("restored", 1500, |a| a.invoke_restore_item(0, 0)),
        main("restore-refused", 300, |a| {
            crate::removal::show_refused(a);
        }),
        main("apps", 900, |a| {
            a.set_conflict_open(false);
            a.invoke_show_apps()
        }),
        main("uninstall", 900, |a| a.invoke_ask_uninstall(3)),
        main("uninstall-checking", 900, |a| {
            let mut ask = a.get_ask();
            ask.ready = false;
            a.set_ask(ask);
        }),
        main("uninstalling", 300, |a| a.invoke_uninstall()),
        main("left", 4000, |_| {}),
        main("uninstall-stopping", 700, |a| {
            a.set_uninstall_stopping(true);
            a.set_screen(Screen::Uninstalling)
        }),
        main("", 900, |a| a.invoke_back_to_apps()),
        main("", 900, |a| a.invoke_ask_uninstall(4)),
        main("restart", 4000, |a| a.invoke_uninstall()),
        main("", 900, |a| a.invoke_back_to_apps()),
        main("", 900, |a| a.invoke_ask_uninstall(2)),
        main("other-version", 4000, |a| a.invoke_uninstall()),
        main("", 900, |a| a.invoke_back_to_apps()),
        main("uninstall-forced", 900, |a| a.invoke_ask_uninstall(0)),
        main("", 100, |a| a.invoke_ask_dismiss()),
        main("record-limited", 900, |a| a.invoke_show_record()),
        main("record", 300, |a| {
            a.global::<crate::Ui>().set_elevated(true)
        }),
        main("record-now", 500, recorder(setup_runs)),
        main("record-trouble", 500, recorder(Automatic::Trouble)),
        main("record-portable", 500, recorder(Automatic::Off)),
        main("record-off", 300, |a| {
            a.global::<crate::Auto>().set_state(crate::Recorder::Off)
        }),
        main("record-sees", 300, |a| {
            a.global::<crate::Auto>().set_sees_open(true)
        }),
        main("", 500, move |a| {
            a.global::<crate::Auto>().set_sees_open(false);
            recorder(Automatic::On)(a)
        }),
        main("record-items", 300, |a| {
            a.global::<Rec>().invoke_view_items(1)
        }),
        main("record-step", 200, |a| {
            a.global::<Rec>().set_items_open(false);
            a.global::<Rec>().invoke_other_way()
        }),
        main("recording", 1800, |_| {}),
        main("record-leave", 200, |a| {
            crate::recording::keeps_open(a);
        }),
        main("recorded", 1500, |a| {
            a.global::<Rec>().set_leaving_open(false);
            a.global::<Rec>().invoke_finish()
        }),
        main("settings", 300, about(1)),
        main("news", 300, about(2)),
        main("remembered", 300, |a| {
            a.global::<About>().invoke_show_remembered()
        }),
        main("remove", 300, |a| {
            a.global::<About>().set_open(1);
            a.global::<About>().invoke_remove()
        }),
        // The language changes while everything is there.
        main("", 200, |a| a.set_removing_open(false)),
        main("switched-results", 900, |a| {
            a.set_screen(Screen::Results);
            let ui = a.global::<crate::Ui>();
            ui.invoke_speak(1 - ui.get_language());
        }),
        main("switched-moved", 300, |a| a.set_screen(Screen::Moved)),
        main("switched-uninstalled", 300, |a| {
            a.set_screen(Screen::Uninstalled)
        }),
        main("switched-record", 300, |a| a.set_screen(Screen::Record)),
        main("switched-apps", 300, |a| a.set_screen(Screen::Apps)),
        // Ends the program once the item at hand is done.
        main("", 1200, |a| a.invoke_undo_removal()),
        main("", 600, |a| a.invoke_start_removal()),
        main("closing", 100, |a| {
            crate::removal::keeps_open(a);
        }),
    ];
    if folder().is_some() {
        go(app, steps);
    }
}

/// Every page of setup.
pub fn setup_window(window: &SetupWindow) {
    let show = |n: i32, work: i32, portable: bool| {
        move |w: &SetupWindow| {
            let s = w.global::<Setup>();
            s.set_work(work);
            s.set_portable(portable);
            s.set_page(n);
        }
    };
    let steps = vec![
        setup("setup-install", 300, |_| {}),
        setup("setup-record", 300, |w| {
            w.global::<Setup>().set_record(true)
        }),
        setup("setup-sees", 300, show(9, 0, false)),
        setup("", 100, show(1, 0, false)),
        setup("setup-folder", 300, |w| {
            w.global::<Setup>().invoke_change_dir()
        }),
        setup("setup-working", 500, |w| {
            w.global::<Setup>().invoke_install()
        }),
        setup("setup-installed", 2500, |_| {}),
        setup("setup-not-recording", 200, |w| {
            let why = residue_text::show("The recorder doesn't start.");
            w.global::<Setup>().set_aside(why.into())
        }),
        setup("setup-update", 200, |w| {
            w.global::<Setup>().set_older("0.0.1".into());
            w.global::<Setup>().set_is_open(true);
            w.global::<Setup>().set_page(4);
        }),
        setup("setup-trouble", 200, |w| {
            let why = "Drive E can be unplugged, and other PCs could change Residue on it. \
                       Choose a drive inside this PC.";
            w.global::<Setup>()
                .set_trouble(residue_text::show(why).into());
            w.global::<Setup>().set_page(5);
        }),
        setup("setup-uninstall", 200, show(6, 2, false)),
        setup("setup-held", 200, show(7, 2, false)),
        setup("setup-gone", 200, show(8, 2, false)),
        setup("setup-finishing", 700, |w| {
            let s = w.global::<Setup>();
            s.set_work(0);
            s.set_done(0.9);
            s.set_doing(residue_text::show("Adding Residue to the Start menu…").into());
            s.set_can_stop(false);
            s.set_page(2);
        }),
        setup("setup-stopping", 700, |w| {
            w.global::<Setup>().set_stopping(true);
            w.global::<Setup>()
                .set_doing(residue_text::show("Stopping…").into());
        }),
    ];
    if folder().is_some() {
        go(window, steps);
    }
}
