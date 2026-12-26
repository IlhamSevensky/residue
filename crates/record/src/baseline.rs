//! What is on this PC in the places installers use, as names only. Taken before
//! and after an installation; the difference is what is new, whoever made it.
//! It needs no administrator and still works after a restart in the middle.

use residue_core::app::{same_target, AppIdentity, AppSource};
use residue_core::cmdline::{resolve, CmdTarget};
use residue_core::names::clean_app_name;
use residue_core::paths::{expand_env, normalize};
use residue_core::system::{Read, SourceError, SystemView, UninstallEntry};
use residue_core::trace::Key;
use residue_core::{Hive, RegView, Target};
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
    pub key: Key,
    pub install_dir: String,
    /// A part that many apps share, such as Visual C++ files: it stays when the
    /// app goes, and says nothing about whether the app is there.
    pub shared_part: bool,
}

/// The id of a line in Installed apps (see `docs/app-record.md`).
pub fn entry_id(hive: Hive, view: RegView, key_name: &str) -> String {
    let view = match view {
        RegView::Native64 => "64",
        RegView::Wow32 => "32",
    };
    format!("{}:{view}:{key_name}", hive.short())
}

fn is_shared_part(name: &str) -> bool {
    const PARTS: [&str; 16] = [
        "microsoft visual c++",
        "microsoft .net",
        "microsoft asp.net",
        "microsoft windows desktop runtime",
        "microsoft edge",
        "microsoft gameinput",
        "microsoft visual studio tools for applications",
        "windows sdk",
        "vulkan run time",
        "vulkanrt",
        "openal",
        "nvidia physx",
        "epic online services",
        "steamworks common",
        "easyanticheat",
        "battleye",
    ];
    let n = name.to_lowercase();
    PARTS.iter().any(|p| n.starts_with(p)) || n.contains("redistributable")
}

/// The lines of Installed apps, without updates and nameless parts.
pub fn installed_apps(entries: &[UninstallEntry]) -> Vec<App> {
    entries
        .iter()
        .filter(|e| !e.is_update && !e.display_name.trim().is_empty())
        .filter_map(|e| {
            let (hive, view) = (e.hive?, e.view?);
            Some(App {
                identity: AppIdentity {
                    id: entry_id(hive, view, &e.key_name),
                    name: clean_app_name(&e.display_name),
                    publisher: e.publisher.clone(),
                    version: e.display_version.clone(),
                    source: if e.windows_installer {
                        AppSource::WindowsInstaller
                    } else {
                        AppSource::Classic
                    },
                    all_users: hive == Hive::LocalMachine,
                },
                key: Key {
                    hive,
                    path: e.key.clone(),
                },
                install_dir: e.install_location.trim().trim_matches('"').to_string(),
                shared_part: is_shared_part(&e.display_name) || e.system_component,
            })
        })
        .collect()
}

/// Folders whose direct subfolders are looked at.
fn roots(view: &dyn SystemView) -> Vec<String> {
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
    for root in roots(view) {
        match view.list_dirs(&root) {
            Ok(dirs) => t
                .out
                .things
                .extend(dirs.into_iter().filter(|d| !d.is_link).map(|d| Thing {
                    source: root.clone(),
                    target: Target::Folder { path: d.path },
                    points_to: Vec::new(),
                })),
            Err(_) => t.out.gaps.push(root),
        }
    }
    match view.uninstall_entries() {
        Ok(r) if r.errors.is_empty() => {
            t.out.apps = installed_apps(&r.items);
            t.list("installed apps", Ok(r), |_, e| {
                let key = Target::RegKey {
                    hive: e.hive?,
                    view: e.view?,
                    key: e.key,
                };
                Some((key, Vec::new()))
            });
        }
        _ => t.out.gaps.push("installed apps".into()),
    }
    t.list("startup apps", view.run_values(), |t, v| {
        let p = t.program(&v.command);
        let target = Target::RegValue {
            hive: v.hive,
            view: v.view,
            key: v.key,
            name: v.name,
        };
        Some((target, p))
    });
    t.list("services", view.services(), |t, s| {
        let mut p = t.program(&s.image_path);
        p.extend(t.program(&s.service_dll));
        // Windows gives per-user services a new name at every sign-in.
        Some((Target::Service { name: s.name }, p))
    });
    t.list("shortcuts", view.shortcuts(), |t, s| {
        let p = t.file(&s.target);
        Some((Target::Shortcut { path: s.path }, p))
    });
    t.list("scheduled tasks", view.tasks(), |t, s| {
        let p = s.programs.iter().flat_map(|p| t.file(p)).collect();
        Some((Target::Task { path: s.path }, p))
    });
    let key = |hive, view, key| Target::RegKey { hive, view, key };
    t.list("app paths", view.app_paths(), |t, e| {
        Some((key(e.hive, e.view, e.key.clone()), t.file(&e.path)))
    });
    t.list("open with", view.open_with(), |t, e| {
        let p = e.commands.iter().flat_map(|c| t.program(c)).collect();
        Some((key(e.hive, e.view, e.key.clone()), p))
    });
    t.list("file types", view.user_file_types(), |t, e| {
        let p = e.commands.iter().flat_map(|c| t.program(c)).collect();
        Some((key(Hive::CurrentUser, RegView::Native64, e.key.clone()), p))
    });
    let value = |hive, view, key, name| Target::RegValue {
        hive,
        view,
        key,
        name,
    };
    t.list("fonts", view.fonts(), |t, e| {
        let p = t.file(&e.file);
        Some((value(e.hive, e.view, e.key, e.name), p))
    });
    t.list("shared files", view.shared_dlls(), |t, e| {
        let p = t.file(&e.path);
        Some((value(e.hive, e.view, e.key, e.path), p))
    });
    match view.user_software_keys() {
        Ok(keys) => t.out.things.extend(keys.into_iter().map(|k| Thing {
            source: "settings keys".into(),
            target: key(
                Hive::CurrentUser,
                RegView::Native64,
                format!(r"Software\{k}"),
            ),
            points_to: Vec::new(),
        })),
        Err(_) => t.out.gaps.push("settings keys".into()),
    }
    t.out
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
    if gap("installed apps") {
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
