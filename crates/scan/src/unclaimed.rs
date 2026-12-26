//! Weak findings ("Possible leftovers"): folders and keys that nothing on the machine
//! claims any more.
//!
//! The alive inventory is every path and name that installed apps, services,
//! tasks, shortcuts, startup entries and App Paths point to. A folder or key is
//! unclaimed only when none of them lives inside it and its name matches no app
//! or publisher. Matching is deliberately generous: a false claim only hides a
//! leftover, while a missed claim would offer a live app's data.

use std::collections::{HashMap, HashSet};

use residue_core::cmdline::CmdTarget;
use residue_core::names::{
    clean_app_name, clean_publisher, name_from_entry, name_from_path, Likeness, Name,
};
use residue_core::paths::{expand_env, is_within, normalize, parent};
use residue_core::system::ShortcutPlace;
use residue_core::*;

use crate::known::{self, KnownApp, Place, Signs};
use crate::Scan;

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

/// Data and cache folders named after something other than the program that
/// uses them, with their owners. Claimed while an owner is on PATH or
/// installed (by name), or an environment variable is named after the folder
/// (ANDROID_HOME, NUGET_PACKAGES).
const TOOL_DATA: &[(&str, &[&str])] = &[
    (
        "android",
        &["adb", "sdkmanager", "emulator", "androidstudio"],
    ),
    (
        "azurefunctionstools",
        &["func", "azurefunctionscoretools", "visualstudio"],
    ),
    ("unrealenginelauncher", &["epicgameslauncher"]),
    ("chocolateyhttpcache", &["choco"]),
    ("shimgen", &["choco"]),
    ("nuget", &["nuget", "dotnet"]),
    ("pipx", &["pipx"]),
];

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

pub(crate) fn key(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

#[derive(Default)]
pub(crate) struct Alive {
    /// Normalized folders that hold something alive, and whose they are.
    paths: Vec<(String, Holder)>,
    /// Normalized app, publisher and program names, and whose they are.
    names: Vec<(Name, Holder)>,
    /// Names of settings keys that a recorded app made: only the very same name.
    recorded: Vec<(String, String)>,
    /// Names of the apps installed now, for owner history.
    apps: HashSet<String>,
    /// Names that claim only a folder or key of exactly that name: programs
    /// found on PATH and the tools in [`TOOL_DATA`].
    exact: HashMap<String, Holder>,
    /// Programs in Downloads that were started before: name and file name.
    downloads: Vec<(Name, String)>,
    /// Programs that were started before and are gone now: name and full path.
    ran: Vec<(String, String)>,
}

/// Who a name or a folder in the inventory comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Holder {
    /// An installed app, by name.
    App(String),
    /// An installed app whose maker has the name: it says that the maker is still
    /// here, not that this app uses the thing.
    Maker(String),
    /// Something else, in words that fit after "Used by".
    Thing(String),
}

/// Why a folder counts as in use.
pub(crate) enum Claim {
    /// An installed app uses it: remembered in the owner history.
    App(String),
    /// It has the name of the maker of this installed app.
    Maker(String),
    /// Something else on this PC uses it or has its name, in words that fit after
    /// "Used by".
    Thing(String),
    /// Only a program in Downloads has this name. That can be the app's setup
    /// file or an app that is kept there. Its file name.
    Download(String),
    /// Its name is too short to tell whose it is.
    Short,
}

impl Alive {
    pub(crate) fn app(&mut self, name: &str) {
        self.apps.insert(name.to_string());
    }
    pub(crate) fn recorded(&mut self, name: &str, app: &str) {
        self.recorded.push((key(name), app.to_string()));
    }
    pub(crate) fn path(&mut self, p: &str, by: &Holder) {
        let p = normalize(p.trim().trim_matches('"'));
        if p.len() > 3 {
            self.paths.push((p, by.clone()));
        }
    }
    fn file(&mut self, p: &str, by: &Holder) {
        if let Some(dir) = parent(p.trim().trim_matches('"')) {
            self.path(&dir, by);
        }
    }
    fn name(&mut self, n: &str, by: &Holder) {
        let n = Name::of(n);
        if n.key().len() >= 3 {
            self.names.push((n, by.clone()));
        }
    }
    /// The name of a program of an installed app. "zephyrnote.exe" of "Zephyrnote" says
    /// less than the app's own name does.
    fn program(&mut self, n: &str, by: &Holder) {
        let k = key(n);
        if !self.names.iter().any(|(n, b)| n.key() == k && b == by) {
            self.name(n, by);
        }
    }

