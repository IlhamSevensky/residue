//! Residue: finds what old apps left behind on Windows.
//! Phase 1 is read-only: the app scans and shows; nothing on the PC is changed.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

slint::include_modules!();

use std::path::PathBuf;
use std::sync::Mutex;

use residue_core::channel::Channel;
use residue_core::{EvidenceClass, EvidenceKind, Report};
use residue_scan::summary::{format_size, initials, kind_label, summarize};
use slint::{Color, ComponentHandle, ModelRc, SharedString, VecModel};

mod win;

/// The last finished report, so Export saves exactly what is shown.
static LAST: Mutex<Option<Report>> = Mutex::new(None);

/// %LOCALAPPDATA%\Residue (or Residue Staging): reports and owner history.
fn data_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(|b| PathBuf::from(b).join(Channel::current().data_dir_name()))
}

fn level(c: EvidenceClass) -> i32 {
    match c {
        EvidenceClass::Proof => 0,
        EvidenceClass::Strong => 1,
        EvidenceClass::Weak => 2,
    }
}

/// A steady colour per app name for the card's badge.
fn tint(app: &str) -> Color {
    const TINTS: [(u8, u8, u8); 8] = [
        (0x3b, 0x6f, 0xe0),
        (0x0b, 0x7a, 0x70),
        (0xc2, 0x41, 0x0c),
        (0x7c, 0x3a, 0xed),
        (0xbe, 0x18, 0x5d),
        (0x04, 0x78, 0x57),
        (0xb4, 0x53, 0x09),
        (0x47, 0x55, 0x69),
    ];
    let h = app
        .bytes()
        .fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
    let (r, g, b) = TINTS[(h % TINTS.len() as u32) as usize];
    Color::from_rgb_u8(r, g, b)
}

fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

/// Turns a report into the Results screen's cards.
fn show_report(app: &MainWindow, report: &Report) {
    let s = summarize(report);
    let item = |i: usize, lvl: i32, reason: String| {
        let f = &report.findings[i];
        Item {
            kind: kind_label(f).into(),
            path: f.target.display().into(),
            reason: reason.into(),
            size: f.size_bytes.map(format_size).unwrap_or_default().into(),
            level: lvl,
        }
    };
    // One card per app and label, so a card's label and size only speak for
    // its own items: an app's safe entry and its likely-leftover folder sit
    // in their own sections.
    const LABEL: [&str; 3] = ["Safe to remove", "Likely leftovers", "Possible leftovers"];
    let mut sized: Vec<(i32, u64, AppCard)> = Vec::new();
    for g in &s.groups {
        let levels: Vec<i32> = {
            let mut v: Vec<i32> = g
                .items
                .iter()
                .map(|&i| level(report.findings[i].class))
                .collect();
            v.sort();
            v.dedup();
            v
        };
        for &lvl in &levels {
            let mine: Vec<usize> = g
                .items
                .iter()
                .copied()
                .filter(|&i| level(report.findings[i].class) == lvl)
                .collect();
            let items: Vec<Item> = mine
                .iter()
                .map(|&i| {
                    let f = &report.findings[i];
                    let why: Vec<&str> = f.evidence.iter().map(|e| e.detail.as_str()).collect();
                    item(i, lvl, format!("{}. {}", why.join(". "), f.verdict))
                })
                .collect();
            let mut kinds: Vec<&str> = Vec::new();
            for &i in &mine {
                let k = kind_label(&report.findings[i]);
                if !kinds.contains(&k) {
                    kinds.push(k);
                }
            }
            let mut sub = format!(
                "{} · {}",
                plural(mine.len(), "item", "items"),
                kinds.join(", ")
            );
            let others: Vec<&str> = levels
                .iter()
                .filter(|&&l| l != lvl)
                .map(|&l| LABEL[l as usize])
                .collect();
            if !others.is_empty() {
                sub.push_str(&format!(" · more under {}", others.join(", ")));
            }
            let recent = mine.iter().any(|&i| {
                report.findings[i]
                    .evidence
                    .iter()
                    .any(|e| e.kind == EvidenceKind::RecentlyChanged)
            });
            if recent {
                sub.push_str(" · Recently changed");
            }
            let bytes: u64 = mine
                .iter()
                .filter_map(|&i| report.findings[i].size_bytes)
                .sum();
            sized.push((
                lvl,
                bytes,
                AppCard {
                    app: g.app.clone().into(),
                    ini: initials(&g.app).into(),
                    tint: tint(&g.app),
                    sub: sub.into(),
                    size: if bytes > 0 {
                        format_size(bytes).into()
                    } else {
                        SharedString::from("No files")
                    },
                    level: lvl,
                    items: ModelRc::new(VecModel::from(items)),
                    small: bytes < 1_048_576,
                },
            ));
        }
    }
    // Within a label, the biggest first.
    sized.sort_by_key(|(lvl, bytes, _)| (*lvl, std::cmp::Reverse(*bytes)));
    let mut cards: Vec<AppCard> = sized.into_iter().map(|(_, _, c)| c).collect();
    if !s.protected.is_empty() {
        let items: Vec<Item> = s
            .protected
            .iter()
            .map(|&i| {
                let why = report.findings[i].protected.clone().unwrap_or_default();
                item(i, 3, format!("Protected: {why}."))
            })
            .collect();
        cards.push(AppCard {
            app: "Protected".into(),
            ini: "PR".into(),
            tint: Color::from_rgb_u8(0x52, 0x52, 0x5b),
            sub: "Used by Windows or shared components".into(),
            size: plural(items.len(), "item", "items").into(),
            level: 3,
            items: ModelRc::new(VecModel::from(items)),
            small: false,
        });
    }
    let count = |c: EvidenceClass| {
        report
            .findings
            .iter()
            .filter(|f| f.class == c && f.protected.is_none())
            .count()
    };
    app.set_counts(
        format!(
            "{} safe to remove · {} likely leftovers · {} possible leftovers · {} protected. Nothing was changed.",
            count(EvidenceClass::Proof),
            count(EvidenceClass::Strong),
            count(EvidenceClass::Weak),
            s.protected.len()
        )
        .into(),
    );
    app.set_total_mb(s.total_bytes as f32 / 1_048_576.0);
    app.set_app_count(s.groups.len() as i32);
    app.set_sections(ModelRc::new(VecModel::from(sections(cards))));
}

