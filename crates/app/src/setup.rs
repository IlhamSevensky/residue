//! Residue's own setup: the small window that installs, updates and uninstalls, and
//! the same questions over the main window when Residue is asked to remove itself.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use residue_core::channel::{self, Channel};
use residue_removal::{Held, OpError, Phase, Watch};
use residue_text::{bytes as size_of, show, tr, trn};
use slint::{ComponentHandle, SharedString, Weak};

use crate::own::{self, Role};
use crate::ui::said;
use crate::{language, win, Setup, SetupWindow, Ui};

const WORKING: i32 = 2;
const INSTALLED: i32 = 3;
const TROUBLE: i32 = 5;
const ASK: i32 = 6;
const HELD: i32 = 7;
const REMOVED: i32 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Work {
    Install = 0,
    Update = 1,
    Uninstall = 2,
}

/// What Try again does.
#[derive(Clone)]
enum Again {
    Install,
    Uninstall,
    Update,
}

struct State {
    role: Role,
    again: Again,
    stop: Arc<AtomicBool>,
    /// What Quarantine held when the page asked about it.
    shown: own::Holding,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State {
        role: Role::Portable,
        again: Again::Install,
        stop: Arc::default(),
        shown: own::Holding::default(),
    });
}

/// A window that has the setup pages in it.
pub trait Pages: ComponentHandle + 'static {
    fn setup(&self) -> Setup<'_>;
    /// What closing the pages means here: the window, or only the dialog.
    fn leave(&self);
    /// Where it goes on after Cancel.
    fn stopped(&self);
}

impl Pages for SetupWindow {
    fn setup(&self) -> Setup<'_> {
        self.global::<Setup>()
    }
    fn leave(&self) {
        let _ = slint::quit_event_loop();
    }
    fn stopped(&self) {
        first_page(self);
    }
}

impl Pages for crate::MainWindow {
    fn setup(&self) -> Setup<'_> {
        self.global::<Setup>()
    }
    fn leave(&self) {
        self.set_removing_open(false);
    }
    fn stopped(&self) {
        self.leave();
    }
}

/// Reports work to the window.
struct Live<T: ComponentHandle> {
    window: Weak<T>,
    stop: Arc<AtomicBool>,
    /// How far it can still be cancelled.
    until: f32,
}

impl<T: Pages> Watch for Live<T> {
    fn phase(&self, p: Phase) {
        if p == Phase::AskingForAdmin {
            self.share(0.02, "Waiting for administrator permission…");
        }
    }
    fn share(&self, done: f32, what: &str) {
        let what = SharedString::from(show(what));
        let too_late = done >= self.until;
        let _ = self.window.upgrade_in_event_loop(move |w| {
            if too_late {
                w.setup().set_can_stop(false);
                w.setup().set_stopping(false);
            }
            w.setup().set_done(done);
            w.setup().set_doing(what);
        });
    }
    fn stop(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }
}

/// Does `job` on another thread, with the working page meanwhile.
fn work<T: Pages, R: Send + 'static>(
    w: &T,
    kind: Work,
    again: Again,
    job: impl FnOnce(&dyn Watch) -> Result<R, OpError> + Send + 'static,
    done: impl FnOnce(&T, R) + Send + 'static,
) {
    let stop = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.again = again;
        s.stop = Arc::default();
        s.stop.clone()
    });
    let s = w.setup();
    s.set_work(kind as i32);
    s.set_done(0.0);
    s.set_doing(tr!("Starting…").into());
    // Until the new program goes in place. Taking things out halfway would leave a
    // broken Residue.
    let until = match (kind, STATE.with(|s| s.borrow().again.clone())) {
        (Work::Uninstall, _) => 0.0,
        (_, Again::Update) => 0.7,
        _ => 0.6,
    };
    s.set_can_stop(until > 0.0);
    s.set_stopping(false);
    s.set_page(WORKING);
    let live = Live {
        window: w.as_weak(),
        stop,
        until,
    };
    std::thread::spawn(move || {
        let result = crate::life::guard_work("setup", || job(&live))
            .unwrap_or_else(|| Err(crate::life::broken()));
        let stopped = live.stop.load(Ordering::SeqCst);
        let _ = live.window.upgrade_in_event_loop(move |w| match result {
            Ok(what) => done(&w, what),
            Err(_) if stopped => w.stopped(),
            Err(e) => {
                w.setup().set_trouble(said(&e).into());
                w.setup().set_page(TROUBLE);
            }
        });
    });
}

fn install<T: Pages>(w: &T) {
    let s = w.setup();
    let (dir, desktop) = (s.get_dir().to_string(), s.get_desktop());
    // An update leaves the recorder as it is.
    let (kind, record) = if s.get_older().is_empty() {
        (Work::Install, Some(s.get_record()))
    } else {
        (Work::Update, None)
    };
    work(
        w,
        kind,
        Again::Install,
        move |watch| {
            let wanted = own::Wanted {
                dir: &dir,
                desktop,
                record,
            };
            own::install(&wanted, watch)
        },
        |w, aside: Option<OpError>| {
            language::keep();
            let aside = aside.map(|why| {
                format!(
                    "{} {} {}",
                    tr!("New apps aren't recorded yet."),
                    said(&why),
                    tr!("You can try again in Residue's Settings.")
                )
            });
            w.setup().set_aside(aside.unwrap_or_default().into());
            w.setup().set_page(INSTALLED)
        },
    );
}

