//! What is on this PC in the places installers use, as names only. Taken before
//! and after an installation; the difference is what is new, whoever made it.
//! It needs no administrator and still works after a restart in the middle.

use residue_core::app::{same_target, AppIdentity, AppSource};
use residue_core::cmdline::{resolve, CmdTarget};
use residue_core::paths::{expand_env, normalize};
use residue_core::system::*;
use residue_core::trace::Key;
use residue_core::{Hive, RegView, Target};
use residue_scan::{apps, ScanConfig};
use serde::{Deserialize, Serialize};

pub const BASELINE_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Baseline {
    pub version: u32,
    pub taken_at: String,
    pub things: Vec<Thing>,
    pub apps: Vec<App>,
    /// Sources that could not be read in full: nothing is said about them, or
    /// everything in them would look new.
    pub gaps: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Thing {
    /// Which list it is from, such as `services`.
    pub source: String,
    pub target: Target,
    /// Full paths of the programs or files it points to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points_to: Vec<String>,
}

/// One line of Installed apps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct App {
    pub identity: AppIdentity,
    /// Its line in Installed apps, when it has one.
    pub key: Option<Key>,
    pub install_dir: String,
    /// A part that many apps share, such as Visual C++ files: it stays when the
    /// app goes, and says nothing about whether the app is there.
    pub shared_part: bool,
}

/// The list that tells which apps there are.
const APPS: &str = "installed apps";
const KEYS: &str = "settings keys";
const LISTS: [&str; 11] = [
    APPS,
    "startup apps",
    "services",
    "shortcuts",
    "scheduled tasks",
    "app paths",
    "open with",
    "file types",
    "fonts",
    "shared files",
    KEYS,
];

impl Baseline {
    /// Whether an app may be there that isn't in it, because its line couldn't be read.
    pub fn misses_apps(&self) -> bool {
        self.gaps.iter().any(|g| g == APPS)
    }

    /// The same without that doubt, for looking at the apps that are in it.
    pub(crate) fn as_known(&self) -> Self {
        let mut out = self.clone();
        out.gaps.retain(|g| g != APPS);
        out
    }
}

/// The apps that a recording can be about. Store apps are not: Windows installs
/// them by itself and takes their data away with them.
fn installed_apps(view: &dyn SystemView, entries: &[UninstallEntry]) -> Vec<App> {
    let list = apps::installed_apps(view, &ScanConfig::default());
    let key_of = |id: &str| {
        let steam = id.strip_prefix("STEAM:").map(|n| format!("Steam App {n}"));
        let e = entries.iter().find(|e| match &steam {
            Some(k) => e.key_name.eq_ignore_ascii_case(k),
            None => apps::entry_id(e).eq_ignore_ascii_case(id),
        })?;
        Some(Key {
            hive: e.hive?,
            path: e.key.clone(),
        })
    };
    list.apps
        .into_iter()
        .filter(|a| a.identity.source != AppSource::Store)
        .map(|a| App {
            key: key_of(&a.identity.id),
            install_dir: a.install_dir.unwrap_or_default(),
            shared_part: is_shared_part(&a.identity.name),
            identity: a.identity,
        })
        .collect()
}

fn is_shared_part(name: &str) -> bool {
    const PARTS: [&str; 8] = [
        "microsoft edge",
        "microsoft visual studio tools for applications",
        "windows sdk",
        "openal",
        "nvidia physx",
        "epic online services",
        "easyanticheat",
        "battleye",
    ];
    let n = name.to_lowercase();
    apps::shared_part(name)
        || PARTS.iter().any(|p| n.starts_with(p))
        || n.contains("redistributable")
}