/// Deals cards into `n` columns, left to right, so reading across a row keeps
/// the biggest first.
fn columns(cards: &[AppCard], n: usize) -> ModelRc<Column> {
    let cols: Vec<Column> = (0..n)
        .map(|k| Column {
            cards: ModelRc::new(VecModel::from(
                cards.iter().skip(k).step_by(n).cloned().collect::<Vec<_>>(),
            )),
        })
        .collect();
    ModelRc::new(VecModel::from(cols))
}

/// Splits the app cards by label, in the order Safe to remove, Likely
/// leftovers, Possible leftovers, Protected. Possible leftovers under 1 MB get
/// a folded section of their own; Possible leftovers and Protected start
/// folded.
fn sections(cards: Vec<AppCard>) -> Vec<Section> {
    let model = |v: Vec<AppCard>| ModelRc::new(VecModel::from(v));
    let of = |lvl: i32, small: Option<bool>| -> Vec<AppCard> {
        cards
            .iter()
            .filter(|c| c.level == lvl && small.is_none_or(|s| c.small == s))
            .cloned()
            .collect()
    };
    let parts: [(&str, &str, i32, bool, Vec<AppCard>); 5] = [
        (
            "Safe to remove",
            "The app or file these point to no longer exists.",
            0,
            false,
            of(0, None),
        ),
        (
            "Likely leftovers",
            "Strong signs these belong to a removed app. Review before removing.",
            1,
            false,
            of(1, None),
        ),
        (
            "Possible leftovers",
            "No matching installed app was found. These may contain saved games or settings.",
            2,
            true,
            of(2, Some(false)),
        ),
        (
            "Small possible leftovers",
            "Each under 1 MB, or settings only.",
            2,
            true,
            of(2, Some(true)),
        ),
        (
            "Protected",
            "Used by Windows or shared components. Residue won't remove these.",
            3,
            true,
            of(3, None),
        ),
    ];
    parts
        .into_iter()
        .filter(|(.., mine)| !mine.is_empty())
        .map(|(title, note, lvl, folded, mine)| {
            // Protected is one card; its count is in items, not apps.
            let count = if lvl == 3 {
                mine[0].size.to_string()
            } else {
                plural(mine.len(), "app", "apps")
            };
            Section {
                title: title.into(),
                note: note.into(),
                count: count.into(),
                level: lvl,
                folded,
                cols2: columns(&mine, 2),
                cols3: columns(&mine, 3),
                cols4: columns(&mine, 4),
                cards: model(mine),
            }
        })
        .collect()
}

