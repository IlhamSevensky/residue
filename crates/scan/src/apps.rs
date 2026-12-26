//! The installed apps, and the record of what belongs to one of them.
//!
//! Unlike the scan for leftovers, which hides a folder at the slightest sign of
//! an owner, a record has to be sure that something *is* this app's. So names are
//! matched more strictly here, and everything another app also claims is marked.

use std::collections::HashSet;

use residue_core::app::*;
use residue_core::channel::Channel;
use residue_core::cmdline::CmdTarget;
use residue_core::names::{clean_app_name, clean_publisher, is_generic_name, Likeness, Name};
use residue_core::paths::{expand_env, file_name, is_judgeable, is_within, normalize, parent};
use residue_core::system::*;
use residue_core::*;

use crate::launchers::{games, still_has, Game, Launcher};
use crate::unclaimed::{
    alive, holds_no_files, is_system_dir, key, left_alone_by_name, menu_roots, program_names,
    roots, Claim,
};
use crate::{surely_missing, Inventory, Scan, ScanConfig};

/// The apps Residue knows of, and what it could not read.
#[derive(Debug, Clone, Default)]
pub struct AppList {
    pub apps: Vec<InstalledApp>,
    pub not_read: Vec<String>,
}

/// Every installed app, by name.
pub fn installed_apps(view: &dyn SystemView, config: &ScanConfig) -> AppList {
    // Only what the list needs; reading shortcuts and tasks takes seconds.
    let inv = Inventory::uninstall_only(view);
    list(&Scan::looking(view, config, inv))
}

/// Parts that other apps rely on without saying so anywhere Residue can read.
pub fn shared_part(name: &str) -> bool {
    let n = name.to_lowercase();
    [
        "microsoft visual c++",
        "microsoft .net",
        "microsoft asp.net",
        "microsoft windows desktop runtime",
        "microsoft edge webview2",
        "microsoft directx",
        "vulkan run time",
        "vulkanrt",
        "steamworks common redistributables",
        "microsoft gameinput",
    ]
    .iter()
    .any(|p| n.starts_with(p))
        || (n.starts_with("microsoft") && n.contains("redistributable"))
}

/// The id of an app with a line in Installed apps (see `docs/app-record.md`).
pub fn entry_id(e: &UninstallEntry) -> String {
    key_id(e.hive, e.view, &e.key_name)
}

/// The same from the parts of its key.
pub fn key_id(hive: Option<Hive>, view: Option<RegView>, key_name: &str) -> String {
    let place = match (hive, view) {
        (Some(Hive::CurrentUser), _) => "HKCU:64",
        (_, Some(RegView::Wow32)) => "HKLM:32",
        _ => "HKLM:64",
    };
    format!("{place}:{key_name}")
}

/// `20261103` as `2026-11-03`.
fn day(raw: &str) -> Option<String> {
    let r = raw.trim();
    (r.len() == 8 && r.chars().all(|c| c.is_ascii_digit()) && !r.starts_with('0'))
        .then(|| format!("{}-{}-{}", &r[..4], &r[4..6], &r[6..]))
}

fn local_dir(raw: &str) -> Option<String> {
    let d = raw.trim().trim_matches('"').trim_end_matches('\\');
    (is_judgeable(d) && d.len() > 3).then(|| d.to_string())
}

fn way_of(s: &Scan, e: &UninstallEntry, msi: Option<&HashSet<String>>) -> UninstallWay {
    let is_code = |c: &str| c.len() == 38 && c.starts_with('{');
    let by_product = |code: String| match msi {
        Some(known) if !known.contains(&code) => UninstallWay::Missing,
        _ => UninstallWay::Msi(code),
    };
    if e.windows_installer && is_code(&e.key_name) {
        return by_product(e.key_name.to_uppercase());
    }
    let command = e.uninstall_string.trim();
    if command.is_empty() {
        return UninstallWay::Missing;
    }
    match s.resolve(command) {
        CmdTarget::MsiProduct(code) => by_product(code),
        CmdTarget::Path(p) if surely_missing(s.view, &p) => UninstallWay::Missing,
        _ => UninstallWay::Command(command.to_string()),
    }
}

pub(crate) fn list(s: &Scan) -> AppList {
    let mut out = AppList::default();
    let games = games(s.view, &s.inv);
    let mut seen_games = HashSet::new();
    for g in &games {
        if !seen_games.insert(g.id()) {
            continue;
        }
        out.apps.push(game_app(s, g));
    }
    let msi = match s.view.msi_product_codes() {
        Ok(c) => Some(c.into_iter().map(|c| c.to_uppercase()).collect()),
        Err(e) => {
            out.not_read
                .push(format!("Windows Installer: {}", e.reason));
            None
        }
    };
    match &s.inv.uninstall {
        Err(e) => out.not_read.push(format!("Installed apps: {}", e.reason)),
        Ok(r) => {
            for e in &r.errors {
                out.not_read.push(format!("Installed apps: {e}"));
            }
            let mut seen = HashSet::new();
            for e in &r.items {
                let name = e.display_name.trim();
                if e.is_update || e.system_component || name.is_empty() {
                    continue;
                }
                // Residue removes itself from About, or from Windows' Installed apps.
                let own = [Channel::Prod, Channel::Staging].map(|c| c.app_name());
                if own.contains(&e.key_name.as_str()) {
                    continue;
                }
                let steam_id = e.key_name.strip_prefix("Steam App ");
                let is_listed_game = games.iter().any(|g| match g.launcher {
                    Launcher::Steam => steam_id == Some(g.key.as_str()),
                    Launcher::Epic => normalize(&g.dir) == normalize(&e.install_location),
                });
                // The same app under two keys, such as in both registry views.
                let twin = (
                    name.to_lowercase(),
                    e.uninstall_string.trim().to_lowercase(),
                );
                if is_listed_game || (!twin.1.is_empty() && !seen.insert(twin)) {
                    continue;
                }
                let way = match steam_id {
                    Some(id) => UninstallWay::Steam(id.to_string()),
                    None => way_of(s, e, msi.as_ref()),
                };
                let source = match (&way, e.windows_installer) {
                    (UninstallWay::Steam(_), _) => AppSource::Steam,
                    (UninstallWay::Msi(_), _) | (_, true) => AppSource::WindowsInstaller,
                    _ => AppSource::Classic,
                };
                let refused = if shared_part(name) {
                    Some("Other apps may need this shared part.".to_string())
                } else if name.eq_ignore_ascii_case("microsoft edge") {
                    Some("Part of Windows.".to_string())
                } else if e.no_remove {
                    Some("Its maker doesn't allow uninstalling it.".to_string())
                } else {
                    None
                };
                out.apps.push(InstalledApp {
                    identity: AppIdentity {
                        id: match steam_id {
                            Some(id) => format!("STEAM:{id}"),
                            None => entry_id(e),
                        },
                        name: name.to_string(),
                        publisher: e.publisher.trim().to_string(),
                        version: e.version.trim().to_string(),
                        source,
                        all_users: e.hive != Some(Hive::CurrentUser),
                    },
                    size_bytes: (e.estimated_kb > 0).then(|| u64::from(e.estimated_kb) * 1024),
                    installed_on: day(&e.install_date),
                    install_dir: local_dir(&e.install_location),
                    way,
                    refused,
                });
            }
        }
    }
    match s.view.store_packages() {
        Err(e) => out.not_read.push(format!("Store apps: {}", e.reason)),
        Ok(all) => {
            // Windows' own parts come as packages too, dozens of them, and can't be
            // uninstalled. Windows doesn't list them either.
            let own =
                |p: &StorePackage| !p.is_framework && !p.is_system && !is_part(s, &out.apps, p);
            let all: Vec<StorePackage> = all.into_iter().filter(own).collect();
            for p in all {
                out.apps.push(InstalledApp {
                    identity: AppIdentity {
                        id: format!("STORE:{}", p.family),
                        name: p.name,
                        publisher: p.publisher,
                        version: p.version,
                        source: AppSource::Store,
                        all_users: false,
                    },
                    size_bytes: None,
                    installed_on: p.installed_on,
                    install_dir: None,
                    way: UninstallWay::Package(p.full_name),
                    refused: None,
                });
            }
        }
    }
    out.apps
        .sort_by_cached_key(|a| (a.identity.name.to_lowercase(), a.identity.id.to_lowercase()));
    out
}

