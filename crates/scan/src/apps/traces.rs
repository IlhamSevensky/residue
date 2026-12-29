//! What names a removed app's folder, or the file of its program, in places that are
//! otherwise Windows' own.
//!
//! A full path into the folder that the app's own entry named is the best proof of whose
//! something is, better than any name. A program's file name is one only while nothing else
//! here has a program of that name.

use std::collections::HashSet;

use residue_core::app::*;
use residue_core::cmdline::CmdTarget;
use residue_core::names::{clean_app_name, clean_publisher, is_generic_name, Likeness, Name};
use residue_core::paths::{expand_env, file_name, is_within, normalize, parent};
use residue_core::protect::{self, class_part, ClassPart, Trace, FIREWALL_RULES};
use residue_core::*;

use crate::unclaimed::{key, Alive};
use crate::Scan;

const NOTHING: &str = "Windows keeps it, and nothing in it names the app's folder";

/// The folders that the app's own entry says it was installed in. A record can be changed
/// by any program, so a folder that many apps are in is not taken for one.
fn homes(s: &Scan, rec: &AppRecord) -> Vec<String> {
    let own = |i: &&RecordItem| {
        let mut why = i.evidence.iter();
        why.any(|e| e.kind == EvidenceKind::InstallFolder)
    };
    let folders = rec
        .items
        .iter()
        .filter(own)
        .filter_map(|i| match &i.target {
            t @ Target::Folder { path } => protect::check(t, &s.config.roots)
                .is_none()
                .then(|| path.clone()),
            _ => None,
        });
    folders.collect()
}

/// Everything that names files in these folders and nowhere else, with one of the files.
fn pointing_into(s: &Scan, homes: &[String]) -> Vec<(Target, String)> {
    let inside = |p: &str| homes.iter().any(|h| is_below(p, h));
    let mut out = Vec::new();
    if homes.is_empty() {
        return out;
    }
    for n in s.named_files().iter().flat_map(|r| &r.items) {
        if !n.files.is_empty() && n.files.iter().all(|f| inside(f)) {
            out.push((n.target.clone(), n.files[0].clone()));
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
            out.push((t, d.path.clone()));
        }
    }
    for r in s.firewall_rules().iter().flat_map(|r| &r.items) {
        let program = crate::links::program_of(&r.text);
        let program = program.map(|p| expand_env(p, &|n| s.view.env(n)));
        if let Some(program) = program.filter(|p| inside(p)) {
            let t = Target::RegValue {
                hive: Hive::LocalMachine,
                view: RegView::Native64,
                key: FIREWALL_RULES.into(),
                name: r.id.clone(),
            };
            out.push((t, program));
        }
    }
    out
}

/// File extensions that only the app's own file types open, with one of those types.
fn extensions(s: &Scan, homes: &[String], rec: &AppRecord) -> Vec<(Target, String)> {
    let name = |i: &RecordItem| match &i.target {
        Target::RegKey { hive, key, .. } => {
            let k = normalize(key);
            let of_user =
                *hive == Hive::CurrentUser && parent(&k).is_some_and(|p| p == r"software\classes");
            let is_type = class_part(*hive, key) == Some(ClassPart::FileType) || of_user;
            (is_type && !file_name(&k).starts_with('.')).then(|| file_name(&k).to_string())
        }
        _ => None,
    };
    let own: Vec<String> = rec.items.iter().filter_map(name).collect();
    if own.is_empty() || homes.is_empty() {
        return Vec::new();
    }
    let read = s.view.extensions();
    let all: Vec<_> = read.iter().flat_map(|r| &r.items).collect();
    let own: HashSet<String> = own.into_iter().filter(|t| opens_in(s, t, homes)).collect();
    let only_its = |e: &residue_core::system::ExtensionEntry| {
        !e.more && e.types.iter().all(|t| own.contains(&t.to_lowercase()))
    };
    // The user's part and the one for everyone are one extension to Windows.
    let ext = |e: &residue_core::system::ExtensionEntry| file_name(&e.key).to_lowercase();
    let of_others: HashSet<String> = all
        .iter()
        .filter(|e| !only_its(e))
        .map(|e| ext(e))
        .collect();
    let mut out = Vec::new();
    for e in all.iter().filter(|e| !e.types.is_empty()) {
        if !of_others.contains(&ext(e)) {
            let target = Target::RegKey {
                hive: e.hive,
                view: e.view,
                key: e.key.clone(),
            };
            // Not those that everyone knows, such as `.jpg`.
            if protect::trace(&target) == Some(Trace::Extension) {
                out.push((target, e.types[0].clone()));
            }
        }
    }
    out
}