/// Runs the scan on this thread, reporting progress to the window, and keeps
/// the owner history for next time. Runs on a worker thread.
#[cfg(windows)]
fn run_scan(progress: &dyn Fn(f32, &str)) -> Result<Report, String> {
    use residue_core::history::OwnerHistory;
    let env = |n: &str| std::env::var(n).ok();
    let history_path = data_dir().map(|d| d.join("history.json"));
    let history = history_path
        .as_ref()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|t| OwnerHistory::from_json(&t))
        .unwrap_or_default();
    let config = residue_scan::ScanConfig {
        roots: residue_winsys::protected_roots(&env),
        windows_dir: env("SystemRoot"),
        history,
    };
    let view = residue_winsys::WindowsView::new();
    let (report, history) = residue_scan::scan_with_progress(&view, &config, progress);
    if let (Some(dir), Some(path)) = (data_dir(), history_path) {
        let _ = std::fs::create_dir_all(dir);
        if let Ok(text) = serde_json::to_string_pretty(&history) {
            let _ = std::fs::write(path, text);
        }
    }
    Ok(report)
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
    false
}

fn main() -> Result<(), slint::PlatformError> {
    // OpenGL (FemtoVG) in an opaque window: Windows draws Mica behind it.
    #[cfg(windows)]
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("femtovg".into())
        .with_winit_window_attributes_hook(|a| a.with_transparent(false))
        .select()?;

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
    app.set_data_folder(
        data_dir()
            .map(|d| d.display().to_string())
            .unwrap_or_default()
            .into(),
    );

    {
        let weak = app.as_weak();
        app.on_start_scan(move || {
            let Some(app) = weak.upgrade() else { return };
            if app.get_screen() == 1 {
                return;
            }
            app.set_screen(1);
            app.set_progress(0.0);
            app.set_scan_where("Starting…".into());
            app.set_notice("".into());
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
                            show_report(&app, &report);
                            if let Ok(mut last) = LAST.lock() {
                                *last = Some(report);
                            }
                            app.set_progress(1.0);
                            app.set_screen(2);
                        }
                        Err(e) => {
                            app.set_scan_where(format!("The scan stopped: {e}").into());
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
                if app.get_screen() != 1 {
                    app.set_screen(0);
                }
            }
        });
    }
    {
        let weak = app.as_weak();
        app.on_export_report(move || {
            let Some(app) = weak.upgrade() else { return };
            let Some(report) = LAST.lock().ok().and_then(|l| l.clone()) else {
                return;
            };
            let stamp = residue_core::time::file_stamp(std::time::SystemTime::now());
            let Some(folder) = data_dir().map(|d| d.join("reports")) else {
                app.set_notice("Could not save the report: LOCALAPPDATA is not set".into());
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
                Err(e) => app.set_notice(format!("Could not save the report: {e}").into()),
            }
        });
    }
    app.on_run_as_admin(|| {
        if win::relaunch_as_admin() {
            let _ = slint::quit_event_loop();
        }
    });

    // For screenshots and UI work: show a saved report instead of scanning.
    if let Some(path) = std::env::var_os("RESIDUE_PREVIEW_REPORT") {
        let parsed = std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|t| serde_json::from_str::<Report>(&t).map_err(|e| e.to_string()));
        if let Err(e) = &parsed {
            eprintln!("RESIDUE_PREVIEW_REPORT: {e}");
        }
        if let Ok(report) = parsed {
            show_report(&app, &report);
            if let Ok(mut last) = LAST.lock() {
                *last = Some(report);
            }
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
