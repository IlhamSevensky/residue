//! What an app left behind: the things on its record that are still there.
//!
//! Nothing is guessed here. Something that is not on the record is not shown,
//! and something another installed app uses is shown as protected.

use residue_core::app::*;
use residue_core::names::*;
use residue_core::protect::Trace;
use residue_core::system::*;
use residue_core::*;

use crate::apps::{
    any_installed, empty_menu_folders, empty_parents, entry_id, guests, is_apps_key, is_foreign,
    is_settings, list, msi_codes, only_begins_like, only_recorded_here, programs_of,
    settings_behind, shared_by_name, user_of, way_of, why_used, words_for_trace, Empty, Points,
    Started, Traces,
};

use crate::proofs::without_maker;
use crate::unclaimed::{alive, doubt, is_installer, key, still_used, User, GRACE};
use crate::{Inventory, Scan, ScanConfig};

/// Findings for an app that is gone, or that is removed without its uninstaller.
/// Empty while the app is still installed.
pub fn leftovers(view: &dyn SystemView, config: &ScanConfig, rec: &AppRecord) -> Vec<Finding> {
    let RecordState::Gone {
        without_uninstaller,
    } = rec.state
    else {
        return Vec::new();
    };
    if !without_uninstaller {
        let s = Scan::looking(view, config, Inventory::uninstall_only(view));
        if any_installed(&s, &list(&s), rec) != Some(false) {
            return Vec::new();
        }
    }
    let full = Inventory::read(view, &|_, _| {});
    let s = Scan::looking(view, config, full).with_recordings();
    let mut out = left_by(s, rec, without_uninstaller);
    for (n, f) in out.iter_mut().enumerate() {
        f.id = format!("u-{:04}", n + 1);
    }
    out
}

/// What is still there of a record, for an app that is known to be gone.
pub(crate) fn left_by<'a>(
    mut s: Scan<'a>,
    rec: &'a AppRecord,
    without_uninstaller: bool,
) -> Vec<Finding> {
    let there: Vec<&RecordItem> = rec.items.iter().filter(|i| present(&s, i)).collect();
    // Before the app's own are left out of the list.
    let tasks = s.inv.tasks.iter().flat_map(|r| &r.items);
    let own_tasks: Vec<String> = tasks.filter(|t| t.mine).map(|t| t.path.clone()).collect();
    let app = &rec.app.name;
    // An app that isn't in the list can be one that uses what is on the record.
    let Ok(apps) = &s.inv.uninstall else {
        return Vec::new();
    };
    // Nor can anyone tell then that nothing else starts a program in one of the folders.
    let inv = &s.inv;
    // Every start source must be read in full: a shortcut that could not be read might start a
    // program in one of the folders, so a partial list can't be trusted to show nothing does.
    let knows_starts = is_whole(&inv.services)
        && is_whole(&inv.tasks)
        && is_whole(&inv.run)
        && is_whole(&inv.shortcuts)
        && s.view.store_packages().is_ok()
        && s.running_programs().is_ok();
    let knows_all = apps.errors.is_empty() && knows_starts;
    let guests = guests(&s, rec);
    let starts: Vec<Started> = there.iter().map(|i| programs_of(&s, &i.target)).collect();
    let mut installed = placed_by_others(&s, rec, &there);
    // What each program is started by is called, before the app's own are left out.
    let called: Vec<(String, String)> = there
        .iter()
        .zip(&starts)
        .flat_map(|(i, s2)| {
            let names = names_of_starter(&s, &i.target);
            let pairs = s2.programs.iter();
            pairs.flat_map(move |p| names.clone().into_iter().map(move |n| (p.clone(), n)))
        })
        .collect();
    s.inv.forget(rec, &guests);
    s.without = Some(rec);
    let others = alive(&s);
    let traces = Traces::read(&s, &others, rec);
    let maker = key(&clean_publisher(&rec.app.publisher));
    let placeless = others.placeless_of_maker(&maker).is_some();
    let apps_name = Name::of(&clean_app_name(&rec.app.name));
    let has_twin = others.placeless_called(&apps_name).is_some();
    let mut strangers = strangers(&s, rec, &there, &starts, &own_tasks, &called);
    let listed = |p: &String| Some((listed_in(&s, rec, &there, p, &called)?, p.clone()));
    installed.extend(strangers.iter().filter_map(listed));
    strangers.dedup();
    installed.extend(folders_of_others(&s, rec, &there));
    let mut found: Vec<(Finding, Vec<String>)> = Vec::new();
    for (i, starts) in there.into_iter().zip(starts) {
        let another = starts_another(&s, rec, i, &starts);
        let Started {
            programs: starts,
            unknown,
        } = starts;
        let stranger = strangers
            .iter()
            .find(|p| matches!(&i.target, Target::Folder { path } if paths::is_within(p, path)));
        let home = match &i.target {
            Target::Folder { path } if is_home(i) => Some(path.as_str()),
            _ => None,
        };
        let host = home.and_then(|p| Some((p, others.host_of(p)?)));
        let is_apps = |p: &str| {
            let name = Name::of(paths::file_name(p));
            name.likeness(&apps_name) != Likeness::Different
        };
        let sure = !i.doubted
            && !has_twin
            && !(placeless
                && home.is_some_and(|p| !is_apps(p) || holds_another_program(&s, rec, p)))
            && knows_all
            && host.is_none()
            && stranger.is_none()
            && !reaches_others(&s, rec, &i.target, &starts)
            && unknown.iter().all(|c| is_product_of(rec, c));
        let Some(mut f) = finding(&s, rec, i, &others, &traces, without_uninstaller, sure) else {
            continue;
        };
        // The name above it is that of the other app then, however much it is like this one's.
        let host = host.filter(|(p, _)| !is_named_after(rec, p));
        let host = host.map(|(_, a)| format!("Part of {a}, which is installed"));
        if let Some(p) = stranger {
            let file = paths::file_name(p);
            f.verdict = shown::shown(&format!(
                "{app} was installed in this folder. {file} in it may belong to another app."
            ));
        }
        let guest = guests.iter().find_map(|g| g.claims(&i.target, &starts));
        let foreign = match &i.target {
            Target::Folder { path } | Target::File { path } | Target::Shortcut { path } => {
                is_foreign(&s, path)
            }
            _ => false,
        };
        let foreign = foreign.then(|| "In another person's folder".to_string());
        let why = guest
            .or(foreign)
            .or_else(|| holds_another(&s, &installed, &i.target))
            .or_else(|| used_inside(&s, &i.target, app))
            .or(host)
            .or(another)
            .or_else(|| from_the_same_setup(&s, rec, i, &starts))
            .or_else(|| shared_by_name(&s, i));
        if let Some(why) = why {
            f.protected = Some(why);
            f = f.settle();
        }
        found.push((f, starts));
    }
    // What starts a program in a folder that stays has to stay too.
    let stays: Vec<(String, String)> = found
        .iter()
        .filter_map(|(f, _)| match (&f.target, &f.protected) {
            (Target::Folder { path }, Some(why)) => Some((path.clone(), why.clone())),
            _ => None,
        })
        .collect();
    let surely_left: Vec<String> = found
        .iter()
        .filter(|(f, _)| f.class == EvidenceClass::Proof && f.protected.is_none())
        .filter_map(|(f, _)| match &f.target {
            Target::Folder { path } => Some(path.clone()),
            _ => None,
        })
        .collect();
    let mut out: Vec<Finding> = Vec::new();
    for (mut f, starts) in found {
        let used = stays.iter().find(|(dir, _)| {
            let there =
                |p: &String| paths::is_within(p, dir) && s.view.path_state(p) != PathState::Missing;
            starts.iter().any(there)
        });
        // Anyone can write in a record, and a setup can touch things of other apps.
        let theirs = starts
            .iter()
            .filter(|p| !s.in_windows_dir(p) && s.view.path_state(p) != PathState::Missing)
            .find_map(|p| others.app_of(p));
        let why = used
            .map(|(dir, _)| format!("Starts a program in {dir}, which stays"))
            .or_else(|| theirs.map(|a| format!("Starts a program of {a}, which is installed")));
        if f.protected.is_none() && why.is_some() {
            f.protected = why;
        }
        // A program that is still there is as surely left over as the folder it is in.
        let there = |p: &String| s.view.path_state(p) != PathState::Missing;
        f.starts = starts.into_iter().filter(there).collect();
        let sure = |p: &String| surely_left.iter().any(|dir| paths::is_within(p, dir));
        if f.class == EvidenceClass::Proof && !f.starts.iter().all(sure) {
            f.class = EvidenceClass::Strong;
            f.score = 75;
        }
        out.push(f.settle());
    }
    let mut out = one_line_each(out);
    for Empty {
        path,
        contents,
        sure,
    } in empty_menu_folders(&s, rec)
    {
        let (class, score) = if_sure(sure);
        let mut f = Finding::new(
            Target::Folder { path },
            app.clone(),
            class,
            score,
            vec![Evidence::new(
                EvidenceKind::EmptyFolder,
                format!("It is empty, and the shortcuts of {app} were in it"),
            )],
            "Empty Start menu folder.".into(),
        );
        f.size_bytes = Some(contents.bytes);
        f.contents = Some(contents);
        out.push(f.settle());
    }
    for Empty {
        path,
        contents,
        sure,
    } in empty_parents(&s, rec, &others)
    {
        let (class, score) = if_sure(sure);
        let mut f = Finding::new(
            Target::Folder { path },
            app.clone(),
            class,
            score,
            vec![Evidence::new(
                EvidenceKind::EmptyFolder,
                format!("It is empty, and the folder of {app} was in it"),
            )],
            format!("Empty folder that {app} was installed in or kept its data in."),
        );
        f.size_bytes = Some(contents.bytes);
        f.contents = Some(contents);
        out.push(f.settle());
    }
    out.sort_by(|a, b| {
        a.protected
            .is_some()
            .cmp(&b.protected.is_some())
            .then(a.class.cmp(&b.class))
            .then(b.size_bytes.cmp(&a.size_bytes))
    });
    out
}