    /// Whether a folder or key called `name` (at `path`, for folders) is in use,
    /// and by which installed app when that is known.
    pub(crate) fn claim(&self, path: Option<&str>, name: &str) -> Option<Claim> {
        // An installed app is the best answer, then what was found first.
        let mut other: Option<Claim> = None;
        let mut note = |by: &Holder| match by {
            Holder::App(app) => Some(Claim::App(app.clone())),
            Holder::Maker(app) => {
                other.get_or_insert(Claim::Maker(app.clone()));
                None
            }
            Holder::Thing(what) => {
                other.get_or_insert(Claim::Thing(what.clone()));
                None
            }
        };
        if let Some(p) = path {
            let p = normalize(p);
            for (_, by) in self.paths.iter().filter(|(a, _)| is_within(a, &p)) {
                if let Some(app) = note(by) {
                    return Some(app);
                }
            }
        }
        let k = key(name);
        if let Some((_, app)) = self.recorded.iter().find(|(n, _)| *n == k) {
            return Some(Claim::App(app.clone()));
        }
        if k.len() < 3 {
            return Some(Claim::Short);
        }
        let me = Name::of(name);
        let named = self.names.iter().filter(|(n, _)| holds(n, &me));
        for by in self
            .exact
            .get(&k)
            .into_iter()
            .chain(named.map(|(_, by)| by))
        {
            if let Some(app) = note(by) {
                return Some(app);
            }
        }
        if other.is_some() {
            return other;
        }
        let mut downloads = self.downloads.iter();
        downloads
            .find(|(n, _)| holds(n, &me))
            .map(|(_, file)| Claim::Download(file.clone()))
    }

    /// Something whose name begins with the same letters as one of these, but not with
    /// the same words. That holds nothing, and is worth telling.
    pub(crate) fn similar(&self, names: &[&str]) -> Option<Evidence> {
        let names: Vec<Name> = names.iter().map(|n| Name::of(n)).collect();
        let close = |n: &Name| {
            let near = |m: &Name| n.key().len().min(m.key().len()) >= 4;
            names
                .iter()
                .any(|m| near(m) && n.likeness(m) == Likeness::Letters)
        };
        let found = self.names.iter().filter(|(n, _)| close(n));
        let mut thing = None;
        for (_, by) in found {
            match by {
                Holder::App(a) | Holder::Maker(a) => {
                    return Some(similar_name(&format!("{a} is installed")))
                }
                Holder::Thing(what) => {
                    thing.get_or_insert_with(|| similar_name(&format!("There is {what}")));
                }
            }
        }
        thing.or_else(|| {
            let mut downloads = self.downloads.iter();
            downloads
                .find(|(n, _)| close(n))
                .map(|(_, file)| similar_name(&format!("{file} is in Downloads")))
        })
    }

    /// Whether the name begins with that of something alive, in the middle of a word:
    /// "Zephyrdata" next to "Zephyr". It can be a folder of that app as well as another
    /// app's, "Zephyrnote", and the name alone doesn't tell.
    fn glued(&self, name: &str) -> bool {
        let me = Name::of(name);
        self.names.iter().any(|(n, _)| {
            let len = n.key().len();
            len >= 4 && len < me.key().len() && n.likeness(&me) == Likeness::Letters
        })
    }

    /// Whether an installed app holds this folder only because the folder's name begins
    /// with the app's, such as "Orbit Networks" for "Orbit".
    fn by_longer_name(&self, path: &str, name: &str) -> bool {
        let is_app = |by: &Holder| matches!(by, Holder::App(_));
        let (path, k, me) = (normalize(path), key(name), Name::of(name));
        let mut inside = self.paths.iter();
        let mut named = self.names.iter();
        !(inside.any(|(a, by)| is_app(by) && is_within(a, &path))
            || self.recorded.iter().any(|(n, _)| *n == k)
            || named.any(|(n, by)| is_app(by) && holds(n, &me) && !me.says_more_than(n)))
    }

