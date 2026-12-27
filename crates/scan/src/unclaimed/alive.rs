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
use residue_core::system::ShortcutPlace;
use residue_core::*;

use crate::Scan;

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
    /// The makers of the installed apps.
    makers: HashMap<String, String>,
    /// File names of programs that are still here.
    files: HashSet<String>,
}

/// What a thing on the record of a removed app is, for the question who else may use it.
pub(crate) struct Asked<'a> {
    pub path: Option<&'a str>,
    pub name: &'a str,
    /// The removed app's maker, as one word.
    pub maker: &'a str,
    /// The app's own entry says that it was installed in this folder.
    pub own: bool,
    /// It is in the folder or key of the app's maker.
    pub in_maker: bool,
    /// It has the whole name of the app, not only that of one of its programs.
    pub full: bool,
    /// It has exactly one of the app's own names. A longer one can be a part of another app
    /// that is here as well.
    pub exact: bool,
    /// The app's installer was seen making it.
    pub made: bool,
}

/// Who else may use something, by its name.
pub(crate) enum Who {
    Held(Claim),
    /// Nothing shows that it does, but its name leaves a doubt.
    Doubt(Evidence),
    Free(Option<Evidence>),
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
        self.files
            .insert(residue_core::paths::file_name(&full).to_string());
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

    /// An installed app of this maker.
    pub(crate) fn of_maker(&self, maker: &str) -> Option<&str> {
        let mut all = self.makers.iter();
        all.find(|(_, m)| !maker.is_empty() && *m == maker)
            .map(|(a, _)| a.as_str())
    }

    /// Whether a program of this file name is still here.
    pub(crate) fn has_program(&self, file: &str) -> bool {
        self.files.contains(&file.to_lowercase())
    }

    fn maker_of(&self, s: &Scan, by: &Holder) -> Option<String> {
        match by {
            Holder::App(a) | Holder::Maker(a) => self.makers.get(a).cloned(),
            Holder::Thing(_) => {
                let mut all = self.programs.iter().filter(|(_, b)| b == by);
                let one = |p: &String| s.view.program_maker(p).map(|m| key(&clean_publisher(&m)));
                let first = one(&all.next()?.0)?;
                all.all(|(p, _)| one(p).as_ref() == Some(&first))
                    .then_some(first)
            }
        }
        .filter(|m| m.len() >= 3)
    }

    /// The folder or key that something named after `app` has for itself, in one of the
    /// places where apps keep their data.
    fn has_its_own(&self, s: &Scan, app: &str) -> bool {
        let same = |n: &str| Name::of(n).likeness(&Name::of(app)) == Likeness::Same;
        super::roots(s).iter().any(|r| {
            let program_files = normalize(r).contains(r"\program files");
            !program_files
                && s.view
                    .list_dirs(r)
                    .unwrap_or_default()
                    .iter()
                    .any(|d| same(&d.name))
        }) || s
            .view
            .user_software_keys()
            .unwrap_or_default()
            .iter()
            .any(|k| same(k))
    }

