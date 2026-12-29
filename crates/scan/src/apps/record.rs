//! Writes down what belongs to one app, before it is uninstalled and once more after.

use std::collections::BTreeSet;
use std::rc::Rc;

use residue_core::app::*;
use residue_core::cmdline::CmdTarget;
use residue_core::names::{clean_app_name, clean_publisher, is_generic_name, Likeness, Name};
use residue_core::paths::{file_name, is_judgeable, is_within, normalize, parent};
use residue_core::system::*;
use residue_core::*;

use super::programs::starters;
use super::sharing::{user_of, users_of};
use super::{entry_id, uninstall_target};
use crate::unclaimed::{alive, is_system_dir, key, left_alone_by_name, program_names, roots, User};
use crate::{Inventory, Scan, ScanConfig};

/// Whether a folder is another person's. Any program can write a line in Installed apps, and
/// what is in there is nobody else's business.
pub(crate) fn is_foreign(s: &Scan, dir: &str) -> bool {
    let own = s.view.env("USERPROFILE").unwrap_or_default();
    residue_core::paths::is_someone_elses(dir, &own)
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
            && !is_foreign(s, d)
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
pub(super) fn named_after(name: &str, own: &[String]) -> bool {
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
            doubted: false,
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
        // Any program can write in a launcher's lists that its game is anywhere.
        app.install_dir
            .clone()
            .filter(|d| {
                let t = Target::Folder { path: d.clone() };
                protect::check(&t, &config.roots).is_none() && !is_foreign(&s, d)
            })
            .map(|d| (d, String::new()))
    } else {
        own_folder(&s, app, entry.as_ref())
    };
    if let (Some((dir, why)), false) = (&own, is_game) {
        rec.add(RecordItem {
            doubted: false,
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
            protect::check(&t, &config.roots).is_none()
                && !is_foreign(&s, d)
                && view.path_state(d) == PathState::Exists
        })
    });
    for (target, e) in starters(&s, home.as_deref(), msi) {
        rec.add(RecordItem {
            doubted: false,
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
        let recordings = s.recorded.iter().map(|(r, _)| r).filter(|r| !r.doubted);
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
        shared_places(&s, &mut rec, &names, &vendor);
        settings_keys(&s, &mut rec, &names, &vendor);
    }

    super::traces::record(&s, &mut rec);
    super::traces::default_app(&s, &mut rec);

    // Who else uses any of it: everyone but this app.
    let look_past = rec.clone();
    s.inv.forget(&look_past, &[]);
    s.without = Some(&look_past);
    let others = alive(&s);
    let users: Vec<User> = rec
        .items
        .iter()
        .map(|i| user_of(&s, &others, &look_past, i))
        .collect();
    for (i, user) in rec.items.iter_mut().zip(users) {
        i.used_by = match user {
            User::Is(claim) => vec![users_of(&claim)],
            _ => vec![],
        };
    }
    rec
}

/// Names of the programs in the folders of a recorded app.
fn recorded_names(r: &AppRecord) -> Vec<String> {
    let stem = |p: &String| {
        let f = file_name(p).to_lowercase();
        f.strip_suffix(".exe").map(str::to_string)
    };
    // Many of them can have one name.
    let programs: BTreeSet<String> = r.programs.iter().filter_map(stem).collect();
    programs
        .into_iter()
        .filter(|n| !is_generic_name(n))
        .map(|n| key(&n))
        .collect()
}

/// What the folders and settings of the app on a record are called.
pub(super) fn names_of(rec: &AppRecord) -> Vec<String> {
    let mut names = rec.names.clone();
    // As it is written, to know its words.
    names.push(clean_app_name(&rec.app.name));
    names.extend(recorded_names(rec));
    names.retain(|n| n.len() >= 3);
    names.sort();
    names.dedup();
    names
}

/// The names of one record. This is asked for every item of it, and there can be thousands.
pub(crate) struct Called {
    /// What was on the record: it grows while it is written.
    from: (String, Vec<String>, Vec<String>),
    names: Rc<Vec<String>>,
}

pub(super) fn own_names(s: &Scan, rec: &AppRecord) -> Rc<Vec<String>> {
    let is_same = |c: &Called| {
        let (app, names, programs) = &c.from;
        *app == rec.app.name && *names == rec.names && *programs == rec.programs
    };
    let mut last = s.called.borrow_mut();
    match &*last {
        Some(c) if is_same(c) => c.names.clone(),
        _ => {
            let names = Rc::new(names_of(rec));
            *last = Some(Called {
                from: (
                    rec.app.name.clone(),
                    rec.names.clone(),
                    rec.programs.clone(),
                ),
                names: names.clone(),
            });
            names
        }
    }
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
    shared_places(&s, &mut new, &names, &vendor);
    settings_keys(&s, &mut new, &names, &vendor);
    other_halves(&s, rec, &mut new);
    settings_for_everyone(&s, rec, &names, &mut new);
    super::traces::default_app(&s, &mut new);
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
                doubted: false,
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
                    doubted: false,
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
            doubted: false,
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

/// `Common Files`, for 64-bit and 32-bit programs.
pub(super) fn common_files(s: &Scan) -> Vec<String> {
    let names = ["CommonProgramFiles", "CommonProgramFiles(x86)"];
    names.iter().filter_map(|n| s.view.env(n)).collect()
}

/// Folders with exactly one of the app's names in places that many apps share: Common
/// Files, the folder for temporary files, and `.zephyrnote` in the user's own folder.
fn shared_places(s: &Scan, rec: &mut AppRecord, names: &[String], vendor: &str) {
    let names: Vec<Name> = names.iter().map(|n| Name::of(n)).collect();
    let same = |n: &str| {
        let n = Name::of(n);
        n.key().len() >= 4 && names.iter().any(|o| o.likeness(&n) == Likeness::Same)
    };
    let dirs = |p: &str| {
        let mut all = s.view.list_dirs(p).unwrap_or_default();
        all.retain(|d| {
            !d.is_link && !is_system_dir(&d.name) && left_alone_by_name(&d.name).is_none()
        });
        all
    };
    let mut found = Vec::new();
    if let Some(p) = s.view.env("USERPROFILE") {
        let dots = dirs(&p)
            .into_iter()
            .filter(|d| protect::is_apps_dot_folder(&d.name));
        found.extend(dots.filter(|d| same(&d.name)));
    }
    if let Some(p) = s.view.env("LOCALAPPDATA") {
        let temp = dirs(&format!(r"{p}\Temp"));
        found.extend(temp.into_iter().filter(|d| same(&d.name)));
    }
    for d in common_files(s).iter().flat_map(|p| dirs(p)) {
        if same(&d.name) {
            found.push(d);
        } else if vendor.len() >= 3 && key(&d.name) == vendor {
            found.extend(dirs(&d.path).into_iter().filter(|d| same(&d.name)));
        }
    }
    for d in found {
        rec.add(RecordItem {
            doubted: false,
            contents: s.view.folder_facts(&d.path),
            target: Target::Folder { path: d.path },
            evidence: named_evidence(),
            used_by: vec![],
        });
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
                doubted: false,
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
        doubted: false,
        contents: s.view.folder_facts(&path),
        target: Target::Folder { path },
        evidence: vec![Evidence::new(
            EvidenceKind::NamedAfterApp,
            "Windows keeps the app's data in it",
        )],
        used_by: vec![],
    });
}
