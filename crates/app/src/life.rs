//! What happens around the window's own work: another copy of Residue, the end of a
//! Windows session, sleep, and errors inside Residue itself.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use residue_removal::{Ended, OpError};
use residue_text::tr;
#[cfg(windows)]
use slint::ComponentHandle;

#[cfg(windows)]
use crate::win;
use crate::{removal, updates, MainWindow};

#[cfg(windows)]
use residue_removal::session;

/// What the person asked for last, for an error report. Never a name of theirs.
static DOING: Mutex<&str> = Mutex::new("starting");

/// Threads that change something right now.
static AT_WORK: Mutex<u32> = Mutex::new(0);

pub fn doing(what: &'static str) {
    *DOING.lock().unwrap_or_else(|e| e.into_inner()) = what;
}

/// Counts as work until it is dropped, and keeps the PC awake for that long.
struct AtWork {
    #[cfg(windows)]
    _awake: session::Awake,
}

impl AtWork {
    fn new() -> Self {
        *AT_WORK.lock().unwrap_or_else(|e| e.into_inner()) += 1;
        AtWork {
            #[cfg(windows)]
            _awake: session::Awake::new(),
        }
    }
}

impl Drop for AtWork {
    fn drop(&mut self) {
        *AT_WORK.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
    }
}

/// Waits until everything that changes the PC is done with its item.
fn wait_for_work(at_most: Duration) {
    let start = Instant::now();
    while *AT_WORK.lock().unwrap_or_else(|e| e.into_inner()) > 0 && start.elapsed() < at_most {
        std::thread::sleep(Duration::from_millis(30));
    }
}

/// Keeps the PC awake while the scan or a recording runs, on this thread.
pub fn stay_awake() -> impl Sized {
    #[cfg(windows)]
    return session::Awake::new();
}

/// What to say when an error inside Residue takes the place of an answer.
pub fn broken() -> OpError {
    OpError::Io("Something went wrong inside Residue. A report was saved on this PC only.".into())
}

/// Runs `job` so that an error inside it doesn't take the window along. `None` when
/// there was one; it is written down by then.
pub fn guard<T>(what: &'static str, job: impl FnOnce() -> T) -> Option<T> {
    doing(what);
    catch_unwind(AssertUnwindSafe(job)).ok()
}

/// Like [`guard`], for a job that changes the PC: Windows waits for it when it shuts
/// down, and the PC stays awake.
pub fn guard_work<T>(what: &'static str, job: impl FnOnce() -> T) -> Option<T> {
    let _at_work = AtWork::new();
    guard(what, job)
}

/// Writes every error inside Residue down, before anything else happens.
pub fn write_down_errors() {
    #[cfg(windows)]
    {
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            before(info);
            let place = info.location().map(ToString::to_string).unwrap_or_default();
            let what = info.payload();
            let message = what
                .downcast_ref::<&str>()
                .map(ToString::to_string)
                .or_else(|| what.downcast_ref::<String>().cloned())
                .unwrap_or_default();
            let doing = *DOING.lock().unwrap_or_else(|e| e.into_inner());
            session::broke(&place, &message, doing);
        }));
    }
}

/// Shows that something went wrong inside Residue, in a window that lives on.
/// `after` says what that means for what was going on.
pub fn tell(app: &MainWindow, after: String) {
    #[cfg(windows)]
    let report = session::told().unwrap_or_default();
    #[cfg(not(windows))]
    let report = String::new();
    app.set_oops_text(after.into());
    app.set_oops_report(report.into());
    app.set_oops_open(true);
}

/// What the start has to tell about the run before.
pub struct Before {
    pub crashed: bool,
    pub report: String,
}

/// Takes the place of the only window. `None` when there is one already; it is in front
/// by then.
#[cfg(windows)]
pub fn begin(after_another: bool) -> Option<Before> {
    use residue_core::run::Last;
    let Some(last) = session::begin(after_another) else {
        if !session::Bell::ring() {
            let name = residue_core::channel::Channel::current().app_name();
            session::message(name, &tr!("Residue is already open."));
        }
        return None;
    };
    Some(match last {
        Last::Unexpected(run) => Before {
            crashed: true,
            report: run.report.unwrap_or_default(),
        },
        Last::Closed | Last::WithWindows => Before {
            crashed: false,
            report: String::new(),
        },
    })
}