    /// Who else may use something of a removed app. Unlike [`Alive::claim`], a name counts
    /// only as far as what has it can be what uses this.
    pub(crate) fn who(&self, s: &Scan, q: &Asked) -> Who {
        if let Some(p) = q.path {
            let p = normalize(p);
            let mut inside = self.paths.iter().filter(|(a, _)| is_within(a, &p));
            if let Some((_, by)) = inside
                .clone()
                .find(|(_, by)| matches!(by, Holder::App(_)))
                .or_else(|| inside.next())
            {
                return Who::Held(match by {
                    Holder::App(a) | Holder::Maker(a) => Claim::App(a.clone()),
                    Holder::Thing(t) => Claim::Thing(t.clone()),
                });
            }
        }
        let k = key(q.name);
        if let Some((_, app)) = self.recorded.iter().find(|(n, _)| *n == k) {
            return Who::Held(Claim::App(app.clone()));
        }
        let me = Name::of(q.name);
        if q.own {
            // Its entry says that it was here, so a name holds it only while nobody knows
            // where the other one is.
            let who = |by: &Holder| match by {
                Holder::Maker(a) => Holder::App(a.clone()),
                by => by.clone(),
            };
            // "Harbor" as a maker's name says nothing about where "Harbor Mail" was.
            let mut named = self.names.iter().filter(|(n, by)| {
                holds(n, &me) && (n.key() == me.key() || !matches!(by, Holder::Maker(_)))
            });
            let lost = named.find(|(_, by)| !self.paths.iter().any(|(_, b)| who(b) == who(by)));
            return match lost {
                Some((_, Holder::App(a) | Holder::Maker(a))) => Who::Held(Claim::App(a.clone())),
                Some((_, Holder::Thing(t))) => Who::Held(Claim::Thing(t.clone())),
                None => Who::Free(self.similar(&[q.name])),
            };
        }
        if k.len() < 3 {
            return Who::Held(Claim::Short);
        }
        if let Some(by) = self.exact.get(&k) {
            return Who::Held(match by {
                Holder::App(a) | Holder::Maker(a) => Claim::App(a.clone()),
                Holder::Thing(t) => Claim::Thing(t.clone()),
            });
        }
        let mut doubt = None;
        for (n, by) in self.names.iter().filter(|(n, _)| holds(n, &me)) {
            // What starts a program of an installed app is that app's: a service called
            // like the removed app says nothing about who uses its folder.
            let starts = self.programs.iter().filter(|(_, b)| b == by);
            let apps: Option<Vec<&str>> = starts.map(|(p, _)| self.app_of(p)).collect();
            let app = apps.as_deref().and_then(|a| match (by, a) {
                (Holder::Thing(_), [one, rest @ ..]) if rest.iter().all(|r| r == one) => {
                    Some(Holder::App(one.to_string()))
                }
                _ => None,
            });
            if let Some(Holder::App(a)) = &app {
                if Name::of(a).likeness(&me) == Likeness::Different {
                    continue;
                }
            }
            let by = app.as_ref().unwrap_or(by);
            let maker = self.maker_of(s, by);
            let other_maker = maker
                .as_deref()
                .is_some_and(|m| !q.maker.is_empty() && m != q.maker);
            let said = |why: &str| {
                let who = match by {
                    Holder::App(a) | Holder::Maker(a) => format!("{a} is installed"),
                    Holder::Thing(t) => format!("There is {t}"),
                };
                Evidence::new(
                    EvidenceKind::SimilarName,
                    format!("{who}, which has a similar name{why}"),
                )
            };
            match by {
                // A maker's name holds the maker's own folder. "Harbor Mail" of Harbor
                // isn't used by Harbor Chat for that.
                Holder::Maker(a) if n.key() == me.key() => {
                    return Who::Held(Claim::Maker(a.clone()));
                }
                Holder::Maker(_) if q.full || q.made => {}
                Holder::Maker(_) => {
                    doubt.get_or_insert_with(|| said(" and the same maker"));
                }
                Holder::Thing(t) => {
                    if other_maker && q.in_maker {
                        continue;
                    }
                    if !other_maker {
                        return Who::Held(Claim::Thing(t.clone()));
                    }
                    doubt.get_or_insert_with(|| said(" and another maker"));
                }
                Holder::App(a) => {
                    if n.key() == me.key() || !(q.exact || q.made) {
                        return Who::Held(Claim::App(a.clone()));
                    }
                    if other_maker && q.in_maker {
                        continue;
                    }
                    let own = self.has_its_own(s, a);
                    match (other_maker, own) {
                        (true, true) => {}
                        (false, true) => {
                            doubt.get_or_insert_with(|| {
                                said(" and the same maker. It has a folder or settings of its own")
                            });
                        }
                        _ if q.made => {
                            doubt.get_or_insert_with(|| said(""));
                        }
                        (true, false) => {
                            doubt.get_or_insert_with(|| said(" and another maker"));
                        }
                        (false, false) => return Who::Held(Claim::App(a.clone())),
                    }
                }
            }
        }
        if let Some(e) = doubt {
            return Who::Doubt(e);
        }
        let mut downloads = self.downloads.iter();
        if let Some((_, file)) = downloads.find(|(n, _)| holds(n, &me)).filter(|_| !q.made) {
            return Who::Held(Claim::Download(file.clone()));
        }
        Who::Free(self.similar(&[q.name]))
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
    pub(super) fn by_longer_name(&self, path: &str, name: &str) -> bool {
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
        self.known_to_be(
            name,
            &|a| is_within(a, &path) || is_within(&path, a),
            &|_| true,
        )
    }

    /// The same for a folder among others that each belong to one app, such as the games
    /// in Steam's library: what has such a name has its own folder next to this one.
    pub(super) fn named_next_to(&self, path: &str, name: &str) -> Option<Evidence> {
        let path = normalize(path);
        let up = parent(&path)?;
        self.known_to_be(name, &|a| is_within(a, &path), &|a| {
            parent(a).is_some_and(|p| p == up)
        })
    }

    /// What is called something like `name`, when nothing is `near` and all of it has a
    /// folder in the right `place`.
    fn known_to_be(
        &self,
        name: &str,
        near: &dyn Fn(&str) -> bool,
        place: &dyn Fn(&str) -> bool,
    ) -> Option<Evidence> {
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
        let has_place = |by: &Holder| {
            let mut all = self.paths.iter();
            all.any(|(a, b)| who(b) == who(by) && place(a))
        };
        let named = self.names.iter().filter(|(n, _)| holds(n, &me));
        let all: Vec<&Holder> = named.map(|(_, by)| by).collect();
        let first = all.first().filter(|_| all.iter().all(|by| has_place(by)))?;
        Some(similar_name(&match first {
            Holder::App(a) | Holder::Maker(a) => format!("{a} is installed"),
            Holder::Thing(what) => format!("There is {what}"),
        }))
    }

    /// The installed app whose folder this program is in.
    pub(crate) fn app_of(&self, program: &str) -> Option<&str> {
        self.paths.iter().find_map(|(dir, by)| match by {
            Holder::App(app) if is_within(program, dir) => Some(app.as_str()),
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
            file_of(&mut a, &e.uninstall_string, &owner);
            file_of(&mut a, &e.quiet_uninstall_string, &owner);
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
            a.files.insert(format!("{}.exe", program.to_lowercase()));
            a.program(&program, &by);
        }
        for path in profile_folders(s, &dir) {
            a.path(&path, &by);
        }
    }
    // The maker that a program names is still here too, also when no installer brought it:
    // its folder can hold what that program keeps.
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