fn is_home(i: &RecordItem) -> bool {
    let mut why = i.evidence.iter();
    why.any(|e| e.kind == EvidenceKind::InstallFolder)
}

/// Whether the folder that an app was installed in, or the one above it, has the name of the
/// app or of its maker. Without that it can be one that apps share, such as one for plug-ins.
/// Names of programs don't say it: a record has them from places where others can write.
fn says_whose(s: &Scan, rec: &AppRecord, path: &str) -> bool {
    let folder = Name::of(paths::file_name(path));
    // A folder named after the app, or one named after it under a maker folder, is the app's.
    // Either way, if another maker's program sits directly in it, a tool or plug-in dropped
    // beside the app's own files, the folder is not surely the app's and is never swept as if
    // it were. Programs nested in subfolders are part of what the install folder holds (apps
    // keep their own bundled, third-party-signed libraries there); a different app that is
    // still installed under it is kept instead by its own live files, not by this check.
    let named_here = folder.likeness(&Name::of(&clean_app_name(&rec.app.name))) == Likeness::Same
        || is_named_after(rec, path);
    let up = paths::parent(path).unwrap_or_default();
    (named_here || is_named_after(rec, &up) && !is_for_add_ons(&folder))
        && !holds_anothers_programs(s, rec, path)
}

/// `VstPlugins`, `Add-ins`: a folder where the setups of many makers put something.
fn is_for_add_ons(folder: &Name) -> bool {
    const PARTS: [&str; 5] = ["plugin", "addin", "addon", "extension", "vst"];
    PARTS.iter().any(|p| folder.key().contains(p))
}

/// Whether a program or a library at the top of this folder names another maker, which marks
/// it as a separate thing sitting beside the app rather than part of it. Only the folder's own
/// level is looked at: what is in subfolders belongs to the install. Windows' own don't count:
/// many apps bring some.
fn holds_anothers_programs(s: &Scan, rec: &AppRecord, folder: &str) -> bool {
    let own = key(&clean_publisher(&rec.app.publisher));
    let runs = |f: &String| {
        let f = f.to_lowercase();
        f.ends_with(".exe") || f.ends_with(".dll")
    };
    let files = s.view.list_files(folder).into_iter().filter(runs).take(100);
    let mut makers = files.filter_map(|f| s.view.program_maker(&format!(r"{folder}\{f}")));
    makers.any(|m| {
        let m = key(&clean_publisher(&m));
        !m.is_empty() && m != own && !m.starts_with("microsoft")
    })
}

/// Whether a program without the app's name is still in its folder: that of another app, when
/// one of the same maker says nowhere where it is.
fn holds_another_program(s: &Scan, rec: &AppRecord, home: &str) -> bool {
    /// As many folders are looked into. In more than these it can't be told.
    const MOST: usize = 500;
    let app = Name::of(&clean_app_name(&rec.app.name));
    let is_another = |f: &String| {
        let stem = f
            .rsplit_once('.')
            .filter(|(_, e)| e.eq_ignore_ascii_case("exe"));
        stem.is_some_and(|(stem, _)| {
            !is_installer_by_name(stem) && app.likeness(&Name::of(stem)) == Likeness::Different
        })
    };
    let mut folders = std::collections::VecDeque::from([home.to_string()]);
    for _ in 0..MOST {
        let Some(dir) = folders.pop_front() else {
            return false;
        };
        if s.view.list_files(&dir).iter().any(is_another) {
            return true;
        }
        let below = s.view.list_dirs(&dir).unwrap_or_default().into_iter();
        folders.extend(below.filter(|d| !d.is_link).map(|d| d.path));
    }
    true
}