/// Whether a package only belongs to an app in the list that came with a classic
/// installer: its programs are in that app's folder. Uninstalling the app takes
/// it along, and uninstalling it alone would leave the app.
fn is_part(s: &Scan, apps: &[InstalledApp], p: &StorePackage) -> bool {
    let Some(ext) = p.external.as_deref().and_then(local_dir) else {
        return false;
    };
    let own = |d: &str| {
        let t = Target::Folder { path: d.into() };
        !d.is_empty() && protect::check(&t, &s.config.roots).is_none()
    };
    let same = |d: &str| own(d) && own(&ext) && (is_within(&ext, d) || is_within(d, &ext));
    apps.iter()
        .filter_map(|a| a.install_dir.as_deref())
        .any(same)
        || s.inv.uninstall.iter().flat_map(|r| &r.items).any(|e| {
            let listed = apps.iter().any(|a| a.identity.id == entry_id(e));
            // Many entries don't say where the app is, but their uninstaller is there.
            listed
                && match s.resolve(&e.uninstall_string) {
                    CmdTarget::Path(p) => parent(&p).is_some_and(|d| same(&d)),
                    _ => false,
                }
        })
}

/// Other lines in the list that are the same app as the one on a record.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Others {
    /// While one of these is installed, the app is not gone.
    pub same: Vec<String>,
    /// Another version or edition, in a place of its own.
    pub beside: Vec<String>,
}

pub fn others(view: &dyn SystemView, config: &ScanConfig, rec: &AppRecord) -> Others {
    let s = Scan::looking(view, config, Inventory::uninstall_only(view));
    others_in(&s, &list(&s), rec)
}

/// The same app can come as a classic installer, from the Store and from a
/// launcher, and all of them use the same data.
pub(crate) fn others_in(s: &Scan, list: &AppList, rec: &AppRecord) -> Others {
    let family = |a: AppSource| match a {
        AppSource::Classic | AppSource::WindowsInstaller => 0,
        AppSource::Store => 1,
        AppSource::Steam => 2,
        AppSource::Epic => 3,
    };
    let me = &rec.app;
    let name = key(&clean_app_name(&me.name));
    let folders = crate::review::folders(rec);
    let packages = s.view.store_packages().unwrap_or_default();
    let mut out = Others::default();
    for a in &list.apps {
        let it = &a.identity;
        if it.id.eq_ignore_ascii_case(&me.id) {
            continue;
        }
        // A line that outlived its app is not an installed app.
        let dir = a.install_dir.as_deref();
        if a.way == UninstallWay::Missing && dir.is_none_or(|d| surely_missing(s.view, d)) {
            continue;
        }
        let part = packages.iter().any(|p| {
            it.id.strip_prefix("STORE:") == Some(p.family.as_str())
                && p.external
                    .as_deref()
                    .is_some_and(|e| folders.iter().any(|f| is_within(e, f)))
        });
        let shown = format!("{} ({})", it.name, it.source.label());
        let named = !name.is_empty() && key(&clean_app_name(&it.name)) == name;
        let same_place = dir.is_some_and(|d| folders.iter().any(|f| normalize(f) == normalize(d)));
        if part
            || (named
                && (family(it.source) != family(me.source)
                    || it.name.eq_ignore_ascii_case(&me.name)
                    || same_place))
        {
            out.same.push(shown);
        } else if named {
            out.beside.push(shown);
        }
    }
    out
}

/// Whether anything of the app on a record is still installed. `None` when that
/// can't be told.
pub(crate) fn any_installed(s: &Scan, list: &AppList, rec: &AppRecord) -> Option<bool> {
    match installed_in(s, list, &rec.app) {
        Some(false) => Some(!others_in(s, list, rec).same.is_empty()),
        other => other,
    }
}