    /// For the folder that an app's own entry says it was installed in: what else has
    /// such a name, when all of it is known to be somewhere else. Then the name alone
    /// doesn't hold the folder.
    pub(crate) fn named_elsewhere(&self, path: &str, name: &str) -> Option<Evidence> {
        let path = normalize(path);
        let near = |a: &str| is_within(a, &path) || is_within(&path, a);
        let (k, me) = (key(name), Name::of(name));
        if k.len() < 3
            || self.exact.contains_key(&k)
            || self.recorded.iter().any(|(n, _)| *n == k)
            || self.paths.iter().any(|(a, _)| near(a))
        {
            return None;
        }
        // An app's maker is where the app is.
        let who = |by: &Holder| match by {
            Holder::Maker(app) => Holder::App(app.clone()),
            by => by.clone(),
        };
        let has_place = |by: &Holder| self.paths.iter().any(|(_, b)| who(b) == who(by));
        let named = self.names.iter().filter(|(n, _)| holds(n, &me));
        let all: Vec<&Holder> = named.map(|(_, by)| by).collect();
        let first = all.first().filter(|_| all.iter().all(|by| has_place(by)))?;
        Some(similar_name(&match first {
            Holder::App(a) | Holder::Maker(a) => format!("{a} is installed"),
            Holder::Thing(what) => format!("There is {what}"),
        }))
    }

    /// Whether this folder is itself an app's own. A program that lies loose in the
    /// folder above it, such as AppData\Local, says nothing about this one.
    fn is_own(&self, path: &str) -> bool {
        let path = normalize(path);
        self.paths.iter().any(|(a, _)| *a == path)
    }

    /// A program that Windows remembers starting and that no longer exists, from this
    /// folder or with its name.
    fn ran_before(&self, path: &str, name: &str) -> Option<&str> {
        let k = key(name);
        let mut all = self.ran.iter();
        all.find(|(n, p)| is_within(p, path) || (k.len() >= 4 && *n == k))
            .map(|(_, p)| p.as_str())
    }

    fn claims(&self, path: Option<&str>, name: &str) -> bool {
        self.claim(path, name).is_some()
    }
}

/// Whether two names can be the same app's: the same, or one begins with all the words of
/// the other.
fn alike(a: &Name, b: &Name) -> bool {
    match a.likeness(b) {
        Likeness::Same => true,
        Likeness::Words => a.key().len().min(b.key().len()) >= 4,
        Likeness::Letters | Likeness::Different => false,
    }
}

/// Whether something called `n` can be what uses `me`. A program's name is often written
/// in one piece, so "zephyrnotesync" may well belong with "Zephyrnote".
fn holds(n: &Name, me: &Name) -> bool {
    let (long, short) = (n.key().len(), me.key().len());
    alike(n, me)
        || (n.is_plain() && short >= 4 && long > short && n.likeness(me) == Likeness::Letters)
}

fn similar_name(what: &str) -> Evidence {
    Evidence::new(
        EvidenceKind::SimilarName,
        format!("{what}, which has a similar name"),
    )
}

/// Whether something that nothing claims may still be a part of an app that is here, by
/// its name. A name that a removed app had is that app's.
fn may_be_in_use(s: &Scan, alive: &Alive, name: &str) -> bool {
    let k = key(name);
    let mut before = s.config.history.owners.iter();
    alive.glued(name) && !before.any(|o| !alive.apps.contains(&o.app) && key(&o.app) == k)
}

/// Whether a file is in a folder called Downloads.
fn in_downloads(program: &str) -> bool {
    parent(program).is_some_and(|d| normalize(&d).split('\\').any(|p| p == "downloads"))
}

/// Whether a program that Windows remembers starting is itself an installer or
/// updater, which says nothing about the app still being used.
fn is_installer(program: &str) -> bool {
    let stem = name_from_path(program).to_lowercase();
    let file = residue_core::paths::file_name(program).to_lowercase();
    residue_core::names::is_generic_name(file.trim_end_matches(".exe"))
        || ["setup", "install", "update"]
            .iter()
            .any(|w| stem.contains(w) || file.contains(w))
}

/// Program names (exe files) in an installed app's folder and the folders
/// directly inside it: apps often name their data folder after their program
/// rather than their title.
pub(crate) fn program_names(s: &Scan, dir: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut take = |d: &str| {
        for f in s.view.list_files(d) {
            if let Some(stem) = f.strip_suffix(".exe").or_else(|| f.strip_suffix(".EXE")) {
                if !residue_core::names::is_generic_name(stem) {
                    out.push(stem.to_string());
                }
            }
        }
    };
    take(dir);
    if let Ok(subs) = s.view.list_dirs(dir) {
        for d in subs.iter().filter(|d| !d.is_link) {
            take(&d.path);
        }
    }
    out
}