fn is_named_after(rec: &AppRecord, path: &str) -> bool {
    let name = Name::of(paths::file_name(path));
    let maker = clean_publisher(&rec.app.publisher);
    let mut own = vec![Name::of(&clean_app_name(&rec.app.name))];
    if key(&maker).len() >= 3 {
        own.push(Name::of(&maker));
    }
    name.key().len() >= 3 && own.iter().any(|o| o.likeness(&name) != Likeness::Different)
}

fn is_whole<T>(source: &crate::Source<T>) -> bool {
    source.as_ref().is_ok_and(|r| r.errors.is_empty())
}

/// Programs in the app's own folder that nothing says are the app's: ones that run, that the
/// person opened before, or that something on the record starts. A person can keep a
/// program of their own in there, and an uninstaller leaves it.
fn strangers(
    s: &Scan,
    rec: &AppRecord,
    there: &[&RecordItem],
    starts: &[Started],
    own_tasks: &[String],
    called: &[(String, String)],
) -> Vec<String> {
    let homes = there.iter().filter(|i| is_home(i));
    let homes = homes.filter_map(|i| match &i.target {
        Target::Folder { path } => Some(path.as_str()),
        _ => None,
    });
    let homes: Vec<&str> = homes.collect();
    // A service often has a program without a name that says whose it is. Only another maker
    // tells that it isn't the app's. What the person can have made themself is another matter.
    let by_person = |i: &RecordItem| match &i.target {
        Target::Shortcut { .. } => true,
        Target::RegValue { hive, .. } => *hive == Hive::CurrentUser,
        Target::Task { path } => own_tasks.contains(path),
        _ => false,
    };
    let started = there.iter().zip(starts);
    let started = started.flat_map(|(i, s)| s.programs.iter().map(move |p| (p, by_person(i))));
    let says_whose = |p: &str| {
        s.view.program_maker(p).is_some() || listed_in(s, rec, there, p, called).is_some()
    };
    let mut all: Vec<String> = started
        .filter(|(p, by_person)| *by_person || says_whose(p))
        .map(|(p, _)| p.clone())
        .collect();
    all.extend(s.running_programs().iter().flatten().cloned());
    all.extend(s.remembered_programs().iter().cloned());
    all.retain(|p| homes.iter().any(|h| paths::is_within(p, h)));
    all.sort();
    all.dedup();
    let maker = key(&clean_publisher(&rec.app.publisher));
    // Not the names on the record: those are of every program that was in the folder.
    let app = Name::of(&clean_app_name(&rec.app.name));
    // The folder of "Orbit" can hold an add-on called "Orbit Chart". Then neither its name nor
    // `orbit.exe` says that it is Orbit Chart's.
    let folders = homes.iter().map(|h| Name::of(paths::file_name(h)));
    let folders: Vec<Name> = folders.filter(|f| !app.says_more_than(f)).collect();
    all.retain(|p| {
        if s.view.path_state(p) == PathState::Missing || is_uninstaller(p) {
            return false;
        }
        if listed_in(s, rec, there, p, called).is_some() {
            return true;
        }
        let by = s.view.program_maker(p);
        let by = by.map(|m| key(&clean_publisher(&m))).unwrap_or_default();
        if !by.is_empty() && maker.len() >= 3 && by == maker {
            return false;
        }
        // Someone else's program can have a name that begins like the app's, or one that says
        // nothing, such as `launcher.exe`. The folder it is in doesn't say more about that one.
        let anothers = !by.is_empty();
        let stem = paths::file_name(p)
            .rsplit_once('.')
            .map_or(p.as_str(), |(s, _)| s);
        if is_generic_name(stem) {
            return anothers || !is_installer_by_name(stem);
        }
        let file = Name::of(stem);
        let is_like = |n: &Name| match n.likeness(&file) {
            Likeness::Same => true,
            Likeness::Words => !n.says_more_than(&file),
            _ => false,
        };
        let named = app.likeness(&file) == Likeness::Same
            || !anothers && (is_like(&app) || folders.iter().any(is_like));
        !named && (anothers || !is_installer(p))
    });
    all
}

/// `setup.exe`, `update.exe`: names of what brings an app or keeps it new.
fn is_installer_by_name(stem: &str) -> bool {
    let stem = stem.to_lowercase();
    ["setup", "install", "update"]
        .iter()
        .any(|w| stem.contains(w))
        || stem.starts_with("unins")
}

/// What an entry that starts a program is called: a shortcut, a service, a task.
fn names_of_starter(s: &Scan, t: &Target) -> Vec<String> {
    match t {
        Target::Shortcut { path } => {
            let file = paths::file_name(path);
            vec![file.rsplit_once('.').map_or(file, |(n, _)| n).to_string()]
        }
        Target::RegValue { name, .. } => vec![name.clone()],
        Target::Task { path } => vec![paths::file_name(path).to_string()],
        Target::Service { name } => {
            let all = s.inv.services.iter().flat_map(|r| &r.items);
            let mut same = all.filter(|v| v.name.eq_ignore_ascii_case(name));
            let shown = same.next().map(|v| v.display_name.clone());
            shown.into_iter().chain([name.clone()]).collect()
        }
        _ => Vec::new(),
    }
}

/// `unins000.exe`, `uninstall.exe`: tools of other makers that setups bring, which ran just now.
fn is_uninstaller(program: &str) -> bool {
    let file = paths::file_name(program).to_lowercase();
    file.starts_with("unins")
}