fn game_app(s: &Scan, g: &Game) -> InstalledApp {
    // What the launcher also put in the installed apps, if anything.
    let entry = s
        .inv
        .uninstall
        .iter()
        .flat_map(|r| &r.items)
        .find(|e| match g.launcher {
            Launcher::Steam => e.key_name.strip_prefix("Steam App ") == Some(g.key.as_str()),
            Launcher::Epic => normalize(&e.install_location) == normalize(&g.dir),
        });
    let command = entry.map(|e| e.uninstall_string.trim()).unwrap_or_default();
    InstalledApp {
        identity: AppIdentity {
            id: g.id(),
            name: g.name.clone(),
            publisher: entry.map(|e| e.publisher.clone()).unwrap_or_default(),
            version: g.version.clone(),
            source: match g.launcher {
                Launcher::Steam => AppSource::Steam,
                Launcher::Epic => AppSource::Epic,
            },
            all_users: true,
        },
        size_bytes: g.bytes,
        installed_on: entry.and_then(|e| day(&e.install_date)),
        install_dir: local_dir(&g.dir),
        way: match g.launcher {
            Launcher::Steam => UninstallWay::Steam(g.key.clone()),
            Launcher::Epic if !command.is_empty() => UninstallWay::Command(command.to_string()),
            Launcher::Epic => UninstallWay::EpicLauncher,
        },
        refused: shared_part(&g.name).then(|| "Other apps may need this shared part.".to_string()),
    }
}

/// Whether an app is still installed. `None` when that can't be told, which
/// must never be taken for "gone".
pub fn still_installed(
    view: &dyn SystemView,
    config: &ScanConfig,
    app: &AppIdentity,
) -> Option<bool> {
    let s = Scan::looking(view, config, Inventory::uninstall_only(view));
    installed_in(&s, &list(&s), app)
}

pub(crate) fn installed_in(s: &Scan, list: &AppList, app: &AppIdentity) -> Option<bool> {
    let view = s.view;
    if list.apps.iter().any(|a| a.identity.id == app.id) {
        return Some(true);
    }
    if app.source == AppSource::Store {
        // Asked directly, because the list leaves out parts of other apps.
        let family = app.id.strip_prefix("STORE:").unwrap_or_default();
        let all = view.store_packages().ok()?;
        return Some(all.iter().any(|p| p.family.eq_ignore_ascii_case(family)));
    }
    // One other app's unreadable entry says nothing about this app.
    let key = app.id.splitn(3, ':').nth(2).unwrap_or_default();
    let other = |e: &str| match e.rsplit_once(": ") {
        Some((name, _)) => !name.contains(r"\Uninstall") && !name.eq_ignore_ascii_case(key),
        None => false,
    };
    match &s.inv.uninstall {
        Ok(r) if r.errors.iter().all(|e| other(e)) => {}
        _ => return None,
    }
    if app.id.starts_with(crate::recorded::UNLISTED) {
        return None;
    }
    still_has(view, &s.inv, &app.id)
}

impl Inventory {
    /// Only the installed apps list; everything else reads as empty.
    pub(crate) fn uninstall_only(view: &dyn SystemView) -> Self {
        fn none<T>() -> crate::Source<T> {
            Ok(Read::default())
        }
        Inventory {
            run: none(),
            uninstall: view.uninstall_entries(),
            services: none(),
            shortcuts: none(),
            tasks: none(),
            app_paths: none(),
            shared: none(),
            open_with: none(),
            file_types: none(),
            classes: none().into(),
            fonts: none(),
        }
    }
}

/// The parts of an app that point to one of its programs, or are its own entry.
struct Starters {
    found: Vec<(Target, Evidence)>,
}

fn uninstall_target(e: &UninstallEntry) -> Option<Target> {
    Some(Target::RegKey {
        hive: e.hive?,
        view: e.view?,
        key: e.key.clone(),
    })
}

/// Entries that start a program inside `dir`, or belong to Windows Installer
/// product `msi`.
fn starters(s: &Scan, dir: Option<&str>, msi: Option<&str>) -> Starters {
    let mut found = Vec::new();
    let inside = |p: &str| dir.is_some_and(|d| is_within(p, d));
    let runs = |cmd: &str| match s.resolve(cmd) {
        CmdTarget::Path(p) if inside(&p) => Some(p),
        _ => None,
    };
    let mut add = |target: Target, program: &str| {
        found.push((
            target,
            Evidence::new(
                EvidenceKind::StartsAppProgram,
                format!("Starts {program}, which belongs to the app"),
            ),
        ));
    };
    for v in s.inv.run.iter().flat_map(|r| &r.items) {
        if let Some(p) = runs(&v.command) {
            let t = Target::RegValue {
                hive: v.hive,
                view: v.view,
                key: v.key.clone(),
                name: v.name.clone(),
            };
            add(t, &p);
        }
    }
    for v in s.inv.services.iter().flat_map(|r| &r.items) {
        if v.is_driver {
            continue;
        }
        if let Some(p) = runs(&v.image_path).or_else(|| runs(&v.service_dll)) {
            add(
                Target::Service {
                    name: v.name.clone(),
                },
                &p,
            );
        }
    }
    for v in s.inv.tasks.iter().flat_map(|r| &r.items) {
        let programs: Vec<_> = v
            .programs
            .iter()
            .map(|p| runs(&format!("\"{}\"", p.trim().trim_matches('"'))))
            .collect();
        // Every action is the app's, or the task is not only the app's.
        if v.other_actions == 0 && !programs.is_empty() && programs.iter().all(Option::is_some) {
            let p = programs[0].clone().unwrap_or_default();
            add(
                Target::Task {
                    path: v.path.clone(),
                },
                &p,
            );
        }
    }
    for v in s.inv.shortcuts.iter().flat_map(|r| &r.items) {
        let t = expand_env(&v.target, &|n| s.view.env(n));
        let product = v.msi_product.as_deref().map(str::to_uppercase);
        if inside(&t) || (product.is_some() && product.as_deref() == msi) {
            let what = if t.is_empty() { "a program" } else { &t };
            add(
                Target::Shortcut {
                    path: v.path.clone(),
                },
                what,
            );
        }
    }
    for v in s.inv.app_paths.iter().flat_map(|r| &r.items) {
        let p = expand_env(v.path.trim().trim_matches('"'), &|n| s.view.env(n));
        if inside(&p) {
            let t = Target::RegKey {
                hive: v.hive,
                view: v.view,
                key: v.key.clone(),
            };
            add(t, &p);
        }
    }
    let all_run = |commands: &[String]| {
        let own: Vec<_> = commands.iter().map(|c| runs(c)).collect();
        (!own.is_empty() && own.iter().all(Option::is_some))
            .then(|| own[0].clone().unwrap_or_default())
    };
    for v in s.inv.open_with.iter().flat_map(|r| &r.items) {
        if let Some(p) = all_run(&v.commands) {
            let t = Target::RegKey {
                hive: v.hive,
                view: v.view,
                key: v.key.clone(),
            };
            add(t, &p);
        }
    }
    for v in s.inv.file_types.iter().flat_map(|r| &r.items) {
        if let Some(p) = all_run(&v.commands) {
            let t = Target::RegKey {
                hive: Hive::CurrentUser,
                view: RegView::Native64,
                key: v.key.clone(),
            };
            add(t, &p);
        }
    }
    for v in s.classes().iter().flat_map(|r| &r.items) {
        if let Some(p) = all_run(&v.commands) {
            let t = Target::RegKey {
                hive: v.hive,
                view: v.view,
                key: v.key.clone(),
            };
            add(t, &p);
        }
    }
    Starters { found }
}