/// `shown` is what the page said about Quarantine.
fn uninstall<T: Pages>(w: &T, held: Held, shown: own::Holding) {
    let role = STATE.with(|s| s.borrow().role);
    let keep = w.setup().get_keep();
    work(
        w,
        Work::Uninstall,
        Again::Uninstall,
        move |watch| own::uninstall(role, held, Some(shown), keep, watch),
        move |w, ()| {
            let s = w.setup();
            let mut note = if keep && !s.get_shared() {
                tr!("Your recordings and settings are still here. The program file goes when you close this window.")
            } else {
                tr!("The last file goes when you close this window.")
            };
            if let Some(dir) = own::stays().filter(|_| !keep && !s.get_shared()) {
                note += " ";
                note += &tr!("Files that you saved in {0} are still there.", dir);
            }
            s.set_last_note(note.into());
            s.set_page(REMOVED);
        },
    );
}

/// Downloads and installs the newest version, then starts it in place of this one.
pub fn update(app: &crate::MainWindow) {
    app.setup()
        .set_version(app.global::<crate::About>().get_new_version());
    app.set_removing_open(true);
    work(app, Work::Update, Again::Update, own::update, |w, ()| {
        if let Some(i) = own::installed() {
            // With the same rights as now, so Windows doesn't ask again.
            if own::start_again(&i.exe(), crate::AS_IS).is_ok() {
                let _ = slint::quit_event_loop();
                return;
            }
        }
        w.setup().set_page(INSTALLED);
    });
}

/// Asks about removing Residue: first whether, then what happens to Quarantine.
fn ask<T: Pages>(w: &T, role: Role) {
    STATE.with(|s| s.borrow_mut().role = role);
    let s = w.setup();
    s.set_portable(role == Role::Portable);
    let shared = role == Role::Portable && own::installed().is_some();
    s.set_shared(shared);
    s.set_version(channel::version().into());
    s.set_keep(false);
    s.set_delete_held(false);
    let machine = role == Role::Installed || own::has_machine_part();
    s.set_asks(!shared && machine && !crate::elevated());
    s.set_page(ASK);
}

/// Opens those questions over the main window.
pub fn ask_to_remove(app: &crate::MainWindow) {
    ask(app, own::role());
    app.set_removing_open(true);
}

fn show_place(s: &Setup, chosen: &str) {
    match own::place_in(chosen) {
        Ok(p) => {
            s.set_dir(p.dir.into());
            s.set_free(p.free.map(size_of).unwrap_or_default().into());
            s.set_dir_note(p.note.as_deref().map(show).unwrap_or_default().into());
            s.set_dir_bad(false);
        }
        Err(e) => {
            s.set_dir(chosen.into());
            s.set_free(SharedString::new());
            s.set_dir_note(said(&e).into());
            s.set_dir_bad(true);
        }
    }
}

/// A Residue on a drive that isn't there can't be removed or updated.
fn tell_of_lost_copy(s: &Setup) {
    if let Some(i) = own::installed().filter(|i| !i.drive_is_there()) {
        s.set_dir_note(
            tr!("Residue is also installed in {0}, but that drive isn't connected. Setup installs a new copy here and can't remove that one.", i.dir)
                .into(),
        );
    }
}

/// The first page of a setup file: install, update, or why neither can be done.
fn first_page(w: &SetupWindow) {
    let s = w.setup();
    s.set_version(channel::version().into());
    s.set_asks(!crate::elevated());
    let size = std::env::current_exe()
        .and_then(std::fs::metadata)
        .map_or(0, |m| m.len());
    s.set_space(size_of(size.max(1024 * 1024)).into());
    let there = own::installed();
    match &there {
        Some(i) if i.is_there() => {
            s.set_dir(i.dir.clone().into());
            s.set_older(i.version.clone().into());
            s.set_is_open(own::is_running_in(&i.dir));
            s.set_page(4);
            if let Err(e) = own::no_older(&i.version) {
                s.set_work(Work::Install as i32);
                s.set_trouble(said(&e).into());
                s.set_page(TROUBLE);
            }
        }
        _ => {
            show_place(&s, &own::usual_place());
            tell_of_lost_copy(&s);
            s.set_page(1);
        }
    }
}