/// The app that is still installed whose name a program in the app's own folder has, or a
/// folder there that it is in, or whose name what starts it begins with. Many apps don't say
/// where they are.
fn listed_in(
    s: &Scan,
    rec: &AppRecord,
    there: &[&RecordItem],
    program: &str,
    called: &[(String, String)],
) -> Option<String> {
    let mut homes = there.iter().filter(|i| is_home(i));
    let home = homes.find_map(|i| match &i.target {
        Target::Folder { path } if paths::is_within(program, path) => Some(path.as_str()),
        _ => None,
    })?;
    let mut parts = vec![Name::of(&name_from_path(program))];
    let mut at = paths::parent(program)?;
    while paths::is_within(&at, home) && paths::normalize(&at) != paths::normalize(home) {
        parts.extend(names_of_folder(paths::file_name(&at)));
        at = paths::parent(&at)?;
    }
    let own = Name::of(&clean_app_name(&rec.app.name));
    parts.retain(|p| p.key().len() >= 3 && p.likeness(&own) != Likeness::Same);
    // "Orbit Chart Service" is Orbit Chart's, and "Orbit Desk Helper" is the app's own.
    let begins = |whole: &Name, start: &Name| {
        whole.key().len() >= 2 && whole.key() == start.key()
            || start.key().len() >= 4
                && whole.key().starts_with(start.key())
                && matches!(whole.likeness(start), Likeness::Same | Likeness::Words)
    };
    // "2048" is all version.
    let cleaned = |name: &str| match clean_app_name(name) {
        n if key(&n).is_empty() => name.trim().to_string(),
        n => n,
    };
    let names = called.iter().filter(|(p, _)| p == program);
    let names: Vec<Name> = names.map(|(_, n)| Name::of(&cleaned(n))).collect();
    // "Orbit Chart" can be an app of its own, in the folder of Orbit.
    let is_others =
        |n: &Name, name: &Name| begins(n, name) && (!begins(n, &own) || name.says_more_than(&own));
    let all = s.inv.uninstall.iter().flat_map(|r| &r.items);
    let is_called = |name: &str| {
        let name = Name::of(name);
        parts.iter().any(|p| p.likeness(&name) == Likeness::Same)
            || names.iter().any(|n| is_others(n, &name))
    };
    all.map(|e| (cleaned(&e.display_name), &e.publisher))
        .find(|(name, maker)| {
            // Its shortcut is often called "Chart" when it is "Pinecone Chart".
            let short = without_maker(name, maker);
            let short = short.filter(|n| key(n).len() >= 4 && !is_generic_name(n));
            is_called(name) || short.is_some_and(is_called)
        })
        .map(|(name, _)| name)
}

/// The other app that the same setup installed and that is still there, for something that
/// doesn't say which of the two it is a part of.
fn from_the_same_setup(
    s: &Scan,
    rec: &AppRecord,
    i: &RecordItem,
    starts: &[String],
) -> Option<String> {
    if !i.evidence.iter().any(|e| e.kind.is_from_a_recording()) {
        return None;
    }
    let own = Name::of(&clean_app_name(&rec.app.name));
    let is_own = |n: &str| Name::of(n).likeness(&own) != Likeness::Different;
    let mut names = names_of_starter(s, &i.target);
    if let Target::Folder { path } | Target::RegKey { key: path, .. } = &i.target {
        names.push(paths::file_name(path).to_string());
    }
    let homes = rec.items.iter().filter(|i| is_home(i));
    let homes: Vec<String> = homes.map(|i| i.target.display()).collect();
    let in_own = |p: &String| homes.iter().any(|h| paths::is_within(p, h));
    if names.iter().any(|n| is_own(n)) || starts.iter().any(in_own) {
        return None;
    }
    let all = s.inv.uninstall.iter().flat_map(|r| &r.items);
    let there: Vec<Name> = all
        .map(|e| Name::of(&clean_app_name(&e.display_name)))
        .collect();
    let is_there = |u: &&String| {
        let name = Name::of(&clean_app_name(u));
        there.iter().any(|n| n.likeness(&name) == Likeness::Same)
    };
    let other = i.used_by.iter().find(is_there)?;
    Some(format!(
        "It may be part of {other}, which the same setup installed"
    ))
}

/// The folders in the app's own that have the name of an app that is still installed, with that
/// name. Nothing may start it at the moment, and it doesn't say where it is.
fn folders_of_others(s: &Scan, rec: &AppRecord, there: &[&RecordItem]) -> Vec<(String, String)> {
    let own = Name::of(&clean_app_name(&rec.app.name));
    let all = s.inv.uninstall.iter().flat_map(|r| &r.items);
    let mut apps: Vec<(Name, String)> = all
        .map(|e| clean_app_name(&e.display_name))
        .map(|n| (Name::of(&n), n))
        .collect();
    apps.retain(|(n, _)| n.key().len() >= 3 && n.likeness(&own) != Likeness::Same);
    let mut out = Vec::new();
    let homes = there.iter().filter(|i| is_home(i));
    for home in homes.map(|i| i.target.display()) {
        // `Zephyrnote\Orbit Sync` or `Zephyrnote\Tools\Orbit Sync`.
        let mut dirs = s.view.list_dirs(&home).unwrap_or_default();
        let deeper: Vec<DirEntry> = dirs
            .iter()
            .filter(|d| !d.is_link)
            .take(200)
            .flat_map(|d| s.view.list_dirs(&d.path).unwrap_or_default())
            .collect();
        dirs.extend(deeper);
        for d in dirs {
            let names = names_of_folder(&d.name);
            let is_its = |a: &Name| names.iter().any(|n| n.likeness(a) == Likeness::Same);
            let app = apps.iter().find(|(a, _)| is_its(a));
            out.extend(app.map(|(_, a)| (a.clone(), d.path)));
        }
    }
    out
}

/// The name of a folder, also without what an app's own name is told without: `Orbit 3.1 (x64)`.
fn names_of_folder(name: &str) -> [Name; 2] {
    [Name::of(name), Name::of(&clean_app_name(name))]
}

/// Whether a folder or a key of settings has one right below it with exactly the name of another
/// app that is installed: then it is their maker's, whatever that app says of its maker.
pub(crate) fn used_inside(s: &Scan, t: &Target, app: &str) -> Option<String> {
    let below: Vec<String> = match t {
        Target::Folder { path } => {
            let dirs = s.view.list_dirs(path).unwrap_or_default();
            let real = dirs.into_iter().filter(|d| !d.is_link);
            real.map(|d| d.name).collect()
        }
        Target::RegKey {
            hive: Hive::CurrentUser,
            key,
            ..
        } => {
            let (top, name) = key.split_once('\\')?;
            let is_settings = top.eq_ignore_ascii_case("software") && !name.contains('\\');
            is_settings.then(|| s.view.user_vendor_keys(name))?
        }
        _ => return None,
    };
    let below: Vec<Name> = below.iter().flat_map(|n| names_of_folder(n)).collect();
    let own = Name::of(&clean_app_name(app));
    let all = s.inv.uninstall.iter().flat_map(|r| &r.items);
    let mut apps = all.map(|e| clean_app_name(&e.display_name));
    let other = apps.find(|a| {
        let name = Name::of(a);
        let is_here = |b: &Name| name.likeness(b) == Likeness::Same;
        name.key().len() >= 3
            && name.likeness(&own) == Likeness::Different
            && below.iter().any(is_here)
    })?;
    Some(format!("Used by {other}"))
}