/// The folder the app is installed in, when that is sure enough to call its own.
fn own_folder(
    s: &Scan,
    app: &InstalledApp,
    entry: Option<&UninstallEntry>,
) -> Option<(String, String)> {
    let name = &app.identity.name;
    let usable = |d: &str| {
        let t = Target::Folder { path: d.into() };
        is_judgeable(d)
            && protect::check(&t, &s.config.roots).is_none()
            && !is_system_dir(file_name(d))
            && s.view.path_state(d) == PathState::Exists
    };
    if let Some(d) = app.install_dir.as_deref().filter(|d| usable(d)) {
        return Some((d.to_string(), format!("{name} is installed in it")));
    }
    if let UninstallWay::Msi(code) = &app.way {
        if let Some(d) = common_folder(s, &s.view.msi_product_files(code)).filter(|d| usable(d)) {
            return Some((d, format!("Windows Installer put {name} in it")));
        }
    }
    // Its uninstaller's or icon's folder, but only when that has the app's name:
    // some apps keep the uninstaller in a place they share with others.
    let e = entry?;
    let icon = e.display_icon.trim();
    [e.uninstall_string.as_str(), icon].iter().find_map(|cmd| {
        let CmdTarget::Path(p) = s.resolve(cmd) else {
            return None;
        };
        let mut dir = parent(&p)?;
        for _ in 0..2 {
            if usable(&dir) && named_after(file_name(&dir), &[clean_app_name(name)]) {
                return Some((dir, format!("The uninstaller of {name} is in it")));
            }
            dir = parent(&dir)?;
        }
        None
    })
}

/// The deepest folder that holds all of a product's files, apart from what it
/// put in Windows and in shared folders.
fn common_folder(s: &Scan, files: &[String]) -> Option<String> {
    let shared = |f: &str| {
        s.in_windows_dir(f)
            || [
                "CommonProgramFiles",
                "CommonProgramFiles(x86)",
                "CommonProgramW6432",
            ]
            .iter()
            .filter_map(|n| s.view.env(n))
            .any(|c| is_within(f, &c))
    };
    let mut dirs = files
        .iter()
        .filter(|f| !shared(f))
        .filter_map(|f| parent(f));
    let mut common = dirs.next()?;
    for d in dirs {
        while !is_within(&d, &common) {
            common = parent(&common)?;
        }
    }
    Some(common)
}

/// Whether a folder or key is called like this app.
pub fn is_named_after(name: &str, app: &str) -> bool {
    let own = clean_app_name(app);
    key(&own).len() >= 3 && !is_generic_name(name) && named_after(name, &[own])
}

/// Whether a folder or key has one of the app's own names. Whole names, or one
/// beginning with all the words of the other when both are long enough to mean something.
fn named_after(name: &str, own: &[String]) -> bool {
    let name = Name::of(name);
    let long = |n: &Name| n.key().len() >= 6;
    name.key().len() >= 3
        && own
            .iter()
            .map(|o| Name::of(o))
            .any(|o| match o.likeness(&name) {
                Likeness::Same => true,
                Likeness::Words => long(&o) && long(&name),
                Likeness::Letters | Likeness::Different => false,
            })
}

/// Writes down everything that belongs to one app, while it is installed.
pub fn record_app(view: &dyn SystemView, config: &ScanConfig, app: &InstalledApp) -> AppRecord {
    let inv = Inventory::read(view, &|_, _| {});
    let now = residue_core::time::rfc3339(std::time::SystemTime::now());
    let mut rec = AppRecord::new(app.identity.clone(), RecordOrigin::BeforeUninstall, now);
    let mut s = Scan::looking(view, config, inv).with_recordings();
    rec.not_read = s.inv.unreadable();
    let is_game = matches!(app.identity.source, AppSource::Steam | AppSource::Epic);

    let entry = s
        .inv
        .uninstall
        .iter()
        .flat_map(|r| &r.items)
        .find(|e| match app.identity.id.strip_prefix("STEAM:") {
            Some(id) => e.key_name.strip_prefix("Steam App ") == Some(id),
            None => entry_id(e) == app.identity.id,
        })
        .cloned();
    if let Some(t) = entry.as_ref().and_then(uninstall_target) {
        rec.add(RecordItem {
            target: t,
            evidence: vec![Evidence::new(
                EvidenceKind::UninstallEntry,
                "The app's line in Installed apps",
            )],
            used_by: vec![],
            contents: None,
        });
    }

    // Its folder, and what starts programs in it. A launcher looks after its
    // games' folders itself, so those only serve to find the rest.
    let own = if is_game {
        app.install_dir.clone().map(|d| (d, String::new()))
    } else {
        own_folder(&s, app, entry.as_ref())
    };
    if let (Some((dir, why)), false) = (&own, is_game) {
        rec.add(RecordItem {
            target: Target::Folder { path: dir.clone() },
            evidence: vec![Evidence::new(EvidenceKind::InstallFolder, why.clone())],
            used_by: vec![],
            contents: view.folder_facts(dir),
        });
    }
    let msi = match &app.way {
        UninstallWay::Msi(code) => Some(code.as_str()),
        _ => None,
    };
    // The folder its entry names tells what its programs are, also when that folder
    // itself is never offered, such as one that begins with "Microsoft".
    let home = own.as_ref().map(|(d, _)| d.clone()).or_else(|| {
        app.install_dir.clone().filter(|d| {
            let t = Target::Folder { path: d.clone() };
            protect::check(&t, &config.roots).is_none() && view.path_state(d) == PathState::Exists
        })
    });
    for (target, e) in starters(&s, home.as_deref(), msi).found {
        rec.add(RecordItem {
            target,
            evidence: vec![e],
            used_by: vec![],
            contents: None,
        });
    }

    // Data folders and settings with its name.
    if app.identity.source == AppSource::Store {
        store_data(&s, &mut rec);
    } else {
        let mut names = Vec::new();
        if let Some(dir) = &home {
            if !is_generic_name(file_name(dir)) && !is_system_dir(file_name(dir)) {
                names.push(key(file_name(dir)));
            }
            names.extend(program_names(&s, dir).iter().map(|p| key(p)));
        }
        // A recording of its installation knows its programs too.
        let recordings = s.recorded.iter().map(|(r, _)| r);
        for r in recordings.filter(|r| r.app.id.eq_ignore_ascii_case(&app.identity.id)) {
            names.extend(recorded_names(r));
        }
        rec.names = names;
        let names = names_of(&rec);
        rec.names = names.iter().map(|n| key(n)).collect();
        rec.names.sort();
        rec.names.dedup();
        let vendor = key(&clean_publisher(&app.identity.publisher));
        data_folders(&s, &mut rec, &names, &vendor);
        settings_keys(&s, &mut rec, &names, &vendor);
    }

    // Who else uses any of it: everyone but this app.
    let look_past = rec.clone();
    s.inv.forget(&look_past, &[]);
    s.without = Some(&look_past);
    let others = alive(&s);
    for i in &mut rec.items {
        i.used_by = users_of(&others, i);
    }
    rec
}