/// Whether a file type is gone, or opens files only with programs in these folders.
fn opens_in(s: &Scan, name: &str, homes: &[String]) -> bool {
    let is = |key: &str| file_name(key).eq_ignore_ascii_case(name);
    let classes = s.classes().iter().flat_map(|r| &r.items);
    let classes = classes.filter(|c| is(&c.key)).map(|c| &c.commands);
    let mine = s.inv.file_types.iter().flat_map(|r| &r.items);
    let mine = mine.filter(|c| is(&c.key)).map(|c| &c.commands);
    let commands: Vec<&String> = classes.chain(mine).flatten().collect();
    let inside = |c: &str| matches!(s.resolve(c), CmdTarget::Path(p) if homes.iter().any(|h| is_below(&p, h)));
    if !commands.is_empty() {
        return commands.iter().all(|c| inside(c));
    }
    let gone = |hive, key: &str| s.view.key_exists(hive, &format!(r"{key}\{name}")) == Some(false);
    gone(Hive::LocalMachine, r"SOFTWARE\Classes") && gone(Hive::CurrentUser, r"Software\Classes")
}

/// In the folder, and not the folder itself.
fn is_below(path: &str, folder: &str) -> bool {
    is_within(path, folder) && normalize(path) != normalize(folder)
}

fn item(target: Target, kind: EvidenceKind, why: String) -> RecordItem {
    RecordItem {
        doubted: false,
        target,
        evidence: vec![Evidence::new(kind, why)],
        used_by: vec![],
        contents: None,
    }
}

/// Adds what names the app's folder or programs, while the app is still installed.
pub(super) fn record(s: &Scan, rec: &mut AppRecord) {
    let homes = homes(s, rec);
    for (target, file) in pointing_into(s, &homes) {
        let why = format!("Names {file}, which belongs to the app");
        rec.add(item(target, EvidenceKind::PointsToApp, why));
    }
    for (target, kind) in extensions(s, &homes, rec) {
        let why = format!("Only {kind} opens it, a file type of the app");
        rec.add(item(target, EvidenceKind::PointsToApp, why));
    }
    let own: Vec<String> = homes.iter().flat_map(|h| own_programs(s, rec, h)).collect();
    for exe in own {
        for target in named_after(s, &exe) {
            let why = format!("Is named after {exe}, a program of the app");
            rec.add(item(target, EvidenceKind::NamedAfterProgram, why));
        }
    }
}

/// The programs in the app's folder that are the app's own work, by their name or by the
/// maker they name. Others can come with it, such as a `python.exe`.
fn own_programs(s: &Scan, rec: &AppRecord, home: &str) -> Vec<String> {
    let app = Name::of(&clean_app_name(&rec.app.name));
    let folder = Name::of(file_name(home));
    let maker = key(&clean_publisher(&rec.app.publisher));
    let mut all = s.view.list_files(home);
    all.retain(|f| {
        let l = f.to_lowercase();
        let Some(stem) = l.strip_suffix(".exe").filter(|n| !is_generic_name(n)) else {
            return false;
        };
        let stem = Name::of(stem);
        let named = |n: &Name| n.likeness(&stem) != Likeness::Different;
        let made = || {
            let by = s.view.program_maker(&format!(r"{home}\{f}"));
            maker.len() >= 3 && by.is_some_and(|m| key(&clean_publisher(&m)) == maker)
        };
        named(&app) || named(&folder) || made()
    });
    all
}

/// What Windows keeps under the name of this program.
fn named_after(s: &Scan, exe: &str) -> Vec<Target> {
    let stem = &exe[..exe.len() - 4];
    let mut keys = vec![
        format!(r"SOFTWARE\Classes\Applications\{exe}"),
        format!(r"SOFTWARE\Microsoft\Windows\Windows Error Reporting\LocalDumps\{exe}"),
    ];
    for of in [r"SOFTWARE", r"SOFTWARE\WOW6432Node"] {
        for part in ["RASAPI32", "RASMANCS"] {
            keys.push(format!(r"{of}\Microsoft\Tracing\{stem}_{part}"));
        }
    }
    keys.retain(|k| s.view.key_exists(Hive::LocalMachine, k) == Some(true));
    let mut out: Vec<Target> = keys
        .into_iter()
        .map(|key| Target::RegKey {
            hive: Hive::LocalMachine,
            view: match key.contains("WOW6432Node") {
                true => RegView::Wow32,
                false => RegView::Native64,
            },
            key,
        })
        .collect();
    let local = s.view.env("LOCALAPPDATA").unwrap_or_default();
    let reports = format!(r"{local}\CrashDumps");
    let mut files = s.view.list_files(&reports);
    files.retain(|f| program_in_report(f).is_some_and(|p| p.eq_ignore_ascii_case(exe)));
    out.extend(files.into_iter().map(|f| Target::File {
        path: format!(r"{reports}\{f}"),
    }));
    out
}

