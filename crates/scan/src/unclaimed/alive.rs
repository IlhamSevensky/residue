//! The alive inventory: every path and name that installed apps, services, tasks,
//! shortcuts, startup entries and running programs use, and whose each is.
//!
//! Matching is deliberately generous: a false claim only hides a leftover, while a
//! missed claim would offer a live app's data.

use std::collections::{HashMap, HashSet};

use residue_core::cmdline::CmdTarget;
use residue_core::names::{
    clean_app_name, clean_publisher, name_from_entry, name_from_path, Likeness, Name,
};
use residue_core::paths::{expand_env, is_within, normalize, parent};
use residue_core::system::{PathState, ShortcutPlace};
use residue_core::*;

use crate::Scan;

mod who;

pub(crate) use who::{Left, User};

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
    ("bunkusorg", &["mkvtoolnix"]),
    ("purple", &["pidgin"]),
    ("subversion", &["svn", "tortoisesvn"]),
];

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
    pub(super) apps: HashSet<String>,
    /// Names that claim only a folder or key of exactly that name: programs
    /// found on PATH and the tools in [`TOOL_DATA`].
    exact: HashMap<String, Holder>,
    /// Programs in Downloads that were started before: name and file name.
    downloads: Vec<(Name, String)>,
    /// Programs that were started before and are gone now: name and full path.
    ran: Vec<(String, String)>,
    /// Programs that something here starts, by full path, and whose they are.
    programs: Vec<(String, Holder)>,
    /// The file names of all programs that are here, in small letters.
    files: HashSet<String>,
    /// The maker of each installed app, as [`key`] writes it.
    makers: HashMap<String, String>,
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
        let full = normalize(p.trim().trim_matches('"'));
        let name = residue_core::paths::file_name(&full);
        self.files.insert(name.to_string());
        self.programs.push((full, by.clone()));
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
        // What holds "Zephyrnote" holds "zephyrnote-updater".
        let base = me.base().filter(|b| b.key().len() >= 4);
        let held = |n: &Name| holds(n, &me) || base.as_ref().is_some_and(|b| holds(n, b));
        let named = self.names.iter().filter(|(n, _)| held(n));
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
        self.similar_to(&names)
    }

    fn similar_to(&self, names: &[Name]) -> Option<Evidence> {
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
    pub(super) fn by_longer_name(&self, path: &str, name: &str) -> bool {
        let is_app = |by: &Holder| matches!(by, Holder::App(_));
        let (path, k, me) = (normalize(path), key(name), Name::of(name));
        let mut inside = self.paths.iter();
        let mut named = self.names.iter();
        !(inside.any(|(a, by)| is_app(by) && is_within(a, &path))
            || self.recorded.iter().any(|(n, _)| *n == k)
            || named.any(|(n, by)| is_app(by) && holds(n, &me) && !me.says_more_than(n)))
    }

    /// For a folder among others that each belong to one app, such as the games in Steam's
    /// library: what has a similar name, when all of it has its own folder next to this
    /// one. Then the name alone doesn't hold the folder.
    pub(super) fn named_next_to(&self, path: &str, name: &str) -> Option<Evidence> {
        let path = normalize(path);
        let up = parent(&path)?;
        let (k, me) = (key(name), Name::of(name));
        if k.len() < 3
            || self.exact.contains_key(&k)
            || self.recorded.iter().any(|(n, _)| *n == k)
            || self.paths.iter().any(|(a, _)| is_within(a, &path))
        {
            return None;
        }
        let is_next_to = |by: &Holder| {
            let mut all = self.paths.iter();
            all.any(|(a, b)| b.is_with(by) && parent(a).is_some_and(|p| p == up))
        };
        let named = self.names.iter().filter(|(n, _)| holds(n, &me));
        let all: Vec<&Holder> = named.map(|(_, by)| by).collect();
        let first = all
            .first()
            .filter(|_| all.iter().all(|by| is_next_to(by)))?;
        Some(similar_name(&who::is_here(first)))
    }

    /// Whether something here has its files in this folder.
    pub(crate) fn is_used_inside(&self, folder: &str) -> bool {
        self.paths.iter().any(|(p, _)| is_within(p, folder))
    }

    /// Whether a program with this file name is here, in small letters.
    pub(crate) fn has_program(&self, file: &str) -> bool {
        self.files.contains(file)
    }

    /// The installed app whose folder this program is in.
    pub(crate) fn app_of(&self, program: &str) -> Option<&str> {
        self.paths.iter().find_map(|(dir, by)| match by {
            Holder::App(app) if is_within(program, dir) => Some(app.as_str()),
            _ => None,
        })
    }

    /// The installed app that has this folder inside its own.
    pub(crate) fn host_of(&self, folder: &str) -> Option<&str> {
        let folder = normalize(folder);
        self.paths.iter().find_map(|(dir, by)| match by {
            Holder::App(app) if *dir != folder && is_within(&folder, dir) => Some(app.as_str()),
            _ => None,
        })
    }

    /// Whether this folder is itself an app's own. A program that lies loose in the
    /// folder above it, such as AppData\Local, says nothing about this one.
    pub(super) fn is_own(&self, path: &str) -> bool {
        let path = normalize(path);
        self.paths.iter().any(|(a, _)| *a == path)
    }

    /// A program that Windows remembers starting and that no longer exists, from this
    /// folder or with its name.
    pub(super) fn ran_before(&self, path: &str, name: &str) -> Option<&str> {
        let k = key(name);
        let mut all = self.ran.iter();
        all.find(|(n, p)| is_within(p, path) || (k.len() >= 4 && *n == k))
            .map(|(_, p)| p.as_str())
    }

    pub(super) fn claims(&self, path: Option<&str>, name: &str) -> bool {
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
pub(super) fn holds(n: &Name, me: &Name) -> bool {
    let (long, short) = (n.key().len(), me.key().len());
    alike(n, me)
        || (n.is_plain() && short >= 4 && long > short && n.likeness(me) == Likeness::Letters)
}

fn variable(name: &str) -> Holder {
    Holder::Thing(format!("the environment variable {name}"))
}

fn similar_name(what: &str) -> Evidence {
    Evidence::new(
        EvidenceKind::SimilarName,
        format!("{what}, which has a similar name"),
    )
}

/// Whether something that nothing claims may still be a part of an app that is here, by
/// its name. A name that a removed app had is that app's: one that an earlier scan saw,
/// or one whose line in Installed apps points to nothing.
pub(super) fn may_be_in_use(s: &Scan, alive: &Alive, name: &str) -> bool {
    let k = key(name);
    let mut seen = s.config.history.owners.iter();
    let mut lines = s.findings.iter().filter(|f| {
        let line = |key: &str| key.to_lowercase().contains(r"\uninstall\");
        matches!(&f.target, Target::RegKey { key, .. } if line(key))
    });
    alive.glued(name)
        && !seen.any(|o| !alive.apps.contains(&o.app) && key(&o.app) == k)
        && !lines.any(|f| key(&f.app_guess) == k)
}

/// Whether a file is in a folder called Downloads.
fn in_downloads(program: &str) -> bool {
    is_below(program, "downloads")
}

fn in_temp(program: &str) -> bool {
    is_below(program, "temp")
}

fn is_below(program: &str, folder: &str) -> bool {
    parent(program).is_some_and(|d| normalize(&d).split('\\').any(|p| p == folder))
}

/// Whether a program that Windows remembers starting is itself an installer or
/// updater, which says nothing about the app still being used.
pub(crate) fn is_installer(program: &str) -> bool {
    let stem = name_from_path(program).to_lowercase();
    let file = residue_core::paths::file_name(program).to_lowercase();
    residue_core::names::is_generic_name(file.trim_end_matches(".exe"))
        || ["setup", "install", "update"]
            .iter()
            .any(|w| stem.contains(w) || file.contains(w))
}

/// Whether this is the copy that an uninstaller makes of itself in the folder for temporary
/// files, to be able to delete its own folder: `~nsuA.tmp\Un_A.exe` (NSIS), `_iu14D2N.tmp`
/// (Inno Setup). It names the app's maker, and is only there until someone cleans up. A
/// portable app that is started from there, such as out of a zip file, is another matter.
fn is_uninstaller_copy(program: &str) -> bool {
    let p = normalize(program);
    let Some(dir) = parent(&p).filter(|d| d.contains(r"\temp")) else {
        return false;
    };
    let (dir, file) = (
        residue_core::paths::file_name(&dir),
        residue_core::paths::file_name(&p),
    );
    let is_nsis = |stem: &str| {
        let mut c = stem.chars();
        // Un_A.exe, and Au_.exe or Bu_.exe of older ones.
        stem.strip_prefix("un_")
            .is_some_and(|l| l.chars().count() == 1)
            || (c.next().is_some_and(|c| c.is_ascii_lowercase()) && c.as_str() == "u_")
    };
    let nsis = dir.starts_with("~nsu") || file.strip_suffix(".exe").is_some_and(is_nsis);
    let inno = file.starts_with("_iu") || file == "_unins.tmp";
    nsis || (inno && file.ends_with(".tmp"))
}

/// The file with the icon of a line in Installed apps, when it is there and no copy that
/// Windows or a setup keeps somewhere else.
fn icon_file(s: &Scan, icon: &str) -> Option<String> {
    let path = expand_env(crate::proofs::icon_path(icon), &|n| s.view.env(n));
    let lower = path.to_lowercase();
    let kept_apart = lower.contains(r"\package cache\");
    // Some setups name the app's folder there.
    let is_file = [".ico", ".exe", ".dll"].iter().any(|e| lower.ends_with(e));
    (is_file
        && !kept_apart
        && residue_core::paths::is_judgeable(&path)
        && !s.in_windows_dir(&path)
        && s.view.path_state(&path) == PathState::Exists)
        .then_some(path)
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

/// The data folders of an app that is built like Firefox: its `application.ini` says which.
/// Another app's name can be in there. Betterbird's says `Profile=Thunderbird`.
fn profile_folders(s: &Scan, dir: &str) -> Vec<String> {
    let Some(text) = s.view.read_text(&format!(r"{dir}\application.ini")) else {
        return Vec::new();
    };
    let app = text.lines().skip_while(|l| l.trim() != "[App]").skip(1);
    let lines: Vec<&str> = app.take_while(|l| !l.starts_with('[')).collect();
    let value = |name: &str| {
        let mut pairs = lines.iter().filter_map(|l| l.split_once('='));
        let found = pairs.find(|(n, _)| n.trim() == name).map(|(_, v)| v.trim());
        found.filter(|v| !v.is_empty())
    };
    let own = match (value("Profile"), value("Vendor"), value("Name")) {
        (Some(p), ..) => p.replace('/', r"\"),
        (None, Some(vendor), Some(name)) => format!(r"{vendor}\{name}"),
        (None, None, Some(name)) => name.to_string(),
        _ => return Vec::new(),
    };
    ["APPDATA", "LOCALAPPDATA"]
        .iter()
        .filter_map(|base| Some(format!(r"{}\{own}", s.view.env(base)?)))
        .collect()
}

pub(crate) fn alive(s: &Scan) -> Alive {
    let mut a = Alive::default();
    let file_of = |a: &mut Alive, cmd: &str, by: &Holder| {
        if let CmdTarget::Path(p) = s.resolve(cmd) {
            return a.file(&p, by);
        }
        // Which one it starts can't be told, so everything it names that is here.
        let there = |p: &String| s.view.path_state(p) != PathState::Missing && !s.in_windows_dir(p);
        let named = residue_core::started::started_by(cmd, &|n| s.view.env(n));
        for p in named.iter().filter(|p| there(p)) {
            a.file(p, by);
        }
    };
    // Installed apps entries that are themselves leftovers (uninstaller and
    // folder gone) don't make anything alive: their settings and folders are
    // found in the same scan.
    let id = |hive: Hive, key: &str| (hive, key.to_lowercase());
    let dead: HashSet<(Hive, String)> = s
        .findings
        .iter()
        .filter(|f| f.class == EvidenceClass::Proof)
        .filter_map(|f| match &f.target {
            // Where it is counts: a person's own line can have the name of one for everyone.
            Target::RegKey { hive, key, .. } if key.to_lowercase().contains(r"\uninstall\") => {
                Some(id(*hive, key))
            }
            _ => None,
        })
        .collect();
    if let Ok(r) = &s.inv.uninstall {
        for e in r
            .items
            .iter()
            .filter(|e| !e.hive.is_some_and(|h| dead.contains(&id(h, &e.key))))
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
            // Electron's setup builder names the app's settings key after the same id.
            let id = key(&e.key_name);
            if id.len() == 32 && id.chars().all(|c| c.is_ascii_hexdigit()) {
                a.exact.insert(id, owner.clone());
            }
            // A publisher name says the vendor is still here, not which app.
            let maker = Holder::Maker(shown.clone());
            a.makers
                .insert(shown.clone(), key(&clean_publisher(&e.publisher)));
            a.name(&clean_publisher(&e.publisher), &maker);
            a.path(&e.install_location, &owner);
            a.path(&expand_env(&e.install_location, &|n| s.view.env(n)), &owner);
            for command in [&e.uninstall_string, &e.quiet_uninstall_string] {
                file_of(&mut a, command, &owner);
                // An uninstaller of Windows' own or of the setup's maker is told what to do:
                // `IsUninst.exe -f"C:\Orbit\Uninst.isu"`.
                let given = residue_core::started::started_by(command, &|n| s.view.env(n));
                let there = |p: &&String| s.view.path_state(p) != PathState::Missing;
                for p in given.iter().filter(there).filter(|p| !s.in_windows_dir(p)) {
                    a.file(p, &owner);
                }
            }
            // Many of Windows Installer's say nowhere else where the app is.
            if let Some(icon) = icon_file(s, &e.display_icon) {
                a.file(&icon, &owner);
            }
        }
    }
    if let Ok(r) = &s.inv.run {
        for v in &r.items {
            let by = Holder::Thing(format!("the startup entry {}", v.name));
            a.name(&v.name, &by);
            file_of(&mut a, &v.command, &by);
        }
    }
    if let Ok(r) = &s.inv.services {
        for v in &r.items {
            let shown = Some(v.display_name.trim()).filter(|n| !n.is_empty());
            let by = Holder::Thing(format!("the service {}", shown.unwrap_or(&v.name)));
            a.name(&clean_app_name(&v.display_name), &by);
            file_of(&mut a, &v.image_path, &by);
            file_of(&mut a, &v.service_dll, &by);
        }
    }
    if let Ok(r) = &s.inv.shortcuts {
        for v in &r.items {
            let name = name_from_path(&v.path);
            let by = Holder::Thing(format!("the shortcut {name}"));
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
            for p in &v.given {
                a.file(p, &by);
            }
            a.path(&v.folder, &by);
        }
    }
    if let Ok(r) = &s.inv.tasks {
        for t in &r.items {
            let name = t.path.rsplit('\\').next().unwrap_or("");
            let by = Holder::Thing(format!("the scheduled task {name}"));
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
        let by = variable(&name);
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
    for file in s.view.network_parts() {
        if !s.in_windows_dir(&file) && !crate::surely_missing(s.view, &file) {
            let by = Holder::Thing("Windows, which needs it to reach the network".into());
            a.file(&file, &by);
        }
    }
    package_managers(s, &mut a);
    crate::recorded::claim(s, &mut a);
    // A package whose programs are in an ordinary folder keeps that folder in use,
    // unless it is a part of the app that is looked past. Without that folder there
    // is no app any more, though Windows still lists the package.
    for p in s.view.store_packages().unwrap_or_default() {
        let id = format!("STORE:{}", p.family);
        let is_app = p.external.is_none() && !p.is_framework && !p.is_system;
        if is_app && s.without.is_none_or(|r| r.app.id != id) {
            let app = clean_app_name(&p.name);
            let by = Holder::App(app.clone());
            a.name(&app, &by);
            let maker = clean_publisher(&p.publisher);
            a.makers.insert(app.clone(), key(&maker));
            a.name(&maker, &Holder::Maker(app.clone()));
            a.apps.insert(app);
        }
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
    // Windows' own programs, those of an app that is looked past, and what an uninstall left.
    let windows = |p: &str| s.in_windows_dir(p) || s.past(p) || is_uninstaller_copy(p);
    for p in running.iter().flatten().filter(|p| !windows(p)) {
        let file = residue_core::paths::file_name(p);
        let by = Holder::Thing(format!("{file}, which is running"));
        a.file(p, &by);
        a.name(&name_from_path(p), &by);
    }
    // The very files that recordings know to be setups, where those are kept until someone
    // cleans up. Any other program in Downloads can be an app that is kept there, and one in
    // another place can be an app that also installed something.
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
            || setups.contains(&normalize(p)) && (in_downloads(p) || in_temp(p))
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
    // A place that all apps share says nothing, whoever names it.
    let shared = super::roots(s).iter().map(|r| normalize(r)).collect();
    let mut looked: HashSet<String> = shared;
    for (dir, app) in owned {
        if !looked.insert(dir.clone()) {
            continue;
        }
        let by = Holder::App(app);
        for program in program_names(s, &dir) {
            a.files.insert(format!("{}.exe", program.to_lowercase()));
            a.program(&program, &by);
        }
        for path in profile_folders(s, &dir) {
            a.path(&path, &by);
        }
    }
    loose_makers(s, &mut a);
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
        let found = env_names.iter().find(|(k, _)| k.starts_with(folder));
        let set = found.map(|(_, n)| variable(n));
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

/// The makers of programs that no installer brought, such as a portable app: the folder
/// with a maker's name can hold what that program keeps.
fn loose_makers(s: &Scan, a: &mut Alive) {
    let loose: HashSet<String> = a
        .programs
        .iter()
        .filter(|(p, by)| matches!(by, Holder::Thing(_)) && !s.in_windows_dir(p))
        .filter(|(p, _)| a.app_of(p).is_none())
        .map(|(p, _)| p.clone())
        .collect();
    for p in loose {
        if let Some(maker) = s.view.program_maker(&p) {
            let by = Holder::Thing(residue_core::paths::file_name(&p).to_string());
            a.name(&clean_publisher(&maker), &by);
        }
    }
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