/// Folders whose direct subfolders are looked at.
pub fn roots(view: &dyn SystemView) -> Vec<String> {
    let mut out: Vec<String> = [
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramW6432",
        "ProgramData",
        "APPDATA",
        "LOCALAPPDATA",
    ]
    .iter()
    .filter_map(|n| view.env(n).filter(|v| !v.is_empty()))
    .collect();
    if let Some(l) = view.env("LOCALAPPDATA") {
        out.push(format!(r"{l}\Programs"));
        out.push(format!(r"{l}\Packages"));
    }
    if let Some(p) = view.env("USERPROFILE") {
        out.push(format!(r"{p}\AppData\LocalLow"));
    }
    if let Some(d) = view.env("SystemDrive") {
        out.push(format!(r"{d}\"));
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|r| seen.insert(normalize(r)));
    out
}

struct Taker<'a> {
    view: &'a dyn SystemView,
    out: Baseline,
}

impl Taker<'_> {
    fn list<T>(
        &mut self,
        source: &str,
        read: Result<Read<T>, SourceError>,
        thing: impl Fn(&Self, T) -> Option<(Target, Vec<String>)>,
    ) {
        match read {
            Ok(r) if r.errors.is_empty() => {
                for item in r.items {
                    if let Some((target, points_to)) = thing(self, item) {
                        self.out.things.push(Thing {
                            source: source.into(),
                            target,
                            points_to,
                        });
                    }
                }
            }
            _ => self.out.gaps.push(source.into()),
        }
    }

    fn folders(&mut self) {
        for root in roots(self.view) {
            match self.view.list_dirs(&root) {
                Ok(dirs) => self
                    .out
                    .things
                    .extend(dirs.into_iter().filter(|d| !d.is_link).map(|d| Thing {
                        source: root.clone(),
                        target: Target::Folder { path: d.path },
                        points_to: Vec::new(),
                    })),
                // Not there yet, so everything in it later is new.
                Err(_) if self.view.path_state(&root) == PathState::Missing => {}
                Err(_) => self.out.gaps.push(root),
            }
        }
    }

    fn all(&mut self, lists: Lists) {
        match lists.apps {
            Ok(r) => {
                // Those that can be read are known, also when one can't.
                self.out.apps = installed_apps(self.view, &r.items);
                self.list(APPS, Ok(r), |_, e| {
                    let key = Target::RegKey {
                        hive: e.hive?,
                        view: e.view?,
                        key: e.key,
                    };
                    Some((key, Vec::new()))
                });
            }
            Err(_) => self.out.gaps.push(APPS.into()),
        }
        self.list("startup apps", lists.run, |t, v| {
            let p = t.program(&v.command);
            let target = Target::RegValue {
                hive: v.hive,
                view: v.view,
                key: v.key,
                name: v.name,
            };
            Some((target, p))
        });
        self.list("services", lists.services, |t, s| {
            let mut p = t.program(&s.image_path);
            p.extend(t.program(&s.service_dll));
            // Windows gives per-user services a new name at every sign-in.
            Some((Target::Service { name: s.name }, p))
        });
        self.list("shortcuts", self.view.shortcuts(), |t, s| {
            let p = t.file(&s.target);
            Some((Target::Shortcut { path: s.path }, p))
        });
        self.list("scheduled tasks", lists.tasks, |t, s| {
            if s.theirs {
                return None;
            }
            let p = s.programs.iter().flat_map(|p| t.file(p)).collect();
            Some((Target::Task { path: s.path }, p))
        });
        let key = |hive, view, key| Target::RegKey { hive, view, key };
        self.list("app paths", lists.app_paths, |t, e| {
            Some((key(e.hive, e.view, e.key.clone()), t.file(&e.path)))
        });
        self.list("open with", lists.open_with, |t, e| {
            let p = e.commands.iter().flat_map(|c| t.program(c)).collect();
            Some((key(e.hive, e.view, e.key.clone()), p))
        });
        self.list("file types", lists.file_types, |t, e| {
            let p = e.commands.iter().flat_map(|c| t.program(c)).collect();
            Some((key(Hive::CurrentUser, RegView::Native64, e.key.clone()), p))
        });
        let value = |hive, view, key, name| Target::RegValue {
            hive,
            view,
            key,
            name,
        };
        self.list("fonts", lists.fonts, |t, e| {
            let p = t.file(&e.file);
            Some((value(e.hive, e.view, e.key, e.name), p))
        });
        self.list("shared files", lists.shared, |t, e| {
            let p = t.file(&e.path);
            Some((value(e.hive, e.view, e.key, e.path), p))
        });
        match lists.keys {
            Ok(keys) => self.out.things.extend(keys.into_iter().map(|k| Thing {
                source: KEYS.into(),
                target: key(
                    Hive::CurrentUser,
                    RegView::Native64,
                    format!(r"Software\{k}"),
                ),
                points_to: Vec::new(),
            })),
            Err(_) => self.out.gaps.push(KEYS.into()),
        }
    }

    fn program(&self, cmd: &str) -> Vec<String> {
        let env = |n: &str| self.view.env(n);
        let exists = |p: &str| self.view.path_state(p);
        match resolve(cmd, &env, &exists) {
            CmdTarget::Path(p) => vec![p],
            _ => Vec::new(),
        }
    }

    fn file(&self, path: &str) -> Vec<String> {
        let p = expand_env(path.trim().trim_matches('"'), &|n| self.view.env(n));
        if p.is_empty() {
            Vec::new()
        } else {
            vec![p]
        }
    }
}

