//! Residue: finds what old apps left behind on Windows.
//! Scanning changes nothing; removing goes through `desk`, to a quarantine that
//! everything can be restored from.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

slint::include_modules!();

use std::path::PathBuf;

use residue_core::channel::Channel;
use residue_core::Report;
use slint::ComponentHandle;

mod about;
mod apps;
mod desk;
mod own;
mod recording;
mod removal;
mod results;
mod setup;
mod tape;
mod updates;
mod win;

/// Tells a Residue that it was started with the rights it should have, so that it
/// doesn't ask Windows for more.
pub const AS_IS: &str = "--as-is";

/// Whether something is going on that an update or a removal would break.
fn is_working(app: &MainWindow) -> bool {
    app.get_screen() == 1 || removal::is_busy() || recording::is_on() || apps::is_uninstalling()
}

/// %LOCALAPPDATA%\Residue (or Residue Staging): reports and owner history.
fn data_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(|b| PathBuf::from(b).join(Channel::current().data_dir_name()))
}

/// Runs the scan on this thread, reporting progress to the window, and keeps
/// the owner history for next time. Runs on a worker thread.
#[cfg(windows)]
fn run_scan(progress: &dyn Fn(f32, &str)) -> Result<Report, String> {
    residue_removal::full_scan(progress)
}

#[cfg(not(windows))]
fn run_scan(_progress: &dyn Fn(f32, &str)) -> Result<Report, String> {
    Err("Residue scans Windows only".into())
}

#[cfg(windows)]
fn elevated() -> bool {
    use residue_core::system::SystemView;
    residue_winsys::WindowsView::new().is_elevated()
}

#[cfg(not(windows))]
fn elevated() -> bool {
    own::is_elevated()
}

/// Asks Windows to start Residue again as administrator, when it doesn't run as one,
/// the person wants that, and their account is an administrator's. Returns whether it
/// started, so this one can end. After a no it goes on with what it may do.
fn starts_as_admin(args: &[String]) -> bool {
    !args.iter().any(|a| a == AS_IS)
        && !elevated()
        && own::can_ask()
        && updates::settings().start_as_admin
        && own::restart_as_admin(AS_IS).unwrap_or(false)
}

/// Turns on see-through dialogs where the renderer can blur what is behind
/// them: OpenGL with a plain framebuffer. It can't read a multisampled one, and
/// the software renderer, used where there is no OpenGL, never blurs.
fn use_glass_where_it_blurs(app: &MainWindow) {
    const GL_SAMPLE_BUFFERS: u32 = 0x80A8;
    type GetIntegerv = unsafe extern "system" fn(u32, *mut i32);
    let weak = app.as_weak();
    let _ = app.window().set_rendering_notifier(move |state, api| {
        let (
            slint::RenderingState::RenderingSetup,
            slint::GraphicsAPI::NativeOpenGL { get_proc_address },
        ) = (state, api)
        else {
            return;
        };
        let f = get_proc_address(c"glGetIntegerv");
        if f.is_null() {
            return;
        }
        let mut multisampled = 1;
        // SAFETY: OpenGL's own function, called while its context is current.
        unsafe {
            let get: GetIntegerv = std::mem::transmute(f);
            get(GL_SAMPLE_BUFFERS, &mut multisampled);
        }
        let weak = weak.clone();
        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
            if let Some(app) = weak.upgrade() {
                app.global::<Ui>().set_glass(multisampled == 0);
            }
        });
    });
}

