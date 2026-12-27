//! What an app left behind: the things on its record that are still there.
//!
//! Nothing is guessed here. Something that is not on the record is not shown,
//! and something another installed app uses is shown as protected.

use residue_core::app::*;
use residue_core::system::*;
use residue_core::*;

use crate::apps::{
    any_installed, empty_menu_folders, empty_parents, guests, is_settings, list, only_begins_like,
    points_here, programs_of, settings_of, shared_by_name, still_only_its, who_uses, why_held,
    Points,
};
use crate::unclaimed::{alive, doubt, still_used, Who};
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
    let app = &rec.app.name;
    let guests = guests(&s, rec);
    let starts: Vec<Vec<String>> = there.iter().map(|i| programs_of(&s, &i.target)).collect();
    s.inv.forget(rec, &guests);
    s.without = Some(rec);
    let others = alive(&s);
    let mut found: Vec<(Finding, Vec<String>)> = Vec::new();
    for (i, starts) in there.into_iter().zip(starts) {
        let Some(mut f) = finding(&s, rec, i, &others, without_uninstaller) else {
            continue;
        };
        let guest = guests.iter().find_map(|g| g.claims(&i.target, &starts));
        if let Some(why) = guest.or_else(|| shared_by_name(&s, i)) {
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
            f = f.settle();
        }
        out.push(f);
    }
    for (path, contents) in empty_menu_folders(&s, rec) {
        let mut f = Finding::new(
            Target::Folder { path },
            app.clone(),
            EvidenceClass::Proof,
            90,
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
    for (path, contents) in empty_parents(&s, rec, &others) {
        let mut f = Finding::new(
            Target::Folder { path },
            app.clone(),
            EvidenceClass::Proof,
            90,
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
            if protect::trace(t).is_some()
                || matches!(t, Target::RegValue { hive, key, name, .. } if protect::is_firewall_rule(*hive, key, name))
            {
                let Target::RegValue {
                    hive, key, name, ..
                } = t
                else {
                    return false;
                };
                return s.view.value_exists(*hive, key, name) == Some(true);
            }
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

fn finding(
    s: &Scan,
    rec: &AppRecord,
    i: &RecordItem,
    others: &crate::unclaimed::Alive,
    without_uninstaller: bool,
) -> Option<Finding> {
    let app = &rec.app.name;
    let has = |k: EvidenceKind| i.evidence.iter().any(|e| e.kind == k);
    let contents = match &i.target {
        Target::Folder { path } => s.facts(path).or_else(|| i.contents.clone()),
        _ => None,
    };
    let personal = contents.as_ref().map_or(0, |c| c.personal);
    let (class, verdict) = match &i.target {
        Target::Folder { .. } => {
            // A recording alone can be wrong, so it is never enough.
            let sure = personal == 0 && has(EvidenceKind::InstallFolder);
            let text = match (has(EvidenceKind::InstallFolder), personal) {
                (true, 0) => format!("{app} was installed in this folder."),
                (true, _) => format!(
                    "{app} was installed in this folder. It holds files that may be your own."
                ),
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
        Target::RegKey { hive, key, .. } if settings_of(*hive, key) => (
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
        _ if has(EvidenceKind::PointsToApp) || has(EvidenceKind::NamedAfterProgram) => (
            EvidenceClass::Strong,
            format!("Windows keeps it about {app}, which was uninstalled."),
        ),
        // Only a recording says so.
        _ if !has(EvidenceKind::StartsAppProgram) => (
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
    let points = match &i.target {
        Target::RegKey { hive, key, .. } if settings_of(*hive, key) => {
            points_here(s, others, rec, &i.target)
        }
        _ => Points::Nowhere,
    };
    let made = has(EvidenceKind::CreatedDuringInstall);
    // Told apart by its name alone, so the person decides.
    let (used, similar, in_doubt) = match (&points, who_uses(s, others, rec, i)) {
        (Points::Other(a), _) => (Some(format!("Points to the folder of {a}")), None, false),
        // What names the app's own folder is the app's, whatever else has such a name.
        (Points::Own(p), _) => {
            let e = Evidence::new(
                EvidenceKind::PointsToApp,
                format!("Names {p}, where {app} was"),
            );
            (None, Some(e), false)
        }
        (_, Who::Held(c)) => (Some(why_held(&c)), None, false),
        (_, Who::Doubt(e)) => (None, Some(e), true),
        (_, Who::Free(e)) => (None, e, false),
    };
    // Settings for everyone with only the right name: shown, and not offered.
    let used = match &i.target {
        Target::RegKey {
            hive: Hive::LocalMachine,
            key,
            ..
        } if used.is_none()
            && settings_of(Hive::LocalMachine, key)
            && !made
            && !matches!(points, Points::Own(_)) =>
        {
            Some("Only its name says whose it is".to_string())
        }
        _ => used,
    };
    let used = used.or_else(|| still_only_its(s, others, i));
    let alike = similar
        .as_ref()
        .is_some_and(|e| e.kind == EvidenceKind::SimilarName);
    let class = match class {
        _ if in_doubt => EvidenceClass::Weak,
        EvidenceClass::Proof if alike => EvidenceClass::Strong,
        c => c,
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
    } else if in_doubt {
        let verdict = format!("It has the name of {app}, but another app here has a similar one. Look inside before you move it.");
        (EvidenceClass::Weak, verdict)
    } else {
        (class, verdict)
    };
    let doubtful = match &i.target {
        Target::Folder { path } if used.is_none() => {
            // What a recording knows is as old as the installation.
            let owner = s.config.history.owner_of(path).filter(|o| o.app == *app);
            let seen = match rec.origin {
                RecordOrigin::BeforeUninstall => Some(rec.recorded_at.clone()),
                RecordOrigin::InstallRecording => owner.map(|o| o.seen()),
            };
            still_used(s, path, contents.as_ref(), app, seen.as_deref())
        }
        _ => None,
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
    f.protected = protect::check(&f.target, &s.config.roots)
        .or_else(|| crate::classes::only_recorded(i))
        .or(used);
    Some(f.settle())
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