/// `zephyrnote.exe` in `zephyrnote.exe.4312.dmp`.
fn program_in_report(file: &str) -> Option<String> {
    let file = file.to_lowercase();
    let (program, number) = file.strip_suffix(".dmp")?.rsplit_once('.')?;
    let digits = !number.is_empty() && number.chars().all(|c| c.is_ascii_digit());
    (digits && program.ends_with(".exe")).then(|| program.to_string())
}

/// The program that something is named after.
fn program_of(t: &Target) -> Option<String> {
    match t {
        Target::File { path } => program_in_report(file_name(path)),
        Target::RegKey { key, .. } => {
            let name = file_name(key).to_lowercase();
            let traced = ["_rasapi32", "_rasmancs"]
                .iter()
                .find_map(|end| name.strip_suffix(end));
            match traced {
                Some(stem) => Some(format!("{stem}.exe")),
                None => name.ends_with(".exe").then_some(name),
            }
        }
        _ => None,
    }
}

/// The app's line in the list for default apps. It can be made at any time, so it is looked
/// for before the uninstall and after it.
pub(super) fn default_app(s: &Scan, rec: &mut AppRecord) {
    for (target, points) in lines_of_default_apps(s, rec) {
        let why = format!("Points to {points}, the settings of the app");
        rec.add(item(target, EvidenceKind::PointsToApp, why));
    }
}

fn lines_of_default_apps(s: &Scan, rec: &AppRecord) -> Vec<(Target, String)> {
    let app = Name::of(&clean_app_name(&rec.app.name));
    let maker = key(&clean_publisher(&rec.app.publisher));
    let all = s.view.registered_apps();
    let all = all.into_iter().flat_map(|r| r.items);
    all.filter(|r| {
        // `SOFTWARE\Quillmark Labs\Zephyrnote\Capabilities`
        let points = normalize(&r.points);
        let mut parts = points.split('\\').filter(|p| !p.is_empty());
        let top = parts.next();
        let parts: Vec<&str> = parts.filter(|p| *p != "wow6432node").collect();
        let same = |n: &str| Name::of(n).likeness(&app) == Likeness::Same;
        top == Some("software")
            && match parts.as_slice() {
                [a, _, ..] if same(a) => true,
                [m, a, ..] => maker.len() >= 3 && key(m) == maker && same(a),
                _ => false,
            }
    })
    .map(|r| {
        let target = Target::RegValue {
            hive: r.hive,
            view: r.view,
            key: r.key,
            name: r.name,
        };
        (target, r.points)
    })
    .collect()
}

/// Which folders a settings key names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Points {
    /// The app's own, and no other app's. One of the paths.
    Own(String),
    /// That of this installed app.
    Other(String),
    /// A file of Windows' own as well.
    Windows,
    Nowhere,
}

/// What Windows keeps about a removed app, read again now that the app is gone.
pub(crate) struct Traces {
    /// Its folders that nothing else uses.
    homes: Vec<String>,
    /// What names files in them, or the app's settings.
    pointing: Vec<Target>,
    own: std::cell::OnceCell<super::sharing::Own>,
}

impl Traces {
    /// What says that something is the app's own. Only recordings need it.
    pub(crate) fn own(&self, s: &Scan, rec: &AppRecord) -> &super::sharing::Own {
        self.own.get_or_init(|| super::sharing::Own::of(s, rec))
    }

    pub(crate) fn read(s: &Scan, others: &Alive, rec: &AppRecord) -> Self {
        let mut homes = homes(s, rec);
        homes.retain(|h| !others.is_used_inside(h));
        let into = pointing_into(s, &homes);
        let lines = lines_of_default_apps(s, rec);
        let opened = extensions(s, &homes, rec);
        Traces {
            pointing: into
                .into_iter()
                .chain(lines)
                .chain(opened)
                .map(|(t, _)| t)
                .collect(),
            homes,
            own: Default::default(),
        }
    }