fn main() -> Result<(), slint::PlatformError> {
    #[cfg(windows)]
    own::load_only_windows_own(false);
    // Started by Windows as administrator for one job: no window then.
    #[cfg(windows)]
    if let Some(code) = residue_removal::run_if_helper() {
        std::process::exit(code);
    }
    #[cfg(windows)]
    if let Some(code) = residue_record::run_if_recorder() {
        std::process::exit(code);
    }
    #[cfg(windows)]
    if let Some(code) = own::run_if_opening() {
        std::process::exit(code);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let role = own::role();
    #[cfg(windows)]
    match own::quiet_job(role, &args) {
        Ok(None) => {}
        Ok(Some((job, result))) => std::process::exit(own::run_quiet(role, job, result)),
        Err(_) => std::process::exit(2),
    }
    let removing = args.iter().any(|a| a == "--uninstall") && role == own::Role::Installed;
    let own_window = role == own::Role::Setup || removing;
    if !own_window && starts_as_admin(&args) {
        return Ok(());
    }
    // OpenGL (FemtoVG) in an opaque window: Windows draws Mica behind it.
    #[cfg(windows)]
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("femtovg".into())
        .with_winit_window_attributes_hook(|a| a.with_transparent(false))
        .select()?;

    if own_window {
        return setup::run(removing);
    }
    // Setup and other copies see that this one is open.
    let _mark = own::mark_open();
    #[cfg(windows)]
    if elevated() && !own::another_is_open() {
        own::tidy_up();
    }

    let app = MainWindow::new()?;
    let channel = Channel::current();
    let dark = win::apps_use_dark().unwrap_or(true);
    let mica = win::mica_supported();
    let ui = app.global::<Ui>();
    ui.set_staging(channel == Channel::Staging);
    ui.set_app_name(channel.app_name().into());
    ui.set_version(residue_core::channel::version().into());
    ui.set_elevated(elevated());
    ui.set_dark(dark);
    ui.set_motion(win::animations_enabled());
    ui.set_mica(mica);
    use_glass_where_it_blurs(&app);
    app.global::<About>().set_data_folder(
        data_dir()
            .map(|d| d.display().to_string())
            .unwrap_or_default()
            .into(),
    );

    {
        let weak = app.as_weak();
        app.on_start_scan(move || {
            let Some(app) = weak.upgrade() else { return };
            if app.get_screen() == 1 || removal::is_busy() {
                return;
            }
            // Half an app looks like leftovers: first that, then a scan.
            if apps::is_uninstalling() {
                app.set_screen(7);
                return;
            }
            if recording::show_if_on(&app) {
                return;
            }
            app.set_screen(1);
            app.set_progress(0.0);
            app.set_scan_where("Starting…".into());
            app.set_notice("".into());
            app.set_scan_error("".into());
            let weak = app.as_weak();
            std::thread::spawn(move || {
                let w = weak.clone();
                let progress = move |p: f32, what: &str| {
                    let what = what.to_string();
                    let _ = w.upgrade_in_event_loop(move |app| {
                        app.set_progress(p);
                        app.set_scan_where(what.into());
                    });
                };
                let result = run_scan(&progress);
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(app) = weak.upgrade() else { return };
                    match result {
                        Ok(report) => {
                            removal::new_report(&app, report);
                            app.set_progress(1.0);
                            app.set_screen(2);
                        }
                        Err(e) => {
                            app.set_scan_error(e.into());
                            app.set_screen(0);
                        }
                    }
                });
            });
        });
    }
    {
        let weak = app.as_weak();
        app.on_restart(move || {
            if let Some(app) = weak.upgrade() {
                if app.get_screen() != 1 && !removal::is_busy() {
                    app.set_screen(0);
                }
            }
        });
    }
    {
        let weak = app.as_weak();
        app.on_export_report(move || {
            let Some(app) = weak.upgrade() else { return };
            let Some(report) = removal::last_report() else {
                return;
            };
            let stamp = residue_core::time::file_stamp(std::time::SystemTime::now());
            let Some(folder) = data_dir().map(|d| d.join("reports")) else {
                app.set_notice("Couldn't save the report: LOCALAPPDATA is not set".into());
                return;
            };
            // The suggested folder has to exist for the dialog to start in it.
            let _ = std::fs::create_dir_all(&folder);
            // Cancelled: nothing is saved and nothing is said.
            let Some(path) = win::ask_save_path(&app, &folder, &format!("scan-{stamp}.json"))
            else {
                return;
            };
            let saved = serde_json::to_string_pretty(&report)
                .map_err(|e| e.to_string())
                .and_then(|text| std::fs::write(&path, text).map_err(|e| e.to_string()))
                .map(|()| path);
            match saved {
                Ok(path) => {
                    app.set_notice(format!("Report saved to {}", path.display()).into());
                    win::show_in_explorer(&path);
                }
                Err(e) => app.set_notice(format!("Couldn't save the report: {e}").into()),
            }
        });
    }
    app.on_run_as_admin(|| {
        // A recording would end with this window.
        if !recording::is_on() && own::restart_as_admin(AS_IS).unwrap_or(false) {
            let _ = slint::quit_event_loop();
        }
    });

    app.global::<About>().set_kind(
        match role {
            own::Role::Installed => "Installed",
            _ => "Portable",
        }
        .into(),
    );
    about::connect(&app);
    updates::connect(&app);
    setup::connect(&app);
    {
        let weak = app.as_weak();
        app.global::<Setup>().on_retry(move || {
            if let Some(app) = weak.upgrade() {
                setup::retry(&app);
            }
        });
    }
    removal::connect(&app);
    apps::connect(&app);
    recording::connect(&app);
    {
        let weak = app.as_weak();
        app.window()
            .on_close_requested(move || match weak.upgrade() {
                Some(app)
                    if removal::keeps_open(&app)
                        || recording::keeps_open(&app)
                        || setup::keeps_open(&app) =>
                {
                    slint::CloseRequestResponse::KeepWindowShown
                }
                _ => slint::CloseRequestResponse::HideWindow,
            });
    }

    // For screenshots and UI work: show a saved report instead of scanning.
    if let Some(path) = std::env::var_os("RESIDUE_PREVIEW_REPORT") {
        let parsed = std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|t| serde_json::from_str::<Report>(&t).map_err(|e| e.to_string()));
        if let Err(e) = &parsed {
            eprintln!("RESIDUE_PREVIEW_REPORT: {e}");
        }
        if let Ok(report) = parsed {
            removal::new_report(&app, report);
            app.set_screen(2);
        }
    }

    app.show()?;
    // Mica needs the native window, and winit makes it only once the event
    // loop runs. Applied straight after show() there is no window yet, Mica
    // reads as refused and the app falls back to its solid fill.
    {
        let weak = app.as_weak();
        slint::Timer::single_shot(std::time::Duration::from_millis(50), move || {
            let Some(app) = weak.upgrade() else { return };
            let accepted = win::apply_effects(&app, dark, mica);
            if mica && !accepted {
                app.global::<Ui>().set_mica(false);
            }
        });
    }
    slint::run_event_loop()?;
    app.hide()
}
