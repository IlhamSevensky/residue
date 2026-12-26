//! Residue: finds what old apps left behind on Windows.
//! Scanning changes nothing; removing goes through `desk`, to a quarantine that
//! everything can be restored from.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

slint::include_modules!();

use std::cell::Cell;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;

use residue_core::channel::Channel;
use residue_core::Report;
use slint::ComponentHandle;

mod about;
mod apps;
mod desk;
mod life;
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

/// Why there is no result.
enum NoScan {
    Memory,
    Other(String),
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

fn main() {
    #[cfg(windows)]
    own::load_only_windows_own(false);
    life::write_down_errors();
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
        return;
    }
    if own_window {
        let shown = Cell::new(false);
        let result = catch_unwind(AssertUnwindSafe(|| {
            choose_renderer()?;
            setup::run(removing, &shown)
        }));
        life::end(result.ok(), shown.get());
        return;
    }
    // One window for each person. One that was started by another waits for it to close.
    let Some(before) = life::begin(args.iter().any(|a| a == AS_IS)) else {
        return;
    };
    let shown = Cell::new(false);
    let result = catch_unwind(AssertUnwindSafe(|| {
        choose_renderer()?;
        window(role, before, &shown)
    }));
    life::end(result.ok(), shown.get());
}

/// OpenGL (FemtoVG) in an opaque window: Windows draws Mica behind it. After the
/// graphics card failed, Residue draws by itself for a while.
fn choose_renderer() -> Result<(), slint::PlatformError> {
    #[cfg(windows)]
    {
        let simply = updates::settings().draw_simply(std::time::SystemTime::now());
        if !simply {
            // Windows picks a pixel format for OpenGL only when this is there.
            own::load_from_windows("opengl32.dll");
        }
        slint::BackendSelector::new()
            .backend_name("winit".into())
            .renderer_name(if simply { "software" } else { "femtovg" }.into())
            .with_winit_window_attributes_hook(|a| a.with_transparent(false))
            .select()?;
    }
    Ok(())
}

/// Residue's window, from start to end.
fn window(
    role: own::Role,
    before: life::Before,
    shown: &Cell<bool>,
) -> Result<(), slint::PlatformError> {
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
                let _awake = life::stay_awake();
                let w = weak.clone();
                let progress = move |p: f32, what: &str| {
                    let what = what.to_string();
                    let _ = w.upgrade_in_event_loop(move |app| {
                        app.set_progress(p);
                        app.set_scan_where(what.into());
                    });
                };
                let result = life::guard("scan", || run_scan(&progress));
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(app) = weak.upgrade() else { return };
                    match result {
                        None => {
                            app.set_screen(0);
                            life::tell(&app, "The scan stopped. Nothing on this PC was changed.");
                        }
                        Some(Err(NoScan::Memory)) => app.set_screen(9),
                        Some(Ok(report)) => {
                            removal::new_report(&app, report);
                            app.set_progress(1.0);
                            app.set_screen(2);
                        }
                        Some(Err(NoScan::Other(e))) => {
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
    {
        let weak = app.as_weak();
        app.on_run_as_admin(move || {
            let Some(app) = weak.upgrade() else { return };
            // What is going on would end with this window.
            if !is_working(&app) && own::restart_as_admin(AS_IS).unwrap_or(false) {
                let _ = slint::quit_event_loop();
            }
        });
    }
    {
        let weak = app.as_weak();
        app.on_show_report(move || {
            let Some(app) = weak.upgrade() else { return };
            let path = app.get_oops_report();
            win::show_in_explorer(path.as_str().as_ref());
        });
    }
    app.on_open_storage(|| {
        let _ = own::open("ms-settings:storagesense");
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
    if before.crashed && !removal::was_cut_off() {
        app.set_crashed(
            if before.report.is_empty() {
                "Nothing was being moved, so nothing on this PC was changed."
            } else {
                "Nothing was being moved, so nothing on this PC was changed. A report was saved on this PC only."
            }
            .into(),
        );
        app.set_crashed_report(!before.report.is_empty());
    }
    app.set_oops_report(before.report.into());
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
    shown.set(true);
    life::answer_the_bell(&app);
    #[cfg(windows)]
    residue_record::stop_left_over();
    removal::tidy(&app);
    // Mica needs the native window, and winit makes it only once the event
    // loop runs. Applied straight after show() there is no window yet, Mica
    // reads as refused and the app falls back to its solid fill.
    {
        let weak = app.as_weak();
        slint::Timer::single_shot(std::time::Duration::from_millis(50), move || {
            let Some(app) = weak.upgrade() else { return };
            life::listen_for_the_end(&app);
            let accepted = win::apply_effects(&app, dark, mica);
            if mica && !accepted {
                app.global::<Ui>().set_mica(false);
            }
        });
    }
    slint::run_event_loop()?;
    app.hide()
}