/// Looks at everything once.
pub fn take(view: &dyn SystemView) -> Baseline {
    take_with(view, &mut |look| {
        look();
        true
    })
}

/// The same for a program that may see more than the person's own. What is found is kept
/// where any program of the person can read it, and such a program can lead one of these
/// folders to another person's, or name a file of theirs in a list. So the lists are read
/// first, and `usual` runs what looks at files with the person's usual rights, and says
/// whether it did.
pub fn take_with(
    view: &dyn SystemView,
    usual: &mut dyn FnMut(&mut dyn FnMut()) -> bool,
) -> Baseline {
    let mut t = Taker {
        view,
        out: Baseline {
            version: BASELINE_VERSION,
            taken_at: residue_core::time::rfc3339(std::time::SystemTime::now()),
            things: Vec::new(),
            apps: Vec::new(),
            gaps: Vec::new(),
        },
    };
    let mut lists = Some(Lists::read(view));
    let done = usual(&mut || {
        if let Some(lists) = lists.take() {
            t.folders();
            t.all(lists);
        }
    });
    if !done {
        let all = LISTS.iter().map(|l| l.to_string());
        t.out.gaps = roots(view).into_iter().chain(all).collect();
        t.out.things.clear();
        t.out.apps.clear();
    }
    t.out
}

type Listed<T> = Result<Read<T>, SourceError>;

/// What Windows' lists hold, as text.
struct Lists {
    apps: Listed<UninstallEntry>,
    run: Listed<RunValue>,
    services: Listed<ServiceEntry>,
    tasks: Listed<TaskEntry>,
    app_paths: Listed<AppPathEntry>,
    open_with: Listed<OpenWithEntry>,
    file_types: Listed<ProgIdEntry>,
    fonts: Listed<FontEntry>,
    shared: Listed<SharedDllEntry>,
    keys: Result<Vec<String>, SourceError>,
}

impl Lists {
    fn read(view: &dyn SystemView) -> Self {
        Lists {
            apps: view.uninstall_entries(),
            run: view.run_values(),
            services: view.services(),
            tasks: view.tasks(),
            app_paths: view.app_paths(),
            open_with: view.open_with(),
            file_types: view.user_file_types(),
            fonts: view.fonts(),
            shared: view.shared_dlls(),
            keys: view.user_software_keys(),
        }
    }
}

/// What is there after and was not before.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Fresh {
    pub things: Vec<Thing>,
    pub apps: Vec<App>,
    /// Apps that were there and now have another version.
    pub updated: Vec<App>,
}

pub fn compare(before: &Baseline, after: &Baseline) -> Fresh {
    use std::collections::HashSet;
    let name = |t: &Thing| t.target.display().to_lowercase();
    let known: HashSet<String> = before.things.iter().map(name).collect();
    let gap = |s: &str| before.gaps.iter().chain(&after.gaps).any(|g| g == s);
    let things = after
        .things
        .iter()
        .filter(|t| !gap(&t.source))
        // The short name leaves out the registry view, so look closer on a hit.
        .filter(|t| {
            !known.contains(&name(t))
                || !before
                    .things
                    .iter()
                    .any(|b| same_target(&b.target, &t.target))
        })
        .cloned()
        .collect();
    let mut out = Fresh {
        things,
        ..Default::default()
    };
    if gap(APPS) {
        return out;
    }
    for a in &after.apps {
        let old = before
            .apps
            .iter()
            .find(|b| b.identity.id.eq_ignore_ascii_case(&a.identity.id));
        match old {
            None => out.apps.push(a.clone()),
            Some(b) if b.identity.version != a.identity.version => out.updated.push(a.clone()),
            Some(_) => {}
        }
    }
    out
}