/// What people keep in the folder of a server, a tool or a game is often in a folder with one
/// of these names. An uninstaller leaves it on purpose.
const KEPT: [&str; 37] = [
    "backup",
    "backups",
    "captures",
    "databases",
    "documents",
    "downloads",
    "exports",
    "htdocs",
    "keys",
    "mods",
    "music",
    "mysql",
    "notes",
    "projects",
    "recordings",
    "repos",
    "repositories",
    "save",
    "save games",
    "saved",
    "saved games",
    "savedgames",
    "savegame",
    "savegames",
    "saves",
    "savestates",
    "screenshots",
    "sstates",
    "memcards",
    "uploads",
    "vault",
    "wallet",
    "wallets",
    "workspace",
    "worlds",
    "www",
    "wwwroot",
];

/// Folders with these names are part of many apps. What is left in them after the app's
/// uninstaller ran can be the person's.
const KEPT_WHEN_LEFT: [&str; 17] = [
    "data",
    "database",
    "db",
    "files",
    "home",
    "macros",
    "maps",
    "plugins",
    "presets",
    "profiles",
    "scripts",
    "states",
    "storage",
    "templates",
    "user",
    "user data",
    "userdata",
];

/// More than this of files that are neither settings nor a cache is no small rest.
const MUCH: u64 = 10 * 1024 * 1024;

/// Whether the person's own data may be in the app's own folder. After its uninstaller ran
/// everything that isn't plainly the app's counts.
fn may_hold_data(
    s: &Scan,
    rec: &AppRecord,
    path: &str,
    contents: &FolderFacts,
    left: bool,
) -> bool {
    /// As many folders are looked into. In more than these it can't be told.
    const MOST: usize = 5_000;
    if contents.files == 0 && contents.complete {
        return false;
    }
    let inside = &contents.inside;
    let known = inside.cache + inside.settings + inside.personal;
    if left && contents.bytes.saturating_sub(known) > MUCH {
        return true;
    }
    let own = [&*rec.app.name, &*rec.app.publisher, paths::file_name(path)];
    let own = own.map(clean_app_name);
    let holds_some = |d: &DirEntry| {
        let facts = s.view.folder_facts(&d.path);
        !facts.is_some_and(|c| c.complete && c.files == 0)
    };
    // The app itself can be back in it, as a copy that has no line in Installed apps.
    let recorded = residue_core::time::seconds(&rec.recorded_at);
    let came_later = |dir: &str, name: &str| {
        let is_program = name.to_lowercase().ends_with(".exe");
        let made = is_program.then(|| s.view.made_at(&format!(r"{dir}\{name}")));
        let made = made.flatten().map(|ms| (ms / 1000) as i64);
        made.zip(recorded).is_some_and(|(m, r)| m - r > GRACE)
    };
    let mut folders = std::collections::VecDeque::from([path.to_string()]);
    let mut looked = 0;
    while let Some(dir) = folders.pop_front() {
        looked += 1;
        if looked > MOST {
            return true;
        }
        let files = match left {
            true => s.view.list_files(&dir),
            false => Vec::new(),
        };
        if files
            .iter()
            .any(|f| !inside::is_part_of_app(f, &own) || came_later(&dir, f))
        {
            return true;
        }
        for d in s.view.list_dirs(&dir).unwrap_or_default() {
            let name = d.name.to_lowercase();
            let kept = KEPT.contains(&&*name) || left && KEPT_WHEN_LEFT.contains(&&*name);
            if kept && holds_some(&d) {
                return true;
            }
            if !d.is_link && !inside::may_be_cache(&name) {
                folders.push_back(d.path);
            }
        }
    }
    false
}

/// Files that Windows Installer put into the app's folders for other apps, which often say
/// nowhere else where they are, with the names of those apps.
fn placed_by_others(s: &Scan, rec: &AppRecord, there: &[&RecordItem]) -> Vec<(String, String)> {
    let folders: Vec<String> = there
        .iter()
        .filter_map(|i| match &i.target {
            Target::Folder { path } => Some(path.clone()),
            _ => None,
        })
        .collect();
    let lines = || s.inv.uninstall.iter().flat_map(|r| &r.items);
    let own = lines().find(|e| entry_id(e).eq_ignore_ascii_case(&rec.app.id));
    let own = own.and_then(|e| code_of(s, e));
    placed(s, &folders, &|code| {
        own.as_deref() != Some(code) && !rec.app.id.to_uppercase().ends_with(code)
    })
}

fn code_of(s: &Scan, e: &UninstallEntry) -> Option<String> {
    match way_of(s, e, None) {
        UninstallWay::Msi(code) => Some(code),
        _ => None,
    }
}

/// Protects the folders with files that Windows Installer still has for an app. Many of those
/// apps say nowhere else where they are, and Windows changes and starts these files itself.
pub(crate) fn placed_by_installed(s: &mut Scan) {
    let mut all = std::mem::take(&mut s.findings);
    let open = |f: &Finding| match &f.target {
        Target::Folder { path } if f.protected.is_none() => Some(path.clone()),
        _ => None,
    };
    let folders: Vec<String> = all.iter().filter_map(open).collect();
    let installed = placed(s, &folders, &|_| true);
    for f in all.iter_mut().filter(|f| f.protected.is_none()) {
        if let Some(why) = holds_another(s, &installed, &f.target) {
            f.protected = Some(why);
            *f = f.clone().settle();
        }
    }
    s.findings = all;
}

/// The files that Windows Installer has in these folders for the products it knows, of those
/// that `wanted` says yes to, with the names of their apps.
fn placed(s: &Scan, folders: &[String], wanted: &dyn Fn(&str) -> bool) -> Vec<(String, String)> {
    if folders.is_empty() {
        return Vec::new();
    }
    let known = msi_codes(s);
    let lines = || s.inv.uninstall.iter().flat_map(|r| &r.items);
    let mut names = std::collections::HashMap::new();
    for e in lines() {
        if let Some(code) = code_of(s, e) {
            names.entry(code).or_insert(e.display_name.clone());
        }
    }
    let mut out = s.view.msi_files_in(folders);
    out.retain(|(code, _)| wanted(code) && known.as_ref().is_none_or(|k| k.contains(code)));
    out.into_iter()
        .map(|(code, file)| {
            let name = names.get(&code).map(|n| clean_app_name(n));
            let name = name.filter(|n| !n.is_empty());
            (name.unwrap_or_else(|| "another app".into()), file)
        })
        .collect()
}

fn holds_another(s: &Scan, installed: &[(String, String)], t: &Target) -> Option<String> {
    let Target::Folder { path } = t else {
        return None;
    };
    let there = |f: &str| s.view.path_state(f) != PathState::Missing;
    let mut inside = installed
        .iter()
        .filter(|(_, f)| paths::is_within(f, path) && there(f));
    let (name, _) = inside.next()?;
    Some(format!("Part of {name}, which is installed"))
}