/// Names of the programs in the folders of a recorded app.
fn recorded_names(r: &AppRecord) -> Vec<String> {
    let stem = |p: &String| {
        let f = file_name(p).to_lowercase();
        f.strip_suffix(".exe").map(str::to_string)
    };
    let programs = r.programs.iter().filter_map(stem);
    programs
        .filter(|n| !is_generic_name(n))
        .map(|n| key(&n))
        .collect()
}

/// What the folders and settings of the app on a record are called.
fn names_of(rec: &AppRecord) -> Vec<String> {
    let mut names = rec.names.clone();
    // As it is written, to know its words.
    names.push(clean_app_name(&rec.app.name));
    names.extend(recorded_names(rec));
    names.retain(|n| n.len() >= 3);
    names.sort();
    names.dedup();
    names
}

/// Looks once more after an uninstall, for what is not on the record: folders and
/// settings with the app's name that were made later or that its uninstaller made,
/// and the 32-bit or 64-bit half of a settings key.
pub fn look_again(view: &dyn SystemView, config: &ScanConfig, rec: &mut AppRecord) {
    if matches!(
        rec.app.source,
        AppSource::Store | AppSource::Steam | AppSource::Epic
    ) {
        return;
    }
    let s = Scan::looking(view, config, Inventory::uninstall_only(view));
    let mut new = AppRecord::new(rec.app.clone(), rec.origin, String::new());
    let vendor = key(&clean_publisher(&rec.app.publisher));
    let names = names_of(rec);
    data_folders(&s, &mut new, &names, &vendor);
    settings_keys(&s, &mut new, &names, &vendor);
    other_halves(&s, rec, &mut new);
    settings_for_everyone(&s, rec, &names, &mut new);
    let covered = |t: &Target| {
        rec.items.iter().any(|i| match (&i.target, t) {
            (Target::Folder { path: have }, Target::Folder { path }) => {
                is_within(path, have) || is_within(have, path)
            }
            (
                Target::RegKey {
                    hive: h, key: have, ..
                },
                Target::RegKey { hive, key, .. },
            ) => h == hive && (is_within(key, have) || is_within(have, key)),
            _ => false,
        })
    };
    new.items.retain(|i| !covered(&i.target));
    for i in new.items {
        rec.add(i);
    }
}

/// Settings for everyone are kept twice, for 64-bit and for 32-bit programs. An
/// app with a key in one place, or with settings of the user, often has the other.
fn other_halves(s: &Scan, rec: &AppRecord, new: &mut AppRecord) {
    for i in &rec.items {
        let Target::RegKey { key: from, .. } = &i.target else {
            continue;
        };
        let mut parts: Vec<&str> = from.split('\\').filter(|p| !p.is_empty()).collect();
        parts.retain(|p| !p.eq_ignore_ascii_case("wow6432node"));
        let [top, rest @ ..] = parts.as_slice() else {
            continue;
        };
        // Windows shares these between both, or keeps its own things in them.
        let shared = ["classes", "clients", "microsoft", "policies"];
        if !top.eq_ignore_ascii_case("software")
            || rest.is_empty()
            || shared.contains(&&*rest[0].to_lowercase())
            || is_system_dir(rest[0])
        {
            continue;
        }
        let rest = rest.join("\\");
        for (reg, path) in [
            (RegView::Native64, format!(r"SOFTWARE\{rest}")),
            (RegView::Wow32, format!(r"SOFTWARE\WOW6432Node\{rest}")),
        ] {
            if s.view.key_exists(Hive::LocalMachine, &path) != Some(true) {
                continue;
            }
            new.add(RecordItem {
                target: Target::RegKey {
                    hive: Hive::LocalMachine,
                    view: reg,
                    key: path,
                },
                evidence: vec![Evidence::new(
                    EvidenceKind::NamedAfterApp,
                    format!("Has the same name as {}", i.target.display()),
                )],
                used_by: vec![],
                contents: None,
            });
        }
    }
}

/// Settings for all users with the app's name: directly in `SOFTWARE`, or in the key
/// of its maker. They are only shown; see `Reach::App` in residue-quarantine.
fn settings_for_everyone(s: &Scan, rec: &AppRecord, names: &[String], new: &mut AppRecord) {
    let app = clean_app_name(&rec.app.name);
    let maker = clean_publisher(&rec.app.publisher);
    let fine = |n: &str| {
        key(n).len() >= 3
            && !n.contains('\\')
            && !is_generic_name(n)
            && !is_system_dir(n)
            && left_alone_by_name(n).is_none()
    };
    let mut paths = Vec::new();
    if fine(&app) {
        paths.push(app.clone());
    }
    if fine(&maker) {
        // `Pinecone Reel` is often just `Reel` in the key of Pinecone.
        let short = app
            .get(..maker.len())
            .filter(|start| start.eq_ignore_ascii_case(&maker))
            .map(|start| app[start.len()..].trim());
        let own = short.into_iter().chain([app.as_str()]);
        let own = own.chain(names.iter().map(String::as_str));
        paths.extend(own.filter(|n| fine(n)).map(|n| format!(r"{maker}\{n}")));
    }
    for path in paths {
        for (view, path) in [
            (RegView::Native64, format!(r"SOFTWARE\{path}")),
            (RegView::Wow32, format!(r"SOFTWARE\WOW6432Node\{path}")),
        ] {
            if s.view.key_exists(Hive::LocalMachine, &path) == Some(true) {
                new.add(RecordItem {
                    target: Target::RegKey {
                        hive: Hive::LocalMachine,
                        view,
                        key: path,
                    },
                    evidence: named_evidence(),
                    used_by: vec![],
                    contents: None,
                });
            }
        }
    }
}