    /// Which folders the texts in a settings key name.
    pub(crate) fn points(&self, s: &Scan, others: &Alive, hive: Hive, key: &str) -> Points {
        let Some(texts) = s.view.key_texts(hive, key) else {
            return Points::Nowhere;
        };
        let mut own = None;
        let mut of_windows = false;
        for path in texts.iter().map(|t| t.trim().trim_matches('"')) {
            if let Some(app) = others.app_of(path) {
                return Points::Other(app.to_string());
            }
            if own.is_none() && self.homes.iter().any(|h| is_within(path, h)) {
                own = Some(path.to_string());
            }
            // A list of drivers, for example, that Windows' own are in too.
            of_windows |= s.in_windows_dir(path)
                && s.view.path_state(path) != residue_core::system::PathState::Missing;
        }
        match own {
            Some(_) if of_windows => Points::Windows,
            Some(path) => Points::Own(path),
            None => Points::Nowhere,
        }
    }

    /// Why what the record says of something doesn't hold any more. `None` when it does.
    pub(crate) fn outdated(&self, s: &Scan, others: &Alive, i: &RecordItem) -> Option<String> {
        let has = |k: EvidenceKind| i.evidence.iter().any(|e| e.kind == k);
        if has(EvidenceKind::PointsToApp) {
            let still = self.pointing.iter().any(|t| same_target(t, &i.target));
            return (!still).then(|| why_not(s, &i.target));
        }
        if has(EvidenceKind::StartsAppProgram) {
            return None;
        }
        if !has(EvidenceKind::NamedAfterProgram) {
            // Without either, nothing shows that this one is the app's.
            let kind = protect::trace(&i.target);
            return kind
                .filter(|k| *k != Trace::SettingsForAll)
                .map(|_| NOTHING.into());
        }
        let Some(exe) = program_of(&i.target) else {
            return Some(NOTHING.into());
        };
        let windows = s.config.windows_dir.iter();
        let mut windows = windows.flat_map(|w| [w.clone(), format!(r"{w}\System32")]);
        let of_windows = windows.any(|w| {
            s.view.path_state(&format!(r"{w}\{exe}")) != residue_core::system::PathState::Missing
        });
        (of_windows || others.has_program(&exe))
            .then(|| format!("Another program on this PC is called {exe} too"))
    }
}

/// Why something that pointed to the app no longer shows whose it is.
fn why_not(s: &Scan, t: &Target) -> String {
    if protect::trace(t) != Some(Trace::Extension) {
        return "It doesn't name only the app's folder any more".into();
    }
    let read = s.view.extensions();
    let mut all = read.iter().flat_map(|r| &r.items);
    let empty = all.any(|e| {
        let target = Target::RegKey {
            hive: e.hive,
            view: e.view,
            key: e.key.clone(),
        };
        e.types.is_empty() && !e.more && same_target(&target, t)
    });
    match empty {
        true => "The app's uninstaller has emptied it, so it does nothing any more".into(),
        false => "Something else uses this file extension too".into(),
    }
}

/// The settings key that a line in the list for default apps leads to.
pub(crate) fn settings_behind(s: &Scan, t: &Target) -> Option<(Hive, String)> {
    let Target::RegValue { hive, name, .. } = t else {
        return None;
    };
    if protect::trace(t) != Some(Trace::DefaultApp) {
        return None;
    }
    let all = s.view.registered_apps();
    let mut all = all.into_iter().flat_map(|r| r.items);
    let line = all.find(|r| r.hive == *hive && r.name.eq_ignore_ascii_case(name))?;
    Some((*hive, parent(&line.points)?))
}

/// What such a thing is, for people.
pub(crate) fn words(t: &Target, app: &str) -> String {
    match protect::trace(t) {
        Some(Trace::Compatibility) => format!("Compatibility settings of {app}."),
        Some(Trace::ShownName) => format!("The name that Windows shows for {app}."),
        Some(Trace::EventSource) => format!("Lets {app} write to the Windows event log."),
        Some(Trace::CrashReports) => format!("Where Windows keeps crash reports of {app}."),
        Some(Trace::NetworkTrace) => {
            format!("Settings that Windows made to trace the network use of {app}.")
        }
        Some(Trace::Extension) => format!("File extension that only {app} opened."),
        Some(Trace::DefaultApp) => format!("Lists {app} as a choice in Default apps."),
        Some(Trace::SettingsForAll) => {
            format!("Settings of {app} for all users. Keep them if you plan to reinstall the app.")
        }
        None => match t {
            Target::File { .. } => format!("Crash report of {app}."),
            Target::RegKey { .. } => format!("\"Open with\" option for {app}."),
            Target::RegValue {
                hive, key, name, ..
            } if protect::is_firewall_rule(*hive, key, name) => {
                format!("Firewall rule for {app}. It has no use unless you install the app again.")
            }
            _ => format!("Counts which apps use a file of {app}."),
        },
    }
}