/// Whether this is the app's own code for Windows Installer.
fn is_product_of(rec: &AppRecord, code: &str) -> bool {
    !code.is_empty() && rec.app.id.to_uppercase().ends_with(&code.to_uppercase())
}

/// Whether an entry that started a program of the app starts something else by now, or
/// something that can't be told and doesn't name the app's folder.
fn starts_another(s: &Scan, rec: &AppRecord, i: &RecordItem, now: &Started) -> Option<String> {
    let starts = &now.programs;
    let mut why = i.evidence.iter();
    let said = why.find(|e| e.kind == EvidenceKind::StartsAppProgram);
    // Any program can have written such a record. Then it doesn't say whose a service is.
    let is_entry = matches!(
        i.target,
        Target::Service { .. } | Target::Task { .. } | Target::RegValue { .. }
    );
    let said = match (said, i.doubted) {
        (Some(said), false) => said.detail.to_lowercase(),
        (_, true) if is_entry => String::new(),
        (Some(said), true) => said.detail.to_lowercase(),
        (None, _) => return None,
    };
    let is_open = |t: &Target| protect::check(t, &s.config.roots).is_none();
    let folders = rec.items.iter().filter_map(|i| match &i.target {
        Target::Folder { path } if is_open(&i.target) => Some(path.as_str()),
        _ => None,
    });
    let folders: Vec<&str> = folders.collect();
    let of_app = |p: &String| {
        said.contains(&p.to_lowercase())
            || folders.iter().any(|f| paths::is_within(p, f))
            || rec
                .programs
                .iter()
                .any(|q| paths::normalize(q) == paths::normalize(p))
    };
    let names_app = |c: &String| {
        let c = c.to_lowercase();
        is_product_of(rec, &c)
            || folders
                .iter()
                .any(|f| c.contains(&f.trim_end_matches('\\').to_lowercase()))
    };
    let is_value = matches!(i.target, Target::RegValue { .. });
    let says_nothing = i.doubted && !is_value && starts.is_empty() && now.unknown.is_empty();
    if says_nothing || now.unknown.iter().any(|c| !names_app(c)) {
        return Some("Residue can't tell what it starts now".into());
    }
    (!starts.is_empty() && !starts.iter().any(of_app))
        .then(|| format!("It starts {} now, which isn't the app's", starts[0]))
}

/// A folder or key that holds others of the list, such as the maker's with the app's in it,
/// is what they are together: it stays when one of them stays, and it is only possible when
/// one of them is. What goes with it has no line of its own.
fn one_line_each(mut all: Vec<Finding>) -> Vec<Finding> {
    // Worked out once: there can be thousands.
    let places: Vec<Option<String>> = all.iter().map(|f| place_of(&f.target)).collect();
    let held_by = |outer: &Option<String>| {
        let Some(outer) = outer else {
            return Vec::new();
        };
        let is_inside = |inner: &Option<String>| {
            let below = inner
                .as_ref()
                .and_then(|i| i.strip_prefix(outer.trim_end_matches('\\')));
            below.is_some_and(|rest| rest.starts_with('\\'))
        };
        let all = places.iter().enumerate();
        all.filter(|(_, p)| is_inside(p)).map(|(n, _)| n).collect()
    };
    let inside: Vec<Vec<usize>> = places.iter().map(held_by).collect();
    let mut gone = vec![false; all.len()];
    for (n, held) in inside.iter().enumerate() {
        if held.is_empty() {
            continue;
        }
        let why = held.iter().find_map(|o| all[*o].protected.clone());
        let doubtful = held.iter().any(|o| all[*o].class == EvidenceClass::Weak);
        let f = &mut all[n];
        f.protected = f.protected.take().or(why);
        if doubtful {
            f.class = EvidenceClass::Weak;
        }
        *f = f.clone().settle();
        if f.protected.is_none() && f.view_only.is_none() {
            held.iter().for_each(|o| gone[*o] = true);
        }
    }
    let mut gone = gone.into_iter();
    all.retain(|_| !gone.next().unwrap_or(false));
    all
}

/// Where a folder or a key is, in a form that begins like the ones of everything that goes
/// along when it is moved.
fn place_of(t: &Target) -> Option<String> {
    match t {
        Target::Folder { path } => Some(paths::normalize(path)),
        Target::RegKey { hive, view, key } => {
            Some(format!("{hive:?}|{view:?}|{}", paths::normalize(key)))
        }
        _ => None,
    }
}

/// [`leftovers`] as a report, for the check right before a removal.
pub fn report(view: &dyn SystemView, config: &ScanConfig, rec: &AppRecord) -> Report {
    Report {
        schema_version: SCHEMA_VERSION,
        tool_version: residue_core::channel::version(),
        channel: residue_core::channel::Channel::current(),
        scanned_at: residue_core::time::rfc3339(std::time::SystemTime::now()),
        machine: MachineInfo {
            os: view.os_description(),
            elevated: view.is_elevated(),
        },
        coverage: Vec::new(),
        findings: leftovers(view, config, rec),
    }
}

/// How much of an app's own folders is gone since the record: (then, now).
pub fn freed(view: &dyn SystemView, rec: &AppRecord) -> (u64, u64) {
    rec.items.iter().fold((0, 0), |(then, now), i| {
        let Target::Folder { path } = &i.target else {
            return (then, now);
        };
        let was = i.contents.as_ref().map_or(0, |c| c.bytes);
        let is = match view.path_state(path) {
            PathState::Exists => view.folder_facts(path).map_or(0, |c| c.bytes),
            _ => 0,
        };
        (then + was, now + is)
    })
}