/// Another installed app that the same setup brought along, such as a runtime.
/// It has a line of its own in Installed apps, and other apps may need it.
pub(crate) struct Guest {
    pub id: String,
    name: String,
    line: Target,
    dirs: Vec<String>,
    files: Vec<String>,
}

pub(crate) fn guests(s: &Scan, rec: &AppRecord) -> Vec<Guest> {
    let msi: Option<HashSet<String>> = s
        .view
        .msi_product_codes()
        .ok()
        .map(|c| c.iter().map(|c| c.to_uppercase()).collect());
    let mut out = Vec::new();
    for e in s.inv.uninstall.iter().flat_map(|r| &r.items) {
        let Some(line) = uninstall_target(e).filter(|t| rec.has(t)) else {
            continue;
        };
        let dir = local_dir(&e.install_location);
        // A line that outlived its app: nothing it points to is there.
        let dead = !e.uninstall_string.trim().is_empty()
            && way_of(s, e, msi.as_ref()) == UninstallWay::Missing
            && dir.as_deref().is_none_or(|d| surely_missing(s.view, d));
        if entry_id(e).eq_ignore_ascii_case(&rec.app.id) || dead {
            continue;
        }
        let name = clean_app_name(&e.display_name);
        let files: Vec<String> = match way_of(s, e, None) {
            UninstallWay::Msi(code) => s.view.msi_product_files(&code),
            _ => Vec::new(),
        };
        let usable = |d: &String| {
            let t = Target::Folder { path: d.clone() };
            protect::check(&t, &s.config.roots).is_none()
        };
        let mut dirs: Vec<String> = files.iter().filter_map(|f| parent(f)).collect();
        dirs.extend(dir);
        dirs.retain(usable);
        out.push(Guest {
            id: entry_id(e),
            name: if name.is_empty() {
                e.key_name.clone()
            } else {
                name
            },
            line,
            dirs,
            files,
        });
    }
    out
}

impl Guest {
    /// Why an item of the record stays: it is a part of this app. `programs` are
    /// what the item starts.
    pub fn claims(&self, t: &Target, programs: &[String]) -> Option<String> {
        let mine = |p: &str| {
            self.dirs.iter().any(|d| is_within(p, d))
                || self.files.iter().any(|f| normalize(f) == normalize(p))
        };
        let holds = |p: &str| {
            let all = self.dirs.iter().chain(&self.files);
            mine(p) || all.into_iter().any(|x| is_within(x, p))
        };
        let part = match t {
            Target::Folder { path } | Target::File { path } => holds(path),
            t => same_target(t, &self.line) || programs.iter().any(|p| mine(p)),
        };
        part.then(|| format!("Part of {}, which is installed", self.name))
    }
}

/// The programs that something on a record starts or points to.
pub(crate) fn programs_of(s: &Scan, t: &Target) -> Vec<String> {
    let command = |c: &str| match s.resolve(c) {
        CmdTarget::Path(p) => Some(p),
        _ => None,
    };
    let file = |p: &str| {
        let p = expand_env(p.trim().trim_matches('"'), &|n| s.view.env(n));
        (!p.is_empty()).then_some(p)
    };
    let key_is = |hive: Hive, view: RegView, key: &str| {
        let k = Target::RegKey {
            hive,
            view,
            key: key.into(),
        };
        same_target(t, &k)
    };
    let i = &s.inv;
    match t {
        Target::Service { name } => {
            let all = i.services.iter().flat_map(|r| &r.items);
            all.filter(|v| v.name.eq_ignore_ascii_case(name))
                .flat_map(|v| [command(&v.image_path), command(&v.service_dll)])
                .flatten()
                .collect()
        }
        Target::Task { path } => {
            let all = i.tasks.iter().flat_map(|r| &r.items);
            all.filter(|v| v.path.eq_ignore_ascii_case(path))
                .flat_map(|v| v.programs.iter().filter_map(|p| file(p)))
                .collect()
        }
        Target::Shortcut { path } => {
            let all = i.shortcuts.iter().flat_map(|r| &r.items);
            all.filter(|v| normalize(&v.path) == normalize(path))
                .filter_map(|v| file(&v.target))
                .collect()
        }
        Target::RegValue {
            hive, key, name, ..
        } => {
            let all = i.run.iter().flat_map(|r| &r.items);
            all.filter(|v| {
                v.hive == *hive
                    && normalize(&v.key) == normalize(key)
                    && v.name.eq_ignore_ascii_case(name)
            })
            .filter_map(|v| command(&v.command))
            .collect()
        }
        Target::RegKey { .. } => {
            let paths = i.app_paths.iter().flat_map(|r| &r.items);
            let opens = i.open_with.iter().flat_map(|r| &r.items);
            let types = i.file_types.iter().flat_map(|r| &r.items);
            let mut out: Vec<String> = paths
                .filter(|e| key_is(e.hive, e.view, &e.key))
                .filter_map(|e| file(&e.path))
                .collect();
            out.extend(
                opens
                    .filter(|e| key_is(e.hive, e.view, &e.key))
                    .flat_map(|e| &e.commands)
                    .chain(
                        types
                            .filter(|e| key_is(Hive::CurrentUser, RegView::Native64, &e.key))
                            .flat_map(|e| &e.commands),
                    )
                    .chain(
                        s.classes()
                            .iter()
                            .flat_map(|r| &r.items)
                            .filter(|e| key_is(e.hive, e.view, &e.key))
                            .flat_map(|e| &e.commands),
                    )
                    .filter_map(|c| command(c)),
            );
            out
        }
        _ => Vec::new(),
    }
}

