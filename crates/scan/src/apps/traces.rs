//! What names a removed app's folder, or its program's file, somewhere in Windows.
//!
//! A full path into the folder that the app's own entry named is the best proof of whose
//! something is: better than any name. A program's file name is one only while nothing
//! else here has a program of that name.

use residue_core::app::*;
use residue_core::names::{clean_app_name, clean_publisher, is_generic_name, Likeness, Name};
use residue_core::paths::{expand_env, file_name, is_drive_absolute, is_within, normalize, parent};
use residue_core::protect::{self, class_part, ClassPart, Trace, FIREWALL_RULES};
use residue_core::*;

use crate::unclaimed::{key, Alive};
use crate::Scan;

fn item(target: Target, kind: EvidenceKind, why: String) -> RecordItem {
    RecordItem {
        target,
        evidence: vec![Evidence::new(kind, why)],
        used_by: vec![],
        contents: None,
    }
}

/// The folder that the app's own entry says it was installed in.
fn homes(rec: &AppRecord) -> Vec<&str> {
    let own = |i: &&RecordItem| {
        let mut all = i.evidence.iter();
        all.any(|e| e.kind == EvidenceKind::InstallFolder)
    };
    let mine = rec.items.iter().filter(own);
    mine.filter_map(|i| match &i.target {
        Target::Folder { path } => Some(path.as_str()),
        _ => None,
    })
    .collect()
}

/// Adds what names the app's folder or program, while the app is still installed.
pub(super) fn record(s: &Scan, rec: &mut AppRecord) {
    let homes: Vec<String> = homes(rec).into_iter().map(str::to_string).collect();
    if homes.is_empty() {
        return;
    }
    let inside = |p: &str| {
        homes
            .iter()
            .any(|h| is_within(p, h) && normalize(p) != normalize(h))
    };
    let names = |p: &str| format!("Names {p}, which belongs to the app");
    let mut found = Vec::new();
    for n in s.view.named_files() {
        if !n.files.is_empty() && n.files.iter().all(|f| inside(f)) {
            let why = names(&n.files[0]);
            found.push(item(n.target, EvidenceKind::PointsToApp, why));
        }
    }
    for d in s.inv.shared.iter().flat_map(|r| &r.items) {
        if inside(&d.path) {
            let t = Target::RegValue {
                hive: d.hive,
                view: d.view,
                key: d.key.clone(),
                name: d.path.clone(),
            };
            found.push(item(t, EvidenceKind::PointsToApp, names(&d.path)));
        }
    }
    for r in s.view.firewall_rules().iter().flat_map(|r| &r.items) {
        let Some(app) = crate::links::program_of(&r.text) else {
            continue;
        };
        let app = expand_env(app, &|n| s.view.env(n));
        if inside(&app) {
            let t = Target::RegValue {
                hive: Hive::LocalMachine,
                view: RegView::Native64,
                key: FIREWALL_RULES.into(),
                name: r.id.clone(),
            };
            found.push(item(t, EvidenceKind::PointsToApp, names(&app)));
        }
    }
    // File extensions that only the app's own file types open.
    let types: Vec<String> = rec
        .items
        .iter()
        .filter_map(|i| match &i.target {
            Target::RegKey { hive, key, .. } => {
                let user = *hive == Hive::CurrentUser
                    && normalize(key).starts_with(r"software\classes\")
                    && parent(&normalize(key)).is_some_and(|p| p == r"software\classes");
                (user || class_part(*hive, key) == Some(ClassPart::FileType))
                    .then(|| file_name(key).to_lowercase())
            }
            _ => None,
        })
        .collect();
    let all = match types.is_empty() {
        true => Vec::new(),
        false => s.view.extensions(),
    };
    for e in &all {
        let own = |t: &String| types.contains(&t.to_lowercase());
        // The same extension in the other place has to be the app's as well.
        let mut same = all
            .iter()
            .filter(|o| file_name(&o.key).eq_ignore_ascii_case(file_name(&e.key)));
        if !e.types.is_empty() && same.all(|o| !o.more && o.types.iter().all(own)) {
            let t = Target::RegKey {
                hive: e.hive,
                view: e.view,
                key: e.key.clone(),
            };
            let why = format!("Only {} opens it, a file type of the app", e.types[0]);
            found.push(item(t, EvidenceKind::PointsToApp, why));
        }
    }
    // Named after the file of its program.
    let mut programs: Vec<String> = homes.iter().flat_map(|h| s.view.list_files(h)).collect();
    programs.retain(|f| {
        let l = f.to_lowercase();
        l.strip_suffix(".exe").is_some_and(|n| !is_generic_name(n))
    });
    let dumps = s
        .view
        .env("LOCALAPPDATA")
        .map(|l| format!(r"{l}\CrashDumps"));
    let dumped = dumps.iter().flat_map(|d| s.view.list_files(d));
    let dumped: Vec<String> = dumped.collect();
    for exe in &programs {
        let stem = &exe[..exe.len() - 4];
        let why = format!("Is named after {exe}, a program of the app");
        for (key, view) in [
            (
                format!(r"SOFTWARE\Classes\Applications\{exe}"),
                RegView::Native64,
            ),
            (
                format!(r"SOFTWARE\Microsoft\Windows\Windows Error Reporting\LocalDumps\{exe}"),
                RegView::Native64,
            ),
            (
                format!(r"SOFTWARE\Microsoft\Tracing\{stem}_RASAPI32"),
                RegView::Native64,
            ),
            (
                format!(r"SOFTWARE\Microsoft\Tracing\{stem}_RASMANCS"),
                RegView::Native64,
            ),
            (
                format!(r"SOFTWARE\WOW6432Node\Microsoft\Tracing\{stem}_RASAPI32"),
                RegView::Wow32,
            ),
            (
                format!(r"SOFTWARE\WOW6432Node\Microsoft\Tracing\{stem}_RASMANCS"),
                RegView::Wow32,
            ),
        ] {
            if s.view.key_exists(Hive::LocalMachine, &key) == Some(true) {
                let t = Target::RegKey {
                    hive: Hive::LocalMachine,
                    view,
                    key,
                };
                found.push(item(t, EvidenceKind::NamedAfterProgram, why.clone()));
            }
        }
        for (f, d) in dumped.iter().zip(std::iter::repeat(dumps.as_ref())) {
            let own = f.to_lowercase();
            let number = own
                .strip_prefix(&format!("{}.", exe.to_lowercase()))
                .and_then(|r| r.strip_suffix(".dmp"));
            if number.is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())) {
                let path = format!(r"{}\{f}", d.map_or("", String::as_str));
                let t = Target::File { path };
                found.push(item(t, EvidenceKind::NamedAfterProgram, why.clone()));
            }
        }
    }
    for i in found {
        rec.add(i);
    }
}