fn present(s: &Scan, i: &RecordItem) -> bool {
    let key_there = |hive: Hive, view: RegView, key: &str| {
        let t = Target::RegKey {
            hive,
            view,
            key: key.into(),
        };
        let same = |h: Hive, v: RegView, k: &str| {
            same_target(
                &t,
                &Target::RegKey {
                    hive: h,
                    view: v,
                    key: k.into(),
                },
            )
        };
        if hive == Hive::CurrentUser && is_settings(key) {
            let parts: Vec<&str> = key.split('\\').collect();
            let there = match parts.as_slice() {
                [_, k] => s
                    .view
                    .user_software_keys()
                    .is_ok_and(|l| l.iter().any(|x| x.eq_ignore_ascii_case(k))),
                [_, v, k] => s
                    .view
                    .user_vendor_keys(v)
                    .iter()
                    .any(|x| x.eq_ignore_ascii_case(k)),
                _ => false,
            };
            return there;
        }
        s.inv
            .uninstall
            .iter()
            .flat_map(|r| &r.items)
            .any(|e| e.hive.zip(e.view).is_some_and(|(h, v)| same(h, v, &e.key)))
            || s.inv
                .app_paths
                .iter()
                .flat_map(|r| &r.items)
                .any(|e| same(e.hive, e.view, &e.key))
            || s.inv
                .open_with
                .iter()
                .flat_map(|r| &r.items)
                .any(|e| same(e.hive, e.view, &e.key))
            || s.inv
                .file_types
                .iter()
                .flat_map(|r| &r.items)
                .any(|e| same(Hive::CurrentUser, RegView::Native64, &e.key))
            // Other keys are only on a record when an installer made them.
            || s.view.key_exists(hive, key) == Some(true)
    };
    match &i.target {
        Target::Folder { path } | Target::File { path } | Target::Shortcut { path } => {
            s.view.path_state(path) == PathState::Exists
        }
        Target::RegKey { hive, view, key } => key_there(*hive, *view, key),
        t @ Target::RegValue {
            hive, key, name, ..
        } if protect::trace(t).is_some() || protect::is_firewall_rule(*hive, key, name) => {
            s.view.value_exists(*hive, key, name) == Some(true)
        }
        t @ Target::RegValue { .. } => {
            let same = |hive, view, key: &str, name: &str| {
                let (key, name) = (key.to_string(), name.to_string());
                same_target(
                    t,
                    &Target::RegValue {
                        hive,
                        view,
                        key,
                        name,
                    },
                )
            };
            let mut run = s.inv.run.iter().flat_map(|r| &r.items);
            let mut fonts = s.inv.fonts.iter().flat_map(|r| &r.items);
            let mut shared = s.inv.shared.iter().flat_map(|r| &r.items);
            run.any(|v| same(v.hive, v.view, &v.key, &v.name))
                || fonts.any(|v| same(v.hive, v.view, &v.key, &v.name))
                || shared.any(|v| same(v.hive, v.view, &v.key, &v.path))
        }
        Target::Service { name } => s
            .inv
            .services
            .iter()
            .flat_map(|r| &r.items)
            .any(|v| v.name.eq_ignore_ascii_case(name)),
        Target::Task { path } => s
            .inv
            .tasks
            .iter()
            .flat_map(|r| &r.items)
            .any(|v| v.path.eq_ignore_ascii_case(path)),
    }
}

/// An empty folder of the app: sure, or only likely.
fn if_sure(sure: bool) -> (EvidenceClass, u8) {
    match sure {
        true => (EvidenceClass::Proof, 90),
        false => (EvidenceClass::Strong, 75),
    }
}

/// Whether an app that one person installed for themselves claims something of everyone's.
/// Any program of theirs can write such a line in Installed apps, about any folder.
pub(crate) fn reaches_others(s: &Scan, rec: &AppRecord, t: &Target, starts: &[String]) -> bool {
    let profile = s.view.env("USERPROFILE").unwrap_or_default();
    let own = |p: &str| !profile.is_empty() && paths::is_within(p, &profile);
    // The launchers keep their lists where any program can write.
    let anyones = matches!(rec.app.source, AppSource::Steam | AppSource::Epic);
    if rec.app.all_users && !anyones || rec.app.source == AppSource::Store {
        return false;
    }
    match t {
        Target::Folder { path } | Target::File { path } => !own(path),
        Target::RegKey { hive, .. } | Target::RegValue { hive, .. }
            if *hive == Hive::CurrentUser =>
        {
            false
        }
        Target::Shortcut { path } if own(path) => false,
        _ => starts.is_empty() || !starts.iter().all(|p| own(p)),
    }
}

