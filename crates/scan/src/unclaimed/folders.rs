//! Folders in Program Files, ProgramData and AppData that nothing claims.

use residue_core::*;

use super::alive::{key, may_be_in_use, Alive, Claim};
use super::still_used::{doubt, open_now, still_used};
use super::{
    age, idle_days, in_appdata, is_recent, is_system_dir, left_alone_by_name, places, set_contents,
};
use crate::known::{self, KnownApp, Place, Signs};
use crate::Scan;

/// Checks the folders in every root, moving the progress from 62% to 92%.
pub(super) fn folders(s: &mut Scan, alive: &Alive, progress: &dyn Fn(f32, &str)) {
    let now = residue_core::time::rfc3339(std::time::SystemTime::now());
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
                    s.history.record(&d.path, &app, &now, loose);
                    of_a_used_maker(s, alive, place, &d);
                }
                Some(_) => of_a_used_maker(s, alive, place, &d),
                None => unclaimed_folder(s, alive, place, d, &now),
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
    let text = if sign.starts_with('%') {
        format!("The program folder that {app} has while it is installed no longer exists: {sign}")
    } else {
        format!("The settings that {app} has while it is installed no longer exist: {sign}")
    };
    Evidence::new(EvidenceKind::KnownAppGone, text)
}

/// A folder that nothing claims.
fn unclaimed_folder(
    s: &mut Scan,
    alive: &Alive,
    place: Place,
    d: residue_core::system::DirEntry,
    now: &str,
) {
    let told = told(s, alive, place, &d.name, &d.path);
    if let Told::Used(by) = told {
        if let Some(app) = by {
            s.history.record(&d.path, &app, now, false);
        }
        return;
    }
    let owner = s
        .config
        .history
        .owner_of(&d.path)
        // A program of the person's can write the history file, so an unsealed one is only a
        // hint: it never raises a folder's verdict.
        .filter(|_| s.config.history.trusted)
        // An app whose line can't be read isn't gone.
        .filter(|_| s.inv.uninstall.as_ref().is_ok_and(|r| r.errors.is_empty()))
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
    let days = idle_days(s, facts.as_ref(), &d.path);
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
    // Whose it was says nothing about who uses it now.
    let since = match owner {
        Some(o) => still_used(s, &d.path, facts.as_ref(), &o.app, Some(&o.seen())),
        None if class == EvidenceClass::Strong => open_now(s, &d.path, facts.as_ref()),
        None => None,
    };
    if let Some(e) = since {
        class = EvidenceClass::Weak;
        score = 40;
        verdict = doubt(&app_guess);
        evidence.push(e);
    } else if let Some(e) = age(days) {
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
        let days = idle_days(s, facts.as_ref(), &d.path);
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
