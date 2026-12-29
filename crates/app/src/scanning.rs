//! Starting a scan, showing how far it is, and saving its report.

use std::cell::RefCell;

use residue_core::{keep, Report};
use residue_text::{show, tr};
use slint::ComponentHandle;

use crate::{apps, data_dir, life, recording, removal, win, MainWindow, Screen};

/// Runs the scan on this thread, reporting progress to the window, and keeps
/// the owner history for next time. Runs on a worker thread.
#[cfg(windows)]
fn run_scan(progress: &dyn Fn(f32, &str)) -> Result<Report, NoScan> {
    use residue_removal::NoScan as Why;
    residue_removal::full_scan(progress).map_err(|e| match e {
        Why::Memory => NoScan::Memory,
        Why::Other(why) => NoScan::Other(why),
    })
}

#[cfg(not(windows))]
fn run_scan(_progress: &dyn Fn(f32, &str)) -> Result<Report, NoScan> {
    if std::env::var_os("RESIDUE_PREVIEW_MEMORY").is_some() {
        return Err(NoScan::Memory);
    }
    Err(NoScan::Other("Residue scans Windows only".into()))
}

thread_local! {
    /// Why the last scan couldn't finish, in English.
    static TROUBLE: RefCell<String> = RefCell::default();
}

/// Writes every text of the start screen again, in the language of now.
pub fn say_again(app: &MainWindow) {
    if app.get_scan_error() != "" {
        app.set_scan_error(show(&TROUBLE.with_borrow(String::clone)).into());
    }
}

/// Why there is no result.
enum NoScan {
    Memory,
    Other(String),
}

pub fn connect(app: &MainWindow) {
    on!(app, app.on_start_scan, |app| start(app));
    on!(app, app.on_restart, |app| {
        if app.get_screen() != Screen::Scanning && !removal::is_busy() {
            app.set_screen(Screen::Home);
        }
    });
    on!(app, app.on_export_report, |app| export(app));
}

fn start(app: &MainWindow) {
    if app.get_screen() == Screen::Scanning || removal::is_busy() {
        return;
    }
    // Half an app looks like leftovers: first that, then a scan.
    if apps::is_uninstalling() {
        app.set_screen(Screen::Uninstalling);
        return;
    }
    if recording::show_if_on(app) {
        return;
    }
    app.set_screen(Screen::Scanning);
    app.set_progress(0.0);
    app.set_scan_where(tr!("Starting…").into());
    app.set_notice("".into());
    app.set_scan_error("".into());
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let _awake = life::stay_awake();
        let w = weak.clone();
        let progress = move |p: f32, what: &str| {
            let what = show(what);
            let _ = w.upgrade_in_event_loop(move |app| {
                app.set_progress(p);
                app.set_scan_where(what.into());
            });
        };
        let result = life::guard("scan", || run_scan(&progress));
        let _ = weak.upgrade_in_event_loop(move |app| finished(&app, result));
    });
}

/// `None` when something broke in the middle of the scan.
fn finished(app: &MainWindow, result: Option<Result<Report, NoScan>>) {
    match result {
        None => {
            app.set_screen(Screen::Home);
            life::tell(
                app,
                tr!("The scan stopped. Nothing on this PC was changed."),
            );
        }
        Some(Err(NoScan::Memory)) => app.set_screen(Screen::NoMemory),
        Some(Ok(report)) => {
            removal::new_report(app, report);
            app.set_progress(1.0);
            app.set_screen(Screen::Results);
        }
        Some(Err(NoScan::Other(e))) => {
            app.set_scan_error(show(&e).into());
            TROUBLE.set(e);
            app.set_screen(Screen::Home);
        }
    }
}

/// Saves the last scan where the person says.
fn export(app: &MainWindow) {
    let Some(report) = removal::last_report() else {
        return;
    };
    let stamp = residue_core::time::file_stamp(std::time::SystemTime::now());
    let Some(folder) = data_dir().map(|d| d.join("reports")) else {
        app.set_notice(
            format!(
                "{} {}",
                tr!("Couldn't save the report."),
                tr!("Windows doesn't say where app data is kept.")
            )
            .into(),
        );
        return;
    };
    // The suggested folder has to exist for the dialog to start in it.
    let _ = keep::changing(|| std::fs::create_dir_all(&folder));
    // Cancelled: nothing is saved and nothing is said.
    let ask = win::Ask::report(&folder, &format!("residue-report-{stamp}.json"));
    let path = match ask.show(app) {
        Ok(Some(path)) => path,
        Ok(None) => return,
        Err(e) => {
            app.set_notice(format!("{} {e}", tr!("Couldn't save the report.")).into());
            return;
        }
    };
    let saved = serde_json::to_string_pretty(&report)
        .map_err(|e| e.to_string())
        .and_then(|text| residue_removal::save(&path, text.as_bytes()).map_err(|e| e.to_string()));
    match saved {
        Ok(()) => {
            app.set_notice(tr!("Report saved to {0}", path.display()).into());
            win::show_in_explorer(&path);
        }
        Err(e) => app.set_notice(format!("{} {e}", tr!("Couldn't save the report.")).into()),
    }
}