#[allow(clippy::too_many_arguments)]
fn finding(
    s: &Scan,
    rec: &AppRecord,
    i: &RecordItem,
    others: &crate::unclaimed::Alive,
    traces: &Traces,
    without_uninstaller: bool,
    may_be_sure: bool,
) -> Option<Finding> {
    let app = &rec.app.name;
    let has = |k: EvidenceKind| i.evidence.iter().any(|e| e.kind == k);
    // For a folder: the contents read now, or what the record saw before removal when the scan
    // did not measure it this time. A folder the scan meant to measure but could not read now
    // keeps the record's older view only for display and the "holds data" check; it is never
    // counted as sure below, so an unreadable folder is never Safe to remove.
    let (contents, readable) = match &i.target {
        Target::Folder { path } => {
            let live = s.facts(path);
            let readable = live.is_some() || !s.wants_measured(path);
            (live.or_else(|| i.contents.clone()), readable)
        }
        _ => (None, true),
    };
    let personal = contents.as_ref().map_or(0, |c| c.personal);
    let is_trace = has(EvidenceKind::PointsToApp) || has(EvidenceKind::NamedAfterProgram);
    let starts = has(EvidenceKind::StartsAppProgram);
    let (class, verdict) = match &i.target {
        Target::Folder { .. } => {
            // A recording alone can be wrong, so it is never enough.
            let home = has(EvidenceKind::InstallFolder);
            let kept = home
                && contents.as_ref().is_none_or(|c| {
                    may_hold_data(s, rec, &i.target.display(), c, !without_uninstaller)
                });
            let whose = says_whose(s, rec, &i.target.display());
            let is_folder = matches!(i.target, Target::Folder { .. });
            let whole = contents.as_ref().map_or(!is_folder, |c| c.complete);
            let sure = personal == 0 && home && !kept && whose && whole && readable;
            let text = match (home, personal) {
                (true, 0) if !whose => format!(
                    "{app} was installed in this folder. Its name doesn't say so, so other apps may use it too."
                ),
                (true, 0) if kept && !without_uninstaller => format!(
                    "{app} was installed in this folder. What its uninstaller left in it may be your own data."
                ),
                (true, 0) if !kept => format!("{app} was installed in this folder."),
                (true, _) => format!(
                    "{app} was installed in this folder. It holds files that may be your own."
                ),
                (false, 0) if in_temp(s, &i.target) => format!("Temporary files of {app}."),
                (false, 0) => {
                    format!("Settings and data of {app}. Keep it if you plan to reinstall the app.")
                }
                (false, _) => {
                    format!("Settings and data of {app}. It holds files that may be your own.")
                }
            };
            (
                if sure {
                    EvidenceClass::Proof
                } else {
                    EvidenceClass::Strong
                },
                text,
            )
        }
        t if protect::trace(t) == Some(Trace::SettingsForAll) || (is_trace && !starts) => {
            (EvidenceClass::Strong, words_for_trace(t, app))
        }
        Target::RegKey { key, .. } if is_settings(key) => (
            EvidenceClass::Strong,
            format!("Settings of {app}. Keep them if you plan to reinstall the app."),
        ),
        // Other apps can use these too, so they are never sure.
        Target::RegKey { hive, key, .. } if protect::class_part(*hive, key).is_some() => (
            EvidenceClass::Strong,
            crate::classes::words(*hive, key, app),
        ),
        // The app's own line goes only when no uninstaller could take it out.
        Target::RegKey { .. } if has(EvidenceKind::UninstallEntry) => {
            if !without_uninstaller {
                return None;
            }
            (
                EvidenceClass::Proof,
                "The app's line in Installed apps.".into(),
            )
        }
        Target::File { .. } => (EvidenceClass::Strong, format!("Installed with {app}.")),
        // Only a recording says so.
        _ if !starts => (
            EvidenceClass::Strong,
            format!("Added while {app} was installed."),
        ),
        _ => (
            EvidenceClass::Proof,
            match without_uninstaller {
                true => format!("Starts a program of {app}."),
                false => format!("Starts a program of {app}, which was uninstalled."),
            },
        ),
    };
    let mut evidence = i.evidence.clone();
    if !without_uninstaller {
        evidence.insert(
            0,
            Evidence::new(
                EvidenceKind::LeftByUninstall,
                format!("Still here after {app} was uninstalled"),
            ),
        );
    }
    let mut in_apps_key = true;
    let settings = match &i.target {
        t @ Target::RegKey { hive, key, .. }
            if protect::trace(t) == Some(Trace::SettingsForAll) =>
        {
            in_apps_key = is_apps_key(s, rec, *hive, key);
            Some((*hive, key.clone()))
        }
        t => settings_behind(s, t),
    };
    let points = settings.map_or(Points::Nowhere, |(hive, key)| {
        traces.points(s, others, hive, &key)
    });
    let names_app = matches!(points, Points::Own(_));
    let with_windows = points == Points::Windows;
    let user = user_of(s, others, rec, i);
    // Under the name of its maker or of something else, others can have added theirs.
    let is_apps = in_apps_key || matches!(user, User::Nobody(_));
    let (used, similar, class, verdict) = match (points, user) {
        (Points::Other(other), _) => {
            let why = format!("Points to the folder of {other}");
            (Some(why), None, class, verdict)
        }
        // What names the app's own folder is the app's, whatever has a name like it.
        (Points::Own(path), _) if is_apps => {
            let why = format!("Names {path}, where {app} was");
            let e = Evidence::new(EvidenceKind::PointsToApp, why);
            (None, Some(e), class, verdict)
        }
        (_, User::Is(claim)) => (Some(why_used(&claim)), None, class, verdict),
        (_, User::May(e)) => {
            let verdict = format!(
                "Settings and data of {app}, which another app may use too. Keep it if you aren't sure."
            );
            (None, Some(e), EvidenceClass::Weak, verdict)
        }
        // Told apart by its name alone, so the person decides.
        (_, User::Nobody(Some(e))) if class == EvidenceClass::Proof => {
            (None, Some(e), EvidenceClass::Strong, verdict)
        }
        (_, User::Nobody(e)) => (None, e, class, verdict),
    };
    evidence.extend(similar);
    let (class, verdict) = if only_begins_like(rec, i) {
        for e in &mut evidence {
            if e.kind == EvidenceKind::NamedAfterApp {
                e.detail = "Its name begins with that of the app or one of its programs".into();
            }
        }
        let verdict = format!("It has a longer name than {app}, so it may belong to another app.");
        (EvidenceClass::Weak, verdict)
    } else {
        (class, verdict)
    };
    let (class, verdict) = if class != EvidenceClass::Weak
        && only_recorded_here(s, traces.own(s, rec), i)
    {
        let verdict = format!(
            "Made while {app} was installed or opened. Its name doesn't say whose it is, so other apps may use it too. Keep it if you aren't sure."
        );
        (EvidenceClass::Weak, verdict)
    } else {
        (class, verdict)
    };
    let doubtful = match &i.target {
        Target::Folder { path } if used.is_none() => {
            // What a recording knows is as old as the installation.
            let name = clean_app_name(app);
            let is_its = |o: &&residue_core::history::Owned| o.app == *app || o.app == name;
            // As in the unclaimed path, an unsealed history is only a hint: a program of the
            // person's must not be able to move a folder's verdict by forging when its app was
            // last here.
            let owner = s
                .config
                .history
                .owner_of(path)
                .filter(|_| s.config.history.trusted)
                .filter(is_its);
            // When no sealed history says when the app was last here, fall back to when
            // Residue made the recording, which is sealed, rather than to nothing: otherwise a
            // forged history (or none) would leave a later write unnoticed.
            let seen = match rec.origin {
                RecordOrigin::BeforeUninstall => Some(rec.recorded_at.clone()),
                RecordOrigin::InstallRecording => {
                    Some(owner.map_or_else(|| rec.recorded_at.clone(), |o| o.seen()))
                }
            };
            still_used(s, path, contents.as_ref(), app, seen.as_deref())
        }
        _ => None,
    };
    let class = match class {
        EvidenceClass::Proof if !may_be_sure => EvidenceClass::Strong,
        c => c,
    };
    let (class, verdict) = match doubtful {
        Some(e) => {
            evidence.push(e);
            (EvidenceClass::Weak, doubt(app))
        }
        None => (class, verdict),
    };
    let score = match class {
        EvidenceClass::Proof => 95,
        EvidenceClass::Strong => 75,
        EvidenceClass::Weak => 45,
    };
    let mut f = Finding::new(
        i.target.clone(),
        app.clone(),
        class,
        score,
        evidence,
        verdict,
    );
    f.size_bytes = contents.as_ref().filter(|c| c.complete).map(|c| c.bytes);
    f.contents = contents;
    // Who uses it now counts, not who did when the record was made.
    f.protected = protect::check_named(&f.target, &s.config.roots)
        .or_else(|| crate::classes::only_recorded(i))
        .or(used)
        .or_else(|| traces.outdated(s, others, i));
    if f.protected.is_none()
        && protect::trace(&f.target) == Some(Trace::SettingsForAll)
        && !names_app
    {
        f.view_only = Some(match with_windows {
            true => "It names files of Windows too, so it can only be viewed.".into(),
            false => "Only its name says whose it is, so it can only be viewed.".into(),
        });
    }
    Some(f.settle())
}

fn in_temp(s: &Scan, t: &Target) -> bool {
    let temp = s.view.env("LOCALAPPDATA").map(|l| format!(r"{l}\Temp"));
    matches!((t, temp), (Target::Folder { path }, Some(temp)) if paths::is_within(path, &temp))
}

/// The folders of a record, for a check that measures nothing else.
pub fn folders(rec: &AppRecord) -> Vec<String> {
    rec.items
        .iter()
        .filter_map(|i| match &i.target {
            Target::Folder { path } => Some(path.clone()),
            _ => None,
        })
        .collect()
}
