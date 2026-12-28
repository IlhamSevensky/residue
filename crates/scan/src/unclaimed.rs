//! Weak findings ("Possible leftovers"): folders and keys that nothing on the machine
//! claims any more.
//!
//! The alive inventory is every path and name that installed apps, services,
//! tasks, shortcuts, startup entries and App Paths point to. A folder or key is
//! unclaimed only when none of them lives inside it and its name matches no app
//! or publisher. Matching is deliberately generous: a false claim only hides a
//! leftover, while a missed claim would offer a live app's data.

use std::collections::HashSet;

use residue_core::paths::{is_within, normalize};
use residue_core::*;

use crate::known::Place;
use crate::Scan;

mod alive;
mod folders;
mod still_used;

pub(crate) use alive::{alive, is_installer, key, program_names, Alive, Claim, Holder, Left, User};
pub(crate) use still_used::{doubt, still_used, GRACE};

use alive::may_be_in_use;
use folders::folders;

/// Folders Windows, the shell or common runtimes make in these places.
pub(crate) const SYSTEM_DIRS: &[&str] = &[
    "commonfiles",
    "common",
    "internetexplorer",
    "microsoft",
    "microsoftnet",
    "modifiablewindowsapps",
    "msbuild",
    "packagecache",
    "packages",
    "referenceassemblies",
    "temp",
    "tmp",
    "uninstallinformation",
    "windowsapps",
    "windowsdefender",
    "windowsdefenderadvancedthreatprotection",
    "windowsmail",
    "windowsmediaplayer",
    "windowsmultimediaplatform",
    "windowsnt",
    "windowsphotoviewer",
    "windowspowershell",
    "windowssidebar",
    "dotnet",
    "comms",
    "connecteddevicesplatform",
    "crashdumps",
    "d3dscache",
    "fontcache",
    "history",
    "inetcache",
    "peerdistrepub",
    "placeholdertilelogofolder",
    "programs",
    "publishers",
    "virtualstore",
    "ssh",
    "applicationdata",
    // Made by Windows itself, found on a clean Windows 11 runner.
    "softwaredistribution",
    "usoshared",
    "usoprivate",
    "hyperv",
    "iis",
    "packagemanagement",
    "identityservice",
    "htmlhelpworkshop",
    "windowsterminal",
    "wsl",
    // Residue's own data folders.
    "residue",
    "residuestaging",
    "desktop",
    "documents",
    "startmenu",
    "templates",
    "ntuser",
];

/// Not changed for this long counts as untouched.
const IDLE_DAYS: u32 = 365;

/// Changed within this many days is marked "recently changed".
const RECENT_DAYS: u32 = 30;

/// Folders and keys of runtimes and tools that many apps share (browser and
/// game engines, crash reporters, updaters, anti-cheat). Residue can't tell
/// which app still needs them, so they are shown as protected.
const SHARED_COMPONENTS: &[&str] = &[
    "appsflyer",
    "babl",
    "branchio",
    "cef",
    "chromium",
    "crashreportclient",
    "easyanticheat",
    "easyanticheateos",
    "fontconfig",
    "frostbite",
    "gegl",
    "gsettings",
    "gtk",
    "modio",
    "qtproject",
    "redengine",
    "sentry",
    "squirreltemp",
    "toastnotificationmanagercompat",
    "unity",
    "unrealengine",
    "winsparkle",
];

/// Folders and keys of Windows' own features that don't start with
/// "Microsoft" or "Windows".
const WINDOWS_PARTS: &[&str] = &["crossdevice", "edge"];