pub(crate) fn alive(s: &Scan) -> Alive {
    let mut a = Alive::default();
    let file_of = |a: &mut Alive, cmd: &str, by: &Holder| {
        if let CmdTarget::Path(p) = s.resolve(cmd) {
            a.file(&p, by);
        }
    };
    // Installed apps entries that are themselves leftovers (uninstaller and
    // folder gone) don't make anything alive: their settings and folders are
    // found in the same scan.
    let dead: HashSet<String> = s
        .findings
        .iter()
        .filter_map(|f| match &f.target {
            Target::RegKey { key, .. } if key.to_lowercase().contains(r"\uninstall\") => {
                Some(key.to_lowercase())
            }
            _ => None,
        })
        .collect();
    if let Ok(r) = &s.inv.uninstall {
        for e in r
            .items
            .iter()
            .filter(|e| !dead.contains(&e.key.to_lowercase()))
        {
            let app = clean_app_name(&e.display_name);
            let shown = if app.is_empty() { &e.key_name } else { &app };
            let owner = if app.is_empty() || e.is_update {
                Holder::Thing(shown.clone())
            } else {
                a.apps.insert(app.clone());
                Holder::App(app.clone())
            };
            a.name(&app, &owner);
            // A publisher name says the vendor is still here, not which app.
            let maker = Holder::Maker(shown.clone());
            a.name(&clean_publisher(&e.publisher), &maker);
            a.path(&e.install_location, &owner);
            file_of(&mut a, &e.uninstall_string, &owner);
            file_of(&mut a, &e.quiet_uninstall_string, &owner);
        }
    }
    let thing = |what: &str, name: &str| Holder::Thing(format!("the {what} {name}"));
    if let Ok(r) = &s.inv.run {
        for v in &r.items {
            let by = thing("startup entry", &v.name);
            a.name(&v.name, &by);
            file_of(&mut a, &v.command, &by);
        }
    }
    if let Ok(r) = &s.inv.services {
        for v in &r.items {
            let shown = Some(v.display_name.trim()).filter(|n| !n.is_empty());
            let by = thing("service", shown.unwrap_or(&v.name));
            a.name(&clean_app_name(&v.display_name), &by);
            file_of(&mut a, &v.image_path, &by);
            file_of(&mut a, &v.service_dll, &by);
        }
    }
    if let Ok(r) = &s.inv.shortcuts {
        for v in &r.items {
            let name = name_from_path(&v.path);
            let by = thing("shortcut", &name);
            a.name(&clean_app_name(&name), &by);
            if v.place != ShortcutPlace::Desktop {
                // Start menu folders are often named after the vendor.
                if let Some(dir) = parent(&v.path) {
                    a.name(&name_from_path(&dir), &by);
                }
            }
            let t = expand_env(&v.target, &|n| s.view.env(n));
            if !t.is_empty() {
                a.file(&t, &by);
            }
        }
    }
    if let Ok(r) = &s.inv.tasks {
        for t in &r.items {
            let name = t.path.rsplit('\\').next().unwrap_or("");
            let by = thing("scheduled task", name);
            a.name(&clean_app_name(name), &by);
            for p in &t.programs {
                file_of(&mut a, &format!("\"{}\"", p.trim().trim_matches('"')), &by);
            }
        }
    }
    if let Ok(r) = &s.inv.app_paths {
        for e in &r.items {
            let by = Holder::Thing(e.exe_name.clone());
            a.name(&name_from_entry(&e.exe_name, &e.path), &by);
            a.file(&expand_env(&e.path, &|n| s.view.env(n)), &by);
        }
    }
    // Folders that environment variables point to (PATH, ANDROID_HOME,
    // PIPX_HOME...) are in use while they exist.
    let windows_dir = s.view.env("SystemRoot");
    let mut on_path: HashMap<String, Holder> = HashMap::new();
    for (name, value) in s.view.env_vars() {
        let by = thing("environment variable", &name);
        for part in value.split(';').map(str::trim).filter(|p| p.len() > 3) {
            if !residue_core::paths::is_drive_absolute(part)
                || s.view.path_state(part) != residue_core::system::PathState::Exists
            {
                continue;
            }
            a.path(part, &by);
            // Programs on PATH, outside Windows' own folder, by exact name.
            let in_windows = windows_dir.as_deref().is_some_and(|w| is_within(part, w));
            if name.eq_ignore_ascii_case("path") && !in_windows {
                for f in s.view.list_files(part) {
                    let lower = f.to_lowercase();
                    if let Some(stem) = lower
                        .strip_suffix(".exe")
                        .or_else(|| lower.strip_suffix(".cmd"))
                    {
                        let found = || Holder::Thing(format!("{f}, a command on this PC"));
                        on_path.entry(key(stem)).or_insert_with(found);
                    }
                }
            }
        }
    }
    let long = on_path.iter().filter(|(k, _)| k.len() >= 3);
    a.exact.extend(long.map(|(k, by)| (k.clone(), by.clone())));
    for g in crate::launchers::games(s.view, &s.inv) {
        if s.without.is_some_and(|r| r.app.id == g.id()) {
            continue;
        }
        let (game, dir) = (clean_app_name(&g.name), g.dir);
        a.apps.insert(game.clone());
        let by = Holder::App(game.clone());
        a.name(&game, &by);
        a.name(&name_from_path(&dir), &by);
        a.path(&dir, &by);
    }
    package_managers(s, &mut a);
    crate::recorded::claim(s, &mut a);
    // A package whose programs are in an ordinary folder keeps that folder in use,
    // unless it is a part of the app that is looked past. Without that folder there
    // is no app any more, though Windows still lists the package.
    for p in s.view.store_packages().unwrap_or_default() {
        let there = |d: &&str| !s.past(d) && !crate::surely_missing(s.view, d);
        if let Some(dir) = p.external.as_deref().filter(there) {
            let app = clean_app_name(&p.name);
            let by = Holder::App(app.clone());
            a.path(dir, &by);
            a.name(&app, &by);
        }
    }
    // Programs running now, and programs this user started before that are still
    // there: the only trace of a portable app.
    let running = s.view.running_programs();
    let remembered = s.view.remembered_programs();
    // Windows' own programs, and those of an app that is looked past.
    let windows = |p: &str| s.in_windows_dir(p) || s.past(p);
    for p in running.iter().flatten().filter(|p| !windows(p)) {
        let file = residue_core::paths::file_name(p);
        let by = Holder::Thing(format!("{file}, which is running"));
        a.file(p, &by);
        a.name(&name_from_path(p), &by);
    }
    // The very files that recordings know to be setups. Any other program in
    // Downloads can be an app that is kept there.
    let setups: HashSet<String> = s
        .recorded
        .iter()
        .map(|(r, _)| r)
        .chain(s.without)
        .flat_map(|r| r.setup_files())
        .map(normalize)
        .collect();
    for p in remembered.iter().filter(|p| !windows(p)) {
        if !is_installer(p) && crate::surely_missing(s.view, p) {
            a.ran.push((key(&name_from_path(p)), p.clone()));
        }
        if is_installer(p)
            || setups.contains(&normalize(p))
            || s.view.path_state(p) != residue_core::system::PathState::Exists
        {
            continue;
        }
        let name = name_from_path(p);
        if in_downloads(p) {
            let file = residue_core::paths::file_name(p).to_string();
            if key(&name).len() >= 3 {
                a.downloads.push((Name::of(&name), file));
            }
        } else {
            let file = residue_core::paths::file_name(p);
            let by = Holder::Thing(format!("{file}, a program you opened before"));
            a.file(p, &by);
            a.name(&name, &by);
        }
    }
    // Every installed app's own folder: the names of the programs in it.
    let owned: Vec<(String, String)> = a
        .paths
        .iter()
        .filter_map(|(p, by)| match by {
            Holder::App(app) => Some((p.clone(), app.clone())),
            _ => None,
        })
        .collect();
    let mut looked = HashSet::new();
    for (dir, app) in owned {
        if !looked.insert(dir.clone()) {
            continue;
        }
        let by = Holder::App(app);
        for program in program_names(s, &dir) {
            a.program(&program, &by);
        }
    }
    let env_names: Vec<(String, String)> = s
        .view
        .env_vars()
        .into_iter()
        .map(|(n, _)| (key(&n), n))
        .collect();
    for (folder, owners) in TOOL_DATA {
        let tool = owners.iter().find_map(|o| {
            let named = a.names.iter().find(|(n, _)| n.key().starts_with(o));
            on_path.get(*o).or(named.map(|(_, by)| by)).cloned()
        });
        let variable = env_names.iter().find(|(k, _)| k.starts_with(folder));
        let set = variable.map(|(_, n)| thing("environment variable", n));
        if let Some(by) = tool.or(set) {
            // An app is only named for certain by its own name.
            let by = match by {
                Holder::App(app) | Holder::Maker(app) => Holder::Thing(app),
                by => by,
            };
            a.exact.insert((*folder).to_string(), by);
        }
    }
    a
}