#[cfg(not(windows))]
pub fn begin(_: bool) -> Option<Before> {
    Some(Before {
        crashed: std::env::var_os("RESIDUE_PREVIEW_CRASHED").is_some(),
        report: "report.txt".into(),
    })
}

/// The bell that a second Residue rings.
pub fn answer_the_bell(app: &MainWindow) {
    #[cfg(windows)]
    {
        let weak = app.as_weak();
        std::thread::spawn(move || {
            let Some(bell) = session::Bell::new() else {
                return;
            };
            while bell.wait() {
                let shown = weak.upgrade_in_event_loop(|app| {
                    if let Some(h) = win::hwnd(&app) {
                        session::bring_forward(h);
                    }
                });
                if shown.is_err() {
                    return;
                }
                // Any program of the person can ring all the time.
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
        });
    }
    #[cfg(not(windows))]
    let _ = app;
}

/// Listens for the end of the Windows session. Call it once the window is there.
pub fn listen_for_the_end(app: &MainWindow) {
    #[cfg(windows)]
    {
        struct End;
        impl session::Ending for End {
            fn asked(&self) -> Option<String> {
                removal::ask_to_stop(Ended::Shutdown);
                let at_work = *AT_WORK.lock().unwrap_or_else(|e| e.into_inner()) > 0;
                at_work.then(|| tr!("Finishing one item so it can be restored"))
            }
            fn finish(&self) {
                // Longer than any one item takes; Windows shows the reason meanwhile.
                wait_for_work(Duration::from_secs(60));
                session::end();
            }
        }
        if let Some(h) = win::hwnd(app) {
            session::on_session_end(h, Box::new(End));
        }
    }
    #[cfg(not(windows))]
    let _ = app;
}

/// Ends the run. After an error of the window itself, what is being moved still gets to
/// the end of its item, the next start draws without the graphics card, and Windows
/// shows a plain message, because Residue can't show anything any more.
pub fn end(result: Option<Result<(), slint::PlatformError>>, shown: bool) -> bool {
    if matches!(result, Some(Ok(()))) {
        #[cfg(windows)]
        session::end();
        return true;
    }
    let busy = removal::is_busy();
    removal::ask_to_stop(Ended::Closed);
    wait_for_work(Duration::from_secs(120));
    // An error inside Residue was written down; without one it is the graphics card.
    let graphics = result.is_some();
    if let Some(Err(e)) = result {
        eprintln!("{e}");
        #[cfg(windows)]
        session::broke("the window", &e.to_string(), "drawing");
        let now = std::time::SystemTime::now();
        #[cfg(windows)]
        let simply = updates::settings().draw_simply(now);
        let failed_at = residue_core::time::rfc3339(now);
        updates::change(|s| s.drawing_failed_at = Some(failed_at));
        // It can draw without the graphics card, so nobody has to do anything.
        #[cfg(windows)]
        if !simply && updates::settings().draw_simply(now) {
            session::end();
            if crate::own::start_this_again().is_ok() {
                return false;
            }
        }
    }
    let text = match (shown, graphics, busy) {
        (false, ..) => tr!("Residue can't open its window.\n\nThe graphics driver isn't responding. Restart the PC or update the driver, then try again. Nothing on this PC was changed."),
        (true, true, true) => tr!("Residue can't show its window any more.\n\nThe graphics driver stopped responding. The item that was being moved is finished. Open Residue again to see it in Quarantine."),
        (true, true, false) => tr!("Residue can't show its window any more.\n\nThe graphics driver stopped responding. Nothing was being moved. Open Residue again."),
        (true, false, true) => tr!("Residue has to close because of an error in the app itself.\n\nThe item that was being moved is finished. Open Residue again to see it in Quarantine."),
        (true, false, false) => tr!("Residue has to close because of an error in the app itself.\n\nNothing was being moved. Open Residue again."),
    };
    #[cfg(windows)]
    {
        if graphics {
            // The message says it all, so the next start doesn't tell again.
            session::end();
        }
        let name = residue_core::channel::Channel::current().app_name();
        session::message(name, &text);
    }
    #[cfg(not(windows))]
    eprintln!("{text}");
    false
}