/// Why a folder or key is shown but never offered, by name.
pub(crate) fn left_alone_by_name(name: &str) -> Option<String> {
    // babl-0.1, gtk-3.0: the runtime's name without its version.
    let k = key(name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.' || c == '-'));
    if SHARED_COMPONENTS.contains(&k.as_str()) {
        Some("A shared component that many apps use".into())
    } else if WINDOWS_PARTS.contains(&k.as_str()) {
        Some("Part of Windows".into())
    } else {
        None
    }
}

/// Where to look for leftover folders, from the environment.
pub(crate) fn roots(s: &Scan) -> Vec<String> {
    places(s).into_iter().map(|(_, r)| r).collect()
}

fn places(s: &Scan) -> Vec<(Place, String)> {
    let env = |n: &str| s.view.env(n).filter(|v| !v.is_empty());
    let mut out: Vec<(Place, String)> = Vec::new();
    for (n, place) in [
        ("ProgramFiles", Place::ProgramFiles),
        ("ProgramFiles(x86)", Place::ProgramFiles),
        ("ProgramW6432", Place::ProgramFiles),
        ("ProgramData", Place::ProgramData),
        ("APPDATA", Place::Roaming),
        ("LOCALAPPDATA", Place::Local),
    ] {
        if let Some(v) = env(n) {
            out.push((place, v));
        }
    }
    if let Some(p) = env("USERPROFILE") {
        out.push((Place::LocalLow, format!(r"{p}\AppData\LocalLow")));
    }
    // Where apps installed for one user usually are. Many PCs don't have it.
    if let Some(l) = env("LOCALAPPDATA").map(|l| format!(r"{l}\Programs")) {
        if s.view.path_state(&l) != residue_core::system::PathState::Missing {
            out.push((Place::Programs, l));
        }
    }
    let mut seen = HashSet::new();
    out.retain(|(_, r)| seen.insert(normalize(r)));
    out
}

pub(crate) fn detect(s: &mut Scan, progress: &dyn Fn(f32, &str)) {
    let alive = alive(s);
    progress(0.62, "Checking folders…");
    folders(s, &alive, progress);
    progress(0.92, "Checking folders…");
    // Forget folders that are gone; keep the rest, also for uninstalled apps.
    let view = s.view;
    s.history
        .owners
        .retain(|o| view.path_state(&o.path) != residue_core::system::PathState::Missing);
    store_packages(s);
    user_keys(s, &alive);
    empty_start_menu_folders(s, &alive);
    steam_folders(s, &alive);
}

/// Folders in Steam's libraries that none of Steam's own records names, such as what
/// mods left in a game's folder. Only in a library whose every record can be read.
fn steam_folders(s: &mut Scan, alive: &Alive) {
    let mut items = 0;
    let mut errors = Vec::new();
    for lib in crate::launchers::steam_commons(s.view, &s.inv) {
        let (dirs, named) = match lib.games {
            Ok(named) => (s.view.list_dirs(&lib.common).unwrap_or_default(), named),
            Err(why) => {
                errors.push(format!("{}: {why}", lib.common));
                continue;
            }
        };
        items += dirs.len();
        // Steam itself is gone: its whole folder is listed.
        let listed = |f: &Finding| matches!(&f.target, Target::Folder { path } if is_within(&lib.common, path));
        if s.findings.iter().any(listed) {
            continue;
        }
        for d in dirs {
            let k = key(&d.name);
            // "Tidepool 2" next to an installed "Tidepool", whose folder Steam names.
            let elsewhere = alive.named_next_to(&d.path, &d.name);
            let used = elsewhere.is_none()
                && matches!(
                    alive.claim(Some(&d.path), &d.name),
                    Some(Claim::App(_) | Claim::Thing(_))
                );
            if d.is_link
                || used
                || is_system_dir(&d.name)
                || STEAM_KEEPS.iter().any(|n| k.starts_with(n))
                || named.iter().any(|n| n.eq_ignore_ascii_case(&d.name))
                || may_be_in_use(s, alive, &d.name)
            {
                continue;
            }
            let facts = s.facts(&d.path);
            let mut evidence = vec![Evidence::new(
                EvidenceKind::Unclaimed,
                "Steam has no installed game with this folder",
            )];
            evidence.extend(age(idle_days(s, facts.as_ref(), &d.path)));
            evidence.extend(elsewhere.or_else(|| alive.similar(&[&d.name])));
            let mut f = Finding::new(
                Target::Folder {
                    path: d.path.clone(),
                },
                d.name.clone(),
                EvidenceClass::Strong,
                60,
                evidence,
                "Left in Steam's library by a game that Steam no longer has installed. It may contain mods or saved games you added.".into(),
            );
            set_contents(&mut f, facts);
            s.add_with(f, left_alone_by_name(&d.name));
        }
    }
    s.coverage.push(Coverage {
        source: "steam_libraries".into(),
        status: if errors.is_empty() {
            CoverageStatus::Read
        } else {
            CoverageStatus::Partial
        },
        items,
        reason: (!errors.is_empty()).then(|| errors.join("; ")),
    });
}

/// Steam's own folders among the games.
const STEAM_KEEPS: &[&str] = &["steam", "proton"];

/// Whether a folder holds no files at any depth (up to a few levels).
pub(crate) fn holds_no_files(s: &Scan, dir: &str, depth: u8) -> bool {
    if !s.view.list_files(dir).is_empty() {
        return false;
    }
    match s.view.list_dirs(dir) {
        Ok(subs) => {
            depth > 0
                && subs
                    .iter()
                    .all(|d| !d.is_link && holds_no_files(s, &d.path, depth - 1))
        }
        Err(_) => false,
    }
}

/// The Start menu's folders for shortcuts: the user's and everyone's.
pub(crate) fn menu_roots(s: &Scan) -> Vec<String> {
    ["APPDATA", "ProgramData"]
        .iter()
        .filter_map(|v| s.view.env(v))
        .map(|base| format!(r"{base}\Microsoft\Windows\Start Menu\Programs"))
        .collect()
}

/// Folders in the Start menu that hold no shortcuts or files at all, such as
/// the one an app's shortcuts were in after they were removed. Whose it was is
/// not known here, so none starts selected.
fn empty_start_menu_folders(s: &mut Scan, alive: &Alive) {
    let roots = menu_roots(s);
    let mut items = 0;
    for root in roots {
        let Ok(dirs) = s.view.list_dirs(&root) else {
            continue;
        };
        items += dirs.len();
        for d in dirs {
            // One with the name of an app that is still installed may be filled again.
            let used = alive.claim(Some(&d.path), &d.name);
            if d.is_link
                || residue_core::protect::is_windows_menu_folder(&d.name)
                || is_system_dir(&d.name)
                || used.is_some_and(|c| !matches!(c, Claim::Download(_)))
                || may_be_in_use(s, alive, &d.name)
            {
                continue;
            }
            if !holds_no_files(s, &d.path, 3) {
                continue;
            }
            let mut evidence = vec![Evidence::new(
                EvidenceKind::EmptyFolder,
                "It holds no shortcuts or files",
            )];
            evidence.extend(alive.similar(&[&d.name]));
            let mut f = Finding::new(
                Target::Folder {
                    path: d.path.clone(),
                },
                d.name.clone(),
                EvidenceClass::Strong,
                80,
                evidence,
                "Empty Start menu folder.".into(),
            );
            // A removal checks that it is still the same, like any other folder.
            set_contents(&mut f, s.facts(&d.path));
            s.add_with(f, None);
        }
    }
    s.coverage.push(Coverage::read("start_menu_folders", items));
}

/// Folders of Windows and common runtimes, which are never an app's own.
pub(crate) fn is_system_dir(name: &str) -> bool {
    let k = key(name);
    SYSTEM_DIRS.contains(&k.as_str())
        || k.starts_with("microsoft")
        || k.starts_with("windows")
        // Software identification tags (regid.YYYY-MM.domain), kept by installers.
        || k.starts_with("regid")
}

/// Days since anything in a folder changed: at any depth when it can be read,
/// otherwise what is directly in it.
fn idle_days(s: &Scan, facts: Option<&FolderFacts>, path: &str) -> Option<u32> {
    facts
        .and_then(|f| f.changed_at.as_deref())
        .and_then(|t| residue_core::time::days_since(t, std::time::SystemTime::now()))
        .or_else(|| s.view.idle_days(path))
}

fn is_recent(days: Option<u32>) -> bool {
    days.is_some_and(|d| d < RECENT_DAYS)
}

/// How long ago something in a folder changed, when that says something.
fn age(days: Option<u32>) -> Option<Evidence> {
    let days = days?;
    let (kind, detail) = match days {
        0 => (
            EvidenceKind::RecentlyChanged,
            "Something in it changed today".into(),
        ),
        1 => (
            EvidenceKind::RecentlyChanged,
            "Something in it changed yesterday".into(),
        ),
        n if n < RECENT_DAYS => (
            EvidenceKind::RecentlyChanged,
            format!("Something in it changed {n} days ago"),
        ),
        n if n >= IDLE_DAYS => (EvidenceKind::Untouched, format!("Not changed in {n} days")),
        _ => return None,
    };
    Some(Evidence::new(kind, detail))
}

pub(crate) fn set_contents(f: &mut Finding, facts: Option<FolderFacts>) {
    f.size_bytes = facts.as_ref().filter(|c| c.complete).map(|c| c.bytes);
    f.contents = facts;
}

/// Whether a folder is under the user's AppData (Roaming, Local or LocalLow).
pub(crate) fn in_appdata(s: &Scan, path: &str) -> bool {
    let mut roots: Vec<String> = ["APPDATA", "LOCALAPPDATA"]
        .iter()
        .filter_map(|n| s.view.env(n))
        .collect();
    if let Some(u) = s.view.env("USERPROFILE") {
        roots.push(format!(r"{u}\AppData"));
    }
    roots.iter().any(|r| is_within(path, r))
}

/// Folders under %LOCALAPPDATA%\Packages for Store apps no longer installed.
fn store_packages(s: &mut Scan) {
    let Some(local) = s.view.env("LOCALAPPDATA") else {
        return;
    };
    let families = match s.view.store_families() {
        Ok(f) => f
            .into_iter()
            .map(|f| f.to_lowercase())
            .collect::<HashSet<_>>(),
        Err(e) => {
            s.coverage
                .push(Coverage::skipped("store_app_data", e.reason));
            return;
        }
    };
    let root = format!(r"{local}\Packages");
    let dirs = match s.view.list_dirs(&root) {
        Ok(d) => d,
        Err(e) => {
            s.coverage
                .push(Coverage::skipped("store_app_data", e.reason));
            return;
        }
    };
    s.coverage
        .push(Coverage::read("store_app_data", dirs.len()));
    for d in dirs {
        // Family names look like Publisher.App_hash; anything else is not a package.
        if d.is_link || !d.name.contains('_') || families.contains(&d.name.to_lowercase()) {
            continue;
        }
        let inside = format!(r"Packages\{}", d.name);
        let app = match s.config.known.owner(Place::Local, &inside) {
            Some(known) => known.name.clone(),
            None => d.name.split('_').next().unwrap_or(&d.name).to_string(),
        };
        let mut f = Finding::new(
            Target::Folder { path: d.path.clone() },
            app,
            EvidenceClass::Weak,
            50,
            vec![Evidence::new(EvidenceKind::PackageNotInstalled, "The Store app is no longer installed for you")],
            "Data from a Store app that is no longer installed. Removing it resets the app if you reinstall it.".into(),
        );
        set_contents(&mut f, s.facts(&d.path));
        // windows_ie_ac_001 and the like: Windows' own app containers.
        let why = d
            .name
            .to_lowercase()
            .starts_with("windows")
            .then(|| "Part of Windows".to_string());
        s.add_with(f, why);
    }
}

/// Keys directly under HKCU\Software that no app or publisher name claims.
fn user_keys(s: &mut Scan, alive: &Alive) {
    let keys = match s.view.user_software_keys() {
        Ok(k) => k,
        Err(e) => {
            s.coverage
                .push(Coverage::skipped("user_vendor_keys", e.reason));
            return;
        }
    };
    s.coverage
        .push(Coverage::read("user_vendor_keys", keys.len()));
    for k in keys {
        let target = Target::RegKey {
            hive: Hive::CurrentUser,
            view: RegView::Native64,
            key: format!(r"Software\{k}"),
        };
        // Windows' own keys (Classes, Policies...) are not shown at all.
        if alive.claims(None, &k)
            || may_be_in_use(s, alive, &k)
            || key(&k).starts_with("microsoft")
            || residue_core::protect::check(&target, &s.config.roots).is_some()
        {
            continue;
        }
        let mut evidence = vec![Evidence::new(
            EvidenceKind::Unclaimed,
            "No installed app or publisher has this name",
        )];
        evidence.extend(alive.similar(&[&k]));
        let f = Finding::new(
            target,
            k.clone(),
            EvidenceClass::Weak,
            25,
            evidence,
            "Settings for a program that no longer seems to be installed.".into(),
        );
        let why = left_alone_by_name(&k);
        s.add_with(f, why);
    }
}