/// Why something on a record is nobody's own, by its name. The folder an app's
/// entry names is the app's, whatever it is called.
pub(crate) fn shared_by_name(s: &Scan, i: &RecordItem) -> Option<String> {
    let name = match &i.target {
        Target::Folder { path } => {
            let direct = parent(path)
                .is_some_and(|p| roots(s).iter().any(|r| normalize(r) == normalize(&p)));
            let own = i
                .evidence
                .iter()
                .any(|e| e.kind == EvidenceKind::InstallFolder);
            if !direct || own {
                return None;
            }
            file_name(path)
        }
        Target::RegKey { key, .. } if is_settings(key) => file_name(key),
        t => return protect::shared_link(t),
    };
    left_alone_by_name(name)
        .or_else(|| is_system_dir(name).then(|| "Windows or other apps may use it".to_string()))
}

/// Start menu folders that the app's shortcuts were in and that are empty now.
pub(crate) fn empty_menu_folders(s: &Scan, rec: &AppRecord) -> Vec<(String, FolderFacts)> {
    let menus: Vec<String> = menu_roots(s).iter().map(|r| normalize(r)).collect();
    let mut out: Vec<(String, FolderFacts)> = Vec::new();
    for i in &rec.items {
        let Target::Shortcut { path } = &i.target else {
            continue;
        };
        let Some(dir) = parent(path) else { continue };
        if !parent(&dir).is_some_and(|p| menus.contains(&normalize(&p)))
            || out.iter().any(|(p, _)| normalize(p) == normalize(&dir))
            || protect::is_windows_menu_folder(file_name(&dir))
            || is_system_dir(file_name(&dir))
            || !holds_no_files(s, &dir, 3)
        {
            continue;
        }
        if let Some(c) = s.view.folder_facts(&dir) {
            out.push((dir, c));
        }
    }
    out
}

fn claim_on(others: &crate::unclaimed::Alive, i: &RecordItem) -> Option<Claim> {
    let claim = match &i.target {
        // Windows gives each Store app a data folder that is only its own.
        Target::Folder { path }
            if parent(path).is_some_and(|p| file_name(&p).eq_ignore_ascii_case("packages")) =>
        {
            None
        }
        // The app's entry says that this folder is its own: a name alone doesn't hold it.
        Target::Folder { path } if elsewhere(others, i).is_none() => {
            others.claim(Some(path), file_name(path))
        }
        // Settings: software\vendor\app or software\app.
        Target::RegKey { key, .. } if is_settings(key) => others.claim(None, file_name(key)),
        // These point to exactly one program, which is the app's.
        _ => None,
    };
    // A folder with a very short name can't be told apart; the app's own entry
    // named the install folder, so that one is fine.
    claim.filter(|c| !matches!(c, Claim::Short) || !short_name(i))
}

/// What else has a name like that of the folder the app was installed in, when all of it
/// is known to be somewhere else.
fn elsewhere(others: &crate::unclaimed::Alive, i: &RecordItem) -> Option<Evidence> {
    let own = |e: &Evidence| e.kind == EvidenceKind::InstallFolder;
    match &i.target {
        Target::Folder { path } if i.evidence.iter().any(own) => {
            others.named_elsewhere(path, file_name(path))
        }
        _ => None,
    }
}

/// Who else uses something on a record, by name.
pub(crate) fn users_of(others: &crate::unclaimed::Alive, i: &RecordItem) -> Vec<String> {
    match claim_on(others, i) {
        Some(Claim::App(a)) => vec![a],
        Some(Claim::Maker(a)) => vec![format!("{a}, which has the same maker")],
        Some(Claim::Thing(what)) => vec![what],
        Some(Claim::Short) => vec!["another app".into()],
        // Said in full, because the user can settle it.
        Some(Claim::Download(file)) => vec![format!(
            "{file} in Downloads. If that is only its setup file, delete it and look again"
        )],
        None => vec![],
    }
}

/// Why something on a record stays because of who else uses it.
pub(crate) fn why_used(others: &crate::unclaimed::Alive, i: &RecordItem) -> Option<String> {
    // The name of the maker alone doesn't show that the other app uses it.
    let how = match claim_on(others, i)? {
        Claim::Maker(_) => "May be used by",
        _ => "Used by",
    };
    Some(format!("{how} {}", users_of(others, i).join(", ")))
}

/// Something with a similar name, when nobody uses this by name. Only for things that
/// are told apart by their names.
pub(crate) fn similar_to(others: &crate::unclaimed::Alive, i: &RecordItem) -> Option<Evidence> {
    let name = match &i.target {
        Target::Folder { path } => file_name(path),
        Target::RegKey { key, .. } if is_settings(key) => file_name(key),
        _ => return None,
    };
    elsewhere(others, i).or_else(|| others.similar(&[name]))
}

/// Whether something was found by its name alone, which only begins with that of the app
/// or of one of its programs: "Orbit Networks" after Orbit was uninstalled.
pub fn only_begins_like(rec: &AppRecord, i: &RecordItem) -> bool {
    let name = match &i.target {
        Target::Folder { path } => file_name(path),
        Target::RegKey { key, .. } => file_name(key),
        _ => return false,
    };
    let by_name = |e: &Evidence| e.kind == EvidenceKind::NamedAfterApp;
    if i.evidence.is_empty() || !i.evidence.iter().all(by_name) {
        return false;
    }
    let me = Name::of(name);
    let own: Vec<Name> = names_of(rec).iter().map(|n| Name::of(n)).collect();
    own.iter().any(|n| me.says_more_than(n))
        && !own
            .iter()
            .any(|n| !me.says_more_than(n) && n.likeness(&me) != Likeness::Different)
}

fn short_name(i: &RecordItem) -> bool {
    matches!(&i.target, Target::Folder { path } if key(file_name(path)).len() < 3)
        && i.evidence
            .iter()
            .any(|e| e.kind == EvidenceKind::InstallFolder)
}