/// Connects the pages in either window.
pub fn connect<T: Pages>(w: &T) {
    let s = w.setup();
    on!(w, s.on_install, |w| install(w));
    on!(w, s.on_stop, |w| {
        STATE.with(|s| s.borrow().stop.store(true, Ordering::SeqCst));
        w.setup().set_can_stop(false);
        w.setup().set_stopping(true);
        w.setup().set_doing(tr!("Stopping…").into())
    });
    on!(w, s.on_uninstall, |w| {
        let h = own::holding();
        if h.items == 0 || w.setup().get_shared() {
            uninstall(w, Held::Empty, h)
        } else {
            w.setup().set_held(
                [
                    trn!(h.items, "{n} item", "{n} items"),
                    trn!(h.removals, "{n} removal", "{n} removals"),
                    size_of(h.bytes),
                ]
                .join(" · ")
                .into(),
            );
            STATE.with(|s| s.borrow_mut().shown = h);
            w.setup().set_page(HELD)
        }
    });
    on!(w, s.on_uninstall_held, |w| {
        let held = if w.setup().get_delete_held() {
            Held::Delete
        } else {
            Held::Restore
        };
        uninstall(w, held, STATE.with(|s| s.borrow().shown.clone()))
    });
    on!(w, s.on_close, |w| {
        if w.setup().get_page() == REMOVED {
            goodbye();
            let _ = slint::quit_event_loop();
        } else {
            w.leave();
        }
    });
}

fn goodbye() {
    let _ = own::delete_own_file(STATE.with(|s| s.borrow().role));
}

/// Whether the window may close now: not in the middle of the work.
fn may_close<T: Pages>(w: &T) -> bool {
    w.setup().get_page() != WORKING
}

/// Whether the main window has to stay open for this. When Residue is removed, closing
/// it is the last step.
pub fn keeps_open(app: &crate::MainWindow) -> bool {
    if !app.get_removing_open() {
        return false;
    }
    if app.setup().get_page() == REMOVED {
        goodbye();
    }
    !may_close(app)
}

/// Try again: the same work, with the same answers.
fn retry_setup(w: &SetupWindow, removing: bool) {
    match STATE.with(|s| s.borrow().again.clone()) {
        Again::Uninstall => ask(w, STATE.with(|s| s.borrow().role)),
        _ if removing => ask(w, Role::Installed),
        // The folder, or what is installed, may have changed.
        _ => first_page(w),
    }
}

/// Try again in the dialog over the main window.
pub fn retry(app: &crate::MainWindow) {
    match STATE.with(|s| s.borrow().again.clone()) {
        Again::Update => update(app),
        _ => ask_to_remove(app),
    }
}

/// The setup window, from start to end.
pub fn run(removing: bool, shown: &Cell<bool>) -> Result<(), slint::PlatformError> {
    let w = SetupWindow::new()?;
    let dark = win::apps_use_dark().unwrap_or(true);
    let ui = w.global::<Ui>();
    ui.set_staging(Channel::current() == Channel::Staging);
    ui.set_app_name(Channel::current().app_name().into());
    ui.set_version(channel::version().into());
    ui.set_dark(dark);
    ui.set_motion(win::animations_enabled());
    // A small window over whatever is open reads best with a fill of its own.
    ui.set_mica(false);
    language::show_in(&ui);
    w.set_removing(removing);
    connect(&w);
    if removing {
        ask(&w, Role::Installed);
    } else {
        first_page(&w);
    }
    let weak = w.as_weak();
    ui.on_speak(move |at| {
        let Some(w) = weak.upgrade() else { return };
        language::choose(&w.global::<Ui>(), at);
        // What is said about the folder.
        let s = w.setup();
        show_place(&s, s.get_dir().as_str());
        tell_of_lost_copy(&s);
    });
    let weak = w.as_weak();
    w.setup().on_change_dir(move || {
        let Some(w) = weak.upgrade() else { return };
        let s = w.setup();
        let from = s.get_dir().to_string();
        let title = tr!("Choose where to install Residue");
        match win::Ask::folder(&title, Path::new(&from)).show(&w) {
            Ok(Some(dir)) => show_place(&s, &dir.to_string_lossy()),
            Ok(None) => {}
            // The folder that was chosen before is still a good one.
            Err(e) => s.set_dir_note(e.into()),
        }
    });
    let weak = w.as_weak();
    w.setup().on_retry(move || {
        if let Some(w) = weak.upgrade() {
            retry_setup(&w, removing);
        }
    });
    w.setup().on_open_app(|| {
        if let Some(i) = own::installed() {
            let _ = own::open_program(&i.exe());
        }
        let _ = slint::quit_event_loop();
    });
    let weak = w.as_weak();
    w.window().on_close_requested(move || match weak.upgrade() {
        Some(w) if !may_close(&w) => slint::CloseRequestResponse::KeepWindowShown,
        Some(w) if w.setup().get_page() == REMOVED => {
            goodbye();
            slint::CloseRequestResponse::HideWindow
        }
        _ => slint::CloseRequestResponse::HideWindow,
    });
    w.show()?;
    shown.set(true);
    #[cfg(not(windows))]
    crate::tour::setup_window(&w);
    let weak = w.as_weak();
    slint::Timer::single_shot(std::time::Duration::from_millis(50), move || {
        if let Some(w) = weak.upgrade() {
            win::apply_effects(&w, dark, false);
        }
    });
    slint::run_event_loop()?;
    w.hide()
}
