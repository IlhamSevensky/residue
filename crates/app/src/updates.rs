//! Looking for a new version of Residue: once a day by itself unless that is switched
//! off, and when someone asks. Nothing is downloaded or installed without a press on
//! Update.

use std::time::SystemTime;

use residue_core::release::{Newest, Version};
use residue_core::settings::Settings;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::own::{self, Role};
use crate::{about, setup, About, MainWindow};

pub fn settings() -> Settings {
    crate::data_dir()
        .map(|d| Settings::load(&d))
        .unwrap_or_default()
}

/// Changes the kept choices. When they can't be written the choice holds until
/// Residue closes.
pub fn change(f: impl FnOnce(&mut Settings)) -> Settings {
    let mut s = settings();
    f(&mut s);
    if let Some(d) = crate::data_dir() {
        let _ = s.save(&d);
    }
    s
}

/// The bar on the start screen.
fn show(app: &MainWindow, s: &Settings) {
    let newest = s.to_show(Version::current(), SystemTime::now());
    let version = newest
        .filter(|_| own::can_update())
        .map(|n| n.version.to_string());
    app.global::<About>()
        .set_new_version(version.unwrap_or_default().into());
}

fn words(found: &Option<Newest>) -> SharedString {
    match found {
        Some(n) if n.version > Version::current() => {
            format!("Residue {} is available.", n.version).into()
        }
        Some(_) => "You have the newest version.".into(),
        None => "There is no released version yet.".into(),
    }
}

/// Asks GitHub on another thread. `asked` when a person pressed the button: only then
/// is a failure worth telling.
fn look(app: &MainWindow, asked: bool) {
    let about = app.global::<About>();
    if about.get_checking() {
        return;
    }
    about.set_checking(true);
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let found = crate::life::guard("looking for updates", own::look)
            .unwrap_or_else(|| Err(crate::life::broken()));
        let _ = weak.upgrade_in_event_loop(move |app| {
            let about = app.global::<About>();
            about.set_checking(false);
            let s = change(|s| {
                s.checked(found.as_ref().ok().cloned().flatten(), SystemTime::now());
                if asked {
                    s.later = None;
                }
            });
            match &found {
                Ok(n) => about.set_check_note(words(n)),
                Err(e) if asked => about.set_check_note(e.to_string().into()),
                Err(_) => {}
            }
            show(&app, &s);
        });
    });
}

/// Whether Residue is in the middle of something; then says so in About.
fn is_working(app: &MainWindow) -> bool {
    let working = crate::is_working(app);
    let about = app.global::<About>();
    about.set_working(working);
    if working {
        about.set_open(1);
    }
    working
}

fn update(app: &MainWindow) {
    if is_working(app) {
        return;
    }
    if own::role() == Role::Installed {
        setup::update(app);
    } else if let Some(n) = settings().newest {
        // A portable file can lie anywhere, so replacing it is left to the person.
        let _ = own::open(&n.page());
    }
}

/// What is new in the version that isn't installed yet.
fn show_coming(app: &MainWindow) {
    let about = app.global::<About>();
    about.set_coming(ModelRc::default());
    about.set_coming_note("Asking GitHub…".into());
    about.set_open(4);
    let Some(newest) = settings().newest else {
        return;
    };
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let news = crate::life::guard("reading what is new", || own::news_of(&newest))
            .unwrap_or_else(|| Err(crate::life::broken()));
        let _ = weak.upgrade_in_event_loop(move |app| {
            let about = app.global::<About>();
            match news {
                Ok(text) => {
                    let news = about::news_after(&text, Version::current());
                    about.set_coming_note(if news.is_empty() {
                        "This version doesn't say what is new.".into()
                    } else {
                        SharedString::new()
                    });
                    about.set_coming(ModelRc::new(VecModel::from(news)));
                }
                Err(e) => about.set_coming_note(e.to_string().into()),
            }
        });
    });
}

pub fn connect(app: &MainWindow) {
    let about = app.global::<About>();
    let s = settings();
    about.set_can_update(own::can_update());
    about.set_auto_check(s.check_for_updates);
    about.set_as_admin(s.start_as_admin);
    show(app, &s);
    macro_rules! on {
        ($set:ident, |$app:ident $(, $arg:ident)*| $body:expr) => {{
            let weak = app.as_weak();
            about.$set(move |$($arg),*| {
                if let Some($app) = weak.upgrade() {
                    let $app = &$app;
                    $body;
                }
            });
        }};
    }
    on!(on_set_auto_check, |app, on| {
        change(|s| s.check_for_updates = on);
        app.global::<About>().set_auto_check(on)
    });
    on!(on_set_as_admin, |app, on| {
        change(|s| s.start_as_admin = on);
        app.global::<About>().set_as_admin(on)
    });
    on!(on_check_now, |app| look(app, true));
    on!(on_update, |app| update(app));
    on!(on_later, |app| {
        let s = change(|s| {
            let v = s.newest.as_ref().map(|n| n.version);
            let now = residue_core::time::rfc3339(SystemTime::now());
            s.later = v.map(|v| (v, now));
        });
        show(app, &s)
    });
    on!(on_show_coming, |app| show_coming(app));
    on!(on_remove, |app| {
        if !is_working(app) {
            app.global::<About>().set_open(0);
            setup::ask_to_remove(app)
        }
    });
    if own::can_update() && s.check_is_due(SystemTime::now()) {
        // Not in the way of the window opening.
        let weak = app.as_weak();
        slint::Timer::single_shot(std::time::Duration::from_secs(3), move || {
            if let Some(app) = weak.upgrade() {
                look(&app, false);
            }
        });
    }
}