/// The empty folder that an app's own folder was in, such as `Pinecone` for
/// `Pinecone\Reel`: directly in Program Files or AppData, with the name of the
/// app or its maker, and used by nobody else.
pub(crate) fn empty_parents(
    s: &Scan,
    rec: &AppRecord,
    others: &crate::unclaimed::Alive,
) -> Vec<(String, FolderFacts)> {
    let mut names = vec![
        clean_app_name(&rec.app.name),
        clean_publisher(&rec.app.publisher),
    ];
    names.retain(|n| key(n).len() >= 3);
    let roots: Vec<String> = roots(s).iter().map(|r| normalize(r)).collect();
    let mut out: Vec<(String, FolderFacts)> = Vec::new();
    for up in crate::review::folders(rec).iter().filter_map(|f| parent(f)) {
        let name = file_name(&up);
        let target = Target::Folder { path: up.clone() };
        if !parent(&up).is_some_and(|p| roots.contains(&normalize(&p)))
            || out.iter().any(|(p, _)| normalize(p) == normalize(&up))
            || rec.has(&target)
            || is_system_dir(name)
            || left_alone_by_name(name).is_some()
            || !named_after(name, &names)
            || protect::check(&target, &s.config.roots).is_some()
            || others.claim(Some(&up), name).is_some()
        {
            continue;
        }
        let no_folders = s.view.list_dirs(&up).is_ok_and(|d| d.is_empty());
        if let Some(c) = s.view.folder_facts(&up) {
            if no_folders && c.complete && c.files == 0 && c.cloud == 0 {
                out.push((up, c));
            }
        }
    }
    out
}

/// Whether a key is an app's own settings, directly in HKCU\Software or one
/// level deeper.
pub(crate) fn is_settings(k: &str) -> bool {
    let k = normalize(k);
    let parts: Vec<&str> = k.split('\\').collect();
    matches!(parts.as_slice(), ["software", top] | ["software", top, _] if *top != "classes" && *top != "microsoft")
}

fn named_evidence() -> Vec<Evidence> {
    vec![Evidence::new(
        EvidenceKind::NamedAfterApp,
        "Has the name of the app or one of its programs",
    )]
}

fn data_folders(s: &Scan, rec: &mut AppRecord, names: &[String], vendor: &str) {
    let add = |rec: &mut AppRecord, path: &str| {
        let target = Target::Folder { path: path.into() };
        let nested = rec.items.iter().any(
            |i| matches!(&i.target, Target::Folder { path: p } if is_within(path, p) && normalize(path) != normalize(p)),
        );
        if nested || protect::check(&target, &s.config.roots).is_some() {
            return;
        }
        rec.add(RecordItem {
            target,
            evidence: named_evidence(),
            used_by: vec![],
            contents: s.view.folder_facts(path),
        });
    };
    for root in roots(s) {
        for d in s.view.list_dirs(&root).unwrap_or_default() {
            if d.is_link || is_system_dir(&d.name) || left_alone_by_name(&d.name).is_some() {
                continue;
            }
            if named_after(&d.name, names) {
                add(rec, &d.path);
            } else if vendor.len() >= 3 && key(&d.name) == vendor {
                // The maker's folder: only the part with the app's name.
                for sub in s.view.list_dirs(&d.path).unwrap_or_default() {
                    if !sub.is_link && named_after(&sub.name, names) {
                        add(rec, &sub.path);
                    }
                }
            }
        }
    }
}

fn settings_keys(s: &Scan, rec: &mut AppRecord, names: &[String], vendor: &str) {
    let mut add = |path: String| {
        let target = Target::RegKey {
            hive: Hive::CurrentUser,
            view: RegView::Native64,
            key: path,
        };
        if protect::check(&target, &s.config.roots).is_none() {
            rec.add(RecordItem {
                target,
                evidence: named_evidence(),
                used_by: vec![],
                contents: None,
            });
        }
    };
    for k in s.view.user_software_keys().unwrap_or_default() {
        if is_system_dir(&k) || left_alone_by_name(&k).is_some() {
            continue;
        }
        if named_after(&k, names) {
            add(format!(r"Software\{k}"));
        } else if vendor.len() >= 3 && key(&k) == vendor {
            for sub in s.view.user_vendor_keys(&k) {
                if named_after(&sub, names) {
                    add(format!(r"Software\{k}\{sub}"));
                }
            }
        }
    }
}

fn store_data(s: &Scan, rec: &mut AppRecord) {
    let family = rec.app.id.strip_prefix("STORE:").map(str::to_string);
    let (Some(family), Some(local)) = (family, s.view.env("LOCALAPPDATA")) else {
        return;
    };
    let path = format!(r"{local}\Packages\{family}");
    rec.add(RecordItem {
        contents: s.view.folder_facts(&path),
        target: Target::Folder { path },
        evidence: vec![Evidence::new(
            EvidenceKind::NamedAfterApp,
            "Windows keeps the app's data in it",
        )],
        used_by: vec![],
    });
}

impl Inventory {
    fn unreadable(&self) -> Vec<String> {
        let mut out = Vec::new();
        fn note<T>(out: &mut Vec<String>, what: &str, r: &crate::Source<T>) {
            if let Err(e) = r {
                out.push(format!("{what}: {}", e.reason));
            }
        }
        note(&mut out, "Installed apps", &self.uninstall);
        note(&mut out, "Startup entries", &self.run);
        note(&mut out, "Services", &self.services);
        note(&mut out, "Shortcuts", &self.shortcuts);
        note(&mut out, "Scheduled tasks", &self.tasks);
        note(&mut out, "App Paths", &self.app_paths);
        out
    }

    /// Takes out what is on a record, so that an app's own entries don't count
    /// as someone else using its folder. The lines of other apps that its setup
    /// brought along stay.
    pub(crate) fn forget(&mut self, rec: &AppRecord, guests: &[Guest]) {
        let has = |t: Target| rec.has(&t);
        if let Ok(r) = &mut self.uninstall {
            r.items.retain(|e| {
                uninstall_target(e).is_none_or(|t| !rec.has(&t))
                    || guests.iter().any(|g| g.id == entry_id(e))
            });
        }
        if let Ok(r) = &mut self.run {
            r.items.retain(|v| {
                !has(Target::RegValue {
                    hive: v.hive,
                    view: v.view,
                    key: v.key.clone(),
                    name: v.name.clone(),
                })
            });
        }
        if let Ok(r) = &mut self.services {
            r.items.retain(|v| {
                !has(Target::Service {
                    name: v.name.clone(),
                })
            });
        }
        if let Ok(r) = &mut self.shortcuts {
            r.items.retain(|v| {
                !has(Target::Shortcut {
                    path: v.path.clone(),
                })
            });
        }
        if let Ok(r) = &mut self.tasks {
            r.items.retain(|v| {
                !has(Target::Task {
                    path: v.path.clone(),
                })
            });
        }
        if let Ok(r) = &mut self.app_paths {
            r.items.retain(|v| {
                !has(Target::RegKey {
                    hive: v.hive,
                    view: v.view,
                    key: v.key.clone(),
                })
            });
        }
    }
}
