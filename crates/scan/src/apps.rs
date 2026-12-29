//! The installed apps, and the record of what belongs to one of them.
//!
//! Unlike the scan for leftovers, which hides a folder at the slightest sign of
//! an owner, a record has to be sure that something *is* this app's. So names are
//! matched more strictly here, and everything another app also claims is marked.

use std::collections::HashSet;

use residue_core::app::*;
use residue_core::channel::Channel;
use residue_core::cmdline::CmdTarget;
use residue_core::names::clean_app_name;
use residue_core::paths::{is_judgeable, is_within, normalize, parent};
use residue_core::shown::shown;
use residue_core::system::*;
use residue_core::*;

use crate::launchers::{games, still_has, Game, Launcher};
use crate::unclaimed::key;
use crate::{gone, Inventory, Scan, ScanConfig, Whose};

mod empty;
mod programs;
mod record;
mod sharing;
mod traces;

pub(crate) use empty::{empty_menu_folders, empty_parents, Empty};
pub(crate) use programs::{programs_of, Started};
pub(crate) use record::{is_foreign, is_settings, Called};
pub use record::{is_named_after, look_again, record_app};
pub use sharing::only_begins_like;
pub(crate) use sharing::{
    guests, is_apps_key, only_recorded_here, shared_by_name, user_of, why_used, Guest,
};
pub(crate) use traces::{settings_behind, words as words_for_trace, Points, Traces};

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

pub(crate) fn way_of(s: &Scan, e: &UninstallEntry, msi: Option<&HashSet<String>>) -> UninstallWay {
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
        CmdTarget::Path(p) if gone(s.view, Whose::of(e.hive), command, &p) => UninstallWay::Missing,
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
                        name: shown(name),
                        publisher: shown(e.publisher.trim()),
                        version: shown(e.version.trim()),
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
                        name: shown(&p.name),
                        publisher: shown(&p.publisher),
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

/// The products that Windows Installer knows, or `None` when it doesn't say.
pub(crate) fn msi_codes(s: &Scan) -> Option<HashSet<String>> {
    let codes = s.view.msi_product_codes().ok()?;
    Some(codes.iter().map(|c| c.to_uppercase()).collect())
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
    let msi = msi_codes(s);
    let mut out = Others::default();
    for a in &list.apps {
        let it = &a.identity;
        if it.id.eq_ignore_ascii_case(&me.id) {
            continue;
        }
        // A line that outlived its app is not an installed app.
        let dir = a.install_dir.as_deref();
        let line = s.inv.uninstall.iter().flat_map(|r| &r.items);
        let mut line = line.filter(|e| entry_id(e) == it.id);
        if a.way == UninstallWay::Missing && line.any(|e| crate::proofs::is_dead(s, e, &msi)) {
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
        // A recording has only the outermost folder that a setup made. When the other one doesn't
        // say where it is, nobody can tell that it is another app and not the next version.
        let recorded = is_recorded(rec);
        let same_place = dir.map_or(recorded, |d| {
            folders.iter().any(|f| match recorded {
                true => is_within(f, d) || is_within(d, f),
                false => normalize(f) == normalize(d),
            })
        });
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

fn is_recorded(rec: &AppRecord) -> bool {
    rec.origin == RecordOrigin::InstallRecording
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
            name: shown(&g.name),
            publisher: shown(entry.map(|e| e.publisher.trim()).unwrap_or_default()),
            version: shown(&g.version),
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
            named: Default::default(),
            firewall: Default::default(),
            fonts: none(),
        }
    }
}

fn uninstall_target(e: &UninstallEntry) -> Option<Target> {
    Some(Target::RegKey {
        hive: e.hive?,
        view: e.view?,
        key: e.key.clone(),
    })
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