/// Apps that Scoop and Chocolatey installed. Neither lists all of them in Installed
/// apps, so without this their folders would look like leftovers.
fn package_managers(s: &Scan, a: &mut Alive) {
    let env = |n: &str| s.view.env(n).filter(|v| !v.is_empty());
    let or = |var: &str, base: &str, sub: &str| {
        env(var).or_else(|| Some(format!(r"{}\{sub}", env(base)?)))
    };
    let scoops = [
        or("SCOOP", "USERPROFILE", "scoop"),
        or("SCOOP_GLOBAL", "ProgramData", "scoop"),
    ];
    for root in scoops.into_iter().flatten() {
        for d in s
            .view
            .list_dirs(&format!(r"{root}\apps"))
            .unwrap_or_default()
        {
            let by = Holder::App(d.name.clone());
            a.apps.insert(d.name.clone());
            a.name(&d.name, &by);
            a.path(&d.path, &by);
            // Each version has a folder of its own, with the programs in it.
            for v in s.view.list_dirs(&d.path).unwrap_or_default() {
                if !v.is_link {
                    a.path(&v.path, &by);
                }
            }
        }
    }
    let gone = s.without.map(|r| Name::of(&clean_app_name(&r.app.name)));
    if let Some(root) = or("ChocolateyInstall", "ProgramData", "chocolatey") {
        for d in s
            .view
            .list_dirs(&format!(r"{root}\lib"))
            .unwrap_or_default()
        {
            let name = d.name.split('.').next().unwrap_or(&d.name);
            // The package of an app that was just uninstalled can stay behind.
            if gone.as_ref().is_some_and(|g| alike(g, &Name::of(name))) {
                continue;
            }
            let by = Holder::Thing(format!("the Chocolatey package {name}"));
            a.name(name, &by);
            a.path(&d.path, &by);
        }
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
            let used = matches!(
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
            evidence.extend(age(idle_days(facts.as_ref(), &d)));
            evidence.extend(alive.similar(&[&d.name]));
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

/// Checks the folders in every root, moving the progress from 62% to 92%.
fn folders(s: &mut Scan, alive: &Alive, progress: &dyn Fn(f32, &str)) {
    let today: String = residue_core::time::rfc3339(std::time::SystemTime::now())
        .chars()
        .take(10)
        .collect();
    let mut items = 0;
    let mut errors = Vec::new();
    let mut any = false;
    let mut listed = Vec::new();
    for (place, root) in places(s) {
        match s.view.list_dirs(&root) {
            Ok(d) => listed.push((place, d)),
            Err(e) => errors.push(format!("{root}: {}", e.reason)),
        }
    }
    let total = listed.iter().map(|(_, d)| d.len()).sum::<usize>().max(1);
    let mut done = 0usize;
    let mut shown = 0u32;
    for (place, dirs) in listed {
        any = true;
        items += dirs.len();
        for d in dirs {
            done += 1;
            let pct = (done * 100 / total) as u32;
            if pct > shown {
                shown = pct;
                progress(
                    0.62 + 0.30 * done as f32 / total as f32,
                    "Checking folders…",
                );
            }
            // A developer tool's cache is listed with the other caches.
            let is_cache = residue_core::caches::at(&d.path, &|n| s.view.env(n)).is_some();
            if d.is_link || is_system_dir(&d.name) || is_cache {
                continue;
            }
            match alive.claim(Some(&d.path), &d.name) {
                Some(Claim::App(app)) => {
                    let loose = alive.by_longer_name(&d.path, &d.name);
                    s.history.record(&d.path, &app, &today, loose);
                    of_a_used_maker(s, alive, place, &d);
                }
                Some(_) => of_a_used_maker(s, alive, place, &d),
                None => unclaimed_folder(s, alive, place, d, &today),
            }
        }
    }
    let status = if !any {
        CoverageStatus::Skipped
    } else if errors.is_empty() {
        CoverageStatus::Read
    } else {
        CoverageStatus::Partial
    };
    s.coverage.push(Coverage {
        source: "leftover_folders".into(),
        status,
        items,
        reason: (!errors.is_empty()).then(|| errors.join("; ")),
    });
}

/// Days since anything in a folder changed: at any depth when it can be read,
/// otherwise what is directly in it.
fn idle_days(facts: Option<&FolderFacts>, d: &residue_core::system::DirEntry) -> Option<u32> {
    facts
        .and_then(|f| f.changed_at.as_deref())
        .and_then(|t| residue_core::time::days_since(t, std::time::SystemTime::now()))
        .or(d.idle_days)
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

/// What the known apps list says about one folder.
enum Told {
    /// Nothing.
    Nothing,
    /// An installed app has the name of this folder's app. Its name, when known.
    Used(Option<String>),
    /// Its app, and a sign of it that is surely gone.
    App(KnownApp, Option<String>),
}

fn told(s: &Scan, alive: &Alive, place: Place, folder: &str, path: &str) -> Told {
    let Some(app) = s.config.known.owner(place, folder).cloned() else {
        return Told::Nothing;
    };
    let gone = |app: &KnownApp| match known::signs(s.view, app, path) {
        Signs::Gone(sign) => Some(sign),
        Signs::None | Signs::There => None,
    };
    match known::in_use(alive, &app) {
        Some(Claim::App(by)) => Told::Used(Some(by)),
        Some(Claim::Thing(_)) => Told::Used(None),
        // The maker's name says nothing about a folder inside the maker's own folder.
        Some(Claim::Maker(_)) if folder.contains('\\') => {
            let sign = gone(&app);
            Told::App(app, sign)
        }
        // The maker, or a program in Downloads, has the name: only the name is known.
        Some(_) => Told::App(app, None),
        None => {
            // A very short name can be anyone's.
            let last = residue_core::paths::file_name(folder);
            let sign = gone(&app).filter(|_| key(last).len() >= 4);
            Told::App(app, sign)
        }
    }
}

/// Words for a sign that is gone.
fn sign_gone(app: &str, sign: &str) -> Evidence {
    let what = if sign.starts_with('%') {
        "program folder"
    } else {
        "settings"
    };
    Evidence::new(
        EvidenceKind::KnownAppGone,
        format!(
            "The {what} that {app} has while it is installed no longer exist{}: {sign}",
            if what == "settings" { "" } else { "s" }
        ),
    )
}

/// A folder that nothing claims.
fn unclaimed_folder(
    s: &mut Scan,
    alive: &Alive,
    place: Place,
    d: residue_core::system::DirEntry,
    today: &str,
) {
    let told = told(s, alive, place, &d.name, &d.path);
    if let Told::Used(by) = told {
        if let Some(app) = by {
            s.history.record(&d.path, &app, today, false);
        }
        return;
    }
    let owner = s
        .config
        .history
        .owner_of(&d.path)
        .filter(|o| !alive.apps.contains(&o.app));
    let (owner, begins_like) = match owner {
        Some(o) if o.by_longer_name => (None, Some(o)),
        o => (o, None),
    };
    if owner.is_none()
        && matches!(told, Told::Nothing)
        && !s.config.known.is_maker(place, &d.name)
        && may_be_in_use(s, alive, &d.name)
    {
        return;
    }
    let mut evidence = vec![Evidence::new(
        EvidenceKind::Unclaimed,
        "No installed app, service, task, shortcut or startup entry uses this folder",
    )];
    let mut score = 30;
    let mut class = EvidenceClass::Weak;
    let mut app_guess = d.name.clone();
    let mut verdict = "No installed app seems to use this folder. It might belong to an app you removed, or to a portable app you still use.".to_string();
    let facts = s.facts(&d.path);
    let days = idle_days(facts.as_ref(), &d);
    // Only the name tells a similar app from this one, so the known apps alone, which go
    // by names too, are not enough then.
    let mut names = vec![d.name.as_str()];
    if let Told::App(app, _) = &told {
        names.push(&app.name);
    }
    let similar = alive.similar(&names);
    if let Some(o) = owner {
        class = EvidenceClass::Strong;
        score = 70;
        app_guess = o.app.clone();
        evidence.push(Evidence::new(
            EvidenceKind::OwnerUninstalled,
            format!(
                "{} used it (last seen installed on {}) and is no longer installed",
                o.app, o.last_seen
            ),
        ));
        verdict = format!("Used by {}, which is no longer installed.", o.app);
    } else if let Told::App(app, sign) = told {
        app_guess = app.name.clone();
        evidence.push(Evidence::new(
            EvidenceKind::KnownApp,
            format!("{} is known to use a folder with this name", app.name),
        ));
        verdict = format!(
            "{} uses a folder with this name, and it doesn't seem to be installed.",
            app.name
        );
        if let Some(sign) = sign.filter(|_| !is_recent(days) && similar.is_none()) {
            class = EvidenceClass::Strong;
            score = 60;
            evidence.push(sign_gone(&app.name, &sign));
            verdict = format!("Used by {}, which is no longer installed.", app.name);
        }
    } else if s.config.known.is_maker(place, &d.name) {
        if let Some(apps) = apps_of_maker(s, alive, place, &d) {
            let names = apps.names.join(", ");
            evidence.push(Evidence::new(
                EvidenceKind::KnownApp,
                format!("Known apps that use a folder in it: {names}"),
            ));
            if apps.all_gone && !is_recent(days) && similar.is_none() {
                // Only then is the maker's whole folder that one app's.
                if let [one] = apps.names.as_slice() {
                    app_guess = one.clone();
                }
                class = EvidenceClass::Strong;
                score = 60;
                evidence.extend(apps.signs);
                verdict = if apps.names.len() == 1 {
                    format!("Used by {names}, which is no longer installed.")
                } else {
                    format!("Used by {names}. None of them is installed any more.")
                };
            }
        }
    }
    if let Some(o) = begins_like {
        evidence.push(Evidence::new(
            EvidenceKind::SimilarName,
            format!(
                "Its name begins with {}, which is no longer installed, but is longer",
                o.app
            ),
        ));
    }
    if let Some(program) = alive.ran_before(&d.path, &d.name) {
        if class == EvidenceClass::Weak {
            score += 15;
        }
        evidence.push(Evidence::new(
            EvidenceKind::RanBefore,
            format!("You opened {program} before, and it no longer exists"),
        ));
    }
    if let Some(e) = age(days) {
        if e.kind == EvidenceKind::Untouched {
            score += 20;
        }
        evidence.push(e);
    }
    evidence.extend(similar);
    let by_history = evidence
        .iter()
        .any(|e| e.kind == EvidenceKind::OwnerUninstalled);
    // Folders in AppData can hold saved games and settings.
    if !by_history && in_appdata(s, &d.path) {
        verdict.push_str(" It may contain saved games or settings.");
    }
    let mut f = Finding::new(
        Target::Folder {
            path: d.path.clone(),
        },
        app_guess,
        class,
        score,
        evidence,
        verdict,
    );
    set_contents(&mut f, facts);
    let why = left_alone_by_name(&d.name);
    s.add_with(f, why);
}

/// The known apps with a folder inside a maker's folder.
struct OfMaker {
    names: Vec<String>,
    signs: Vec<Evidence>,
    /// Everything in the maker's folder belongs to apps that are surely gone.
    all_gone: bool,
}

fn apps_of_maker(
    s: &Scan,
    alive: &Alive,
    place: Place,
    maker: &residue_core::system::DirEntry,
) -> Option<OfMaker> {
    let subs = s.view.list_dirs(&maker.path).ok()?;
    let mut out = OfMaker {
        names: Vec::new(),
        signs: Vec::new(),
        all_gone: s.view.list_files(&maker.path).is_empty(),
    };
    for d in &subs {
        let inside = format!(r"{}\{}", maker.name, d.name);
        match told(s, alive, place, &inside, &d.path) {
            Told::App(app, sign) if !d.is_link => {
                match sign {
                    Some(sign) => out.signs.push(sign_gone(&app.name, &sign)),
                    None => out.all_gone = false,
                }
                if !out.names.contains(&app.name) {
                    out.names.push(app.name);
                }
            }
            _ => out.all_gone = false,
        }
    }
    (!out.names.is_empty()).then_some(out)
}

/// Folders of known apps that are gone, inside the folder of a maker whose other
/// apps are still here. Listed only when a sign of the app is surely gone too:
/// nothing else tells them from a part of those other apps.
fn of_a_used_maker(
    s: &mut Scan,
    alive: &Alive,
    place: Place,
    maker: &residue_core::system::DirEntry,
) {
    if !s.config.known.is_maker(place, &maker.name)
        || left_alone_by_name(&maker.name).is_some()
        || alive.is_own(&maker.path)
    {
        return;
    }
    for d in s.view.list_dirs(&maker.path).unwrap_or_default() {
        let inside = format!(r"{}\{}", maker.name, d.name);
        if d.is_link
            || is_system_dir(&d.name)
            || left_alone_by_name(&d.name).is_some()
            || alive.claims(Some(&d.path), &d.name)
        {
            continue;
        }
        let Told::App(app, Some(sign)) = told(s, alive, place, &inside, &d.path) else {
            continue;
        };
        let facts = s.facts(&d.path);
        let days = idle_days(facts.as_ref(), &d);
        if is_recent(days) || alive.similar(&[&d.name, &app.name]).is_some() {
            continue;
        }
        let mut evidence = vec![
            Evidence::new(
                EvidenceKind::KnownApp,
                format!("{} is known to use a folder with this name", app.name),
            ),
            sign_gone(&app.name, &sign),
        ];
        evidence.extend(age(days));
        let mut verdict = format!("Used by {}, which is no longer installed.", app.name);
        if in_appdata(s, &d.path) {
            verdict.push_str(" It may contain saved games or settings.");
        }
        let mut f = Finding::new(
            Target::Folder {
                path: d.path.clone(),
            },
            app.name,
            EvidenceClass::Strong,
            60,
            evidence,
            verdict,
        );
        set_contents(&mut f, facts);
        s.add_with(f, None);
    }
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