/// The app's settings for everyone and what lists it as a default app. Looked for before
/// the uninstall and again after it.
pub(super) fn registered(s: &Scan, rec: &mut AppRecord) {
    let app = Name::of(&clean_app_name(&rec.app.name));
    let maker = key(&clean_publisher(&rec.app.publisher));
    let mut found = Vec::new();
    for r in s.view.registered_apps() {
        // `SOFTWARE\Quillmark Labs\Zephyrnote\Capabilities`
        let points = normalize(&r.points);
        let parts: Vec<&str> = points
            .split('\\')
            .filter(|p| !p.is_empty() && *p != "wow6432node")
            .collect();
        let same = |n: &str| Name::of(n).likeness(&app) == Likeness::Same;
        let own = match parts.as_slice() {
            ["software", a, _, ..] if same(a) => true,
            ["software", m, a, ..] => maker.len() >= 3 && key(m) == maker && same(a),
            _ => false,
        };
        if own {
            let why = format!("Points to {}, the settings of the app", r.points);
            let t = Target::RegValue {
                hive: r.hive,
                view: r.view,
                key: r.key,
                name: r.name,
            };
            found.push(item(t, EvidenceKind::PointsToApp, why));
        }
    }
    for i in found {
        rec.add(i);
    }
}

/// What the texts in a settings key say about whose it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Points {
    /// To the app's own folder and to no other app's.
    Own(String),
    /// To the folder of this installed app.
    Other(String),
    Nowhere,
}

/// Which folders a settings key names.
pub(crate) fn points_here(s: &Scan, others: &Alive, rec: &AppRecord, t: &Target) -> Points {
    let Target::RegKey { hive, key, .. } = t else {
        return Points::Nowhere;
    };
    let Some(texts) = s.view.key_texts(*hive, key) else {
        return Points::Nowhere;
    };
    let homes = homes(rec);
    let mut own = None;
    for text in &texts {
        let p = text.trim().trim_matches('"');
        if !is_drive_absolute(p) {
            continue;
        }
        if let Some(app) = others.app_of(p) {
            return Points::Other(app.to_string());
        }
        if homes.iter().any(|h| is_within(p, h)) {
            own.get_or_insert_with(|| p.to_string());
        }
    }
    own.map_or(Points::Nowhere, Points::Own)
}

/// Whether what the record says of a trace still holds, now that the app is gone: why not,
/// or `None` when it does.
pub(crate) fn still_only_its(s: &Scan, others: &Alive, i: &RecordItem) -> Option<String> {
    let by_program = i
        .evidence
        .iter()
        .any(|e| e.kind == EvidenceKind::NamedAfterProgram);
    if by_program {
        let name = match &i.target {
            Target::RegKey { key, .. } => file_name(key).to_lowercase(),
            Target::File { path } => file_name(path).to_lowercase(),
            _ => return None,
        };
        let stem = name.split(".exe").next().unwrap_or(&name);
        let stem = stem
            .trim_end_matches("_rasapi32")
            .trim_end_matches("_rasmancs");
        let exe = format!("{stem}.exe");
        return others
            .has_program(&exe)
            .then(|| format!("Another program here is called {exe}"));
    }
    match protect::trace(&i.target) {
        Some(Trace::Extension) => {
            let Target::RegKey { key, .. } = &i.target else {
                return None;
            };
            let ext = file_name(key);
            let more = s
                .view
                .extensions()
                .into_iter()
                .any(|e| file_name(&e.key).eq_ignore_ascii_case(ext) && e.more);
            more.then(|| "Something else uses this file extension now".to_string())
        }
        _ => None,
    }
}
