//! What else on the PC uses the things on an app's record.

use std::collections::HashSet;

use residue_core::app::*;
use residue_core::names::{clean_app_name, clean_publisher, Likeness, Name};
use residue_core::paths::{file_name, is_within, normalize, parent};
use residue_core::*;

use super::record::{is_settings, names_of};
use super::{entry_id, local_dir, uninstall_target, way_of};
use crate::unclaimed::{is_system_dir, key, left_alone_by_name, roots, Asked, Claim, Who};
use crate::{surely_missing, Scan};

/// Another installed app that the same setup brought along, such as a runtime.
/// It has a line of its own in Installed apps, and other apps may need it.
pub(crate) struct Guest {
    pub id: String,
    name: String,
    line: Target,
    dirs: Vec<String>,
    files: Vec<String>,
}

pub(crate) fn guests(s: &Scan, rec: &AppRecord) -> Vec<Guest> {
    let msi: Option<HashSet<String>> = s
        .view
        .msi_product_codes()
        .ok()
        .map(|c| c.iter().map(|c| c.to_uppercase()).collect());
    let mut out = Vec::new();
    for e in s.inv.uninstall.iter().flat_map(|r| &r.items) {
        let Some(line) = uninstall_target(e).filter(|t| rec.has(t)) else {
            continue;
        };
        let dir = local_dir(&e.install_location);
        // A line that outlived its app: nothing it points to is there.
        let dead = !e.uninstall_string.trim().is_empty()
            && way_of(s, e, msi.as_ref()) == UninstallWay::Missing
            && dir.as_deref().is_none_or(|d| surely_missing(s.view, d));
        if entry_id(e).eq_ignore_ascii_case(&rec.app.id) || dead {
            continue;
        }
        let name = clean_app_name(&e.display_name);
        let files: Vec<String> = match way_of(s, e, None) {
            UninstallWay::Msi(code) => s.view.msi_product_files(&code),
            _ => Vec::new(),
        };
        let usable = |d: &String| {
            let t = Target::Folder { path: d.clone() };
            protect::check(&t, &s.config.roots).is_none()
        };
        let mut dirs: Vec<String> = files.iter().filter_map(|f| parent(f)).collect();
        dirs.extend(dir);
        dirs.retain(usable);
        out.push(Guest {
            id: entry_id(e),
            name: if name.is_empty() {
                e.key_name.clone()
            } else {
                name
            },
            line,
            dirs,
            files,
        });
    }
    out
}

impl Guest {
    /// Why an item of the record stays: it is a part of this app. `programs` are
    /// what the item starts.
    pub fn claims(&self, t: &Target, programs: &[String]) -> Option<String> {
        let mine = |p: &str| {
            self.dirs.iter().any(|d| is_within(p, d))
                || self.files.iter().any(|f| normalize(f) == normalize(p))
        };
        let holds = |p: &str| {
            let all = self.dirs.iter().chain(&self.files);
            mine(p) || all.into_iter().any(|x| is_within(x, p))
        };
        let part = match t {
            Target::Folder { path } | Target::File { path } => holds(path),
            t => same_target(t, &self.line) || programs.iter().any(|p| mine(p)),
        };
        part.then(|| format!("Part of {}, which is installed", self.name))
    }
}

/// Why something on a record is nobody's own, by its name. The folder an app's
/// entry names is the app's, whatever it is called.
pub(crate) fn shared_by_name(s: &Scan, i: &RecordItem) -> Option<String> {
    let name = match &i.target {
        Target::Folder { path } => {
            let direct = parent(path)
                .is_some_and(|p| roots(s).iter().any(|r| normalize(r) == normalize(&p)));
            let own = i
                .evidence
                .iter()
                .any(|e| e.kind == EvidenceKind::InstallFolder);
            if !direct || own {
                return None;
            }
            file_name(path)
        }
        Target::RegKey { key, .. } if is_settings(key) => file_name(key),
        t => return protect::shared_link(t),
    };
    left_alone_by_name(name)
        .or_else(|| is_system_dir(name).then(|| "Windows or other apps may use it".to_string()))
}

fn claim_on(others: &crate::unclaimed::Alive, i: &RecordItem) -> Option<Claim> {
    let claim = match &i.target {
        // Windows gives each Store app a data folder that is only its own.
        Target::Folder { path }
            if parent(path).is_some_and(|p| file_name(&p).eq_ignore_ascii_case("packages")) =>
        {
            None
        }
        // The app's entry says that this folder is its own: a name alone doesn't hold it.
        Target::Folder { path } if elsewhere(others, i).is_none() => {
            others.claim(Some(path), file_name(path))
        }
        // Settings: software\vendor\app or software\app.
        Target::RegKey { key, .. } if is_settings(key) => others.claim(None, file_name(key)),
        // These point to exactly one program, which is the app's.
        _ => None,
    };
    // A folder with a very short name can't be told apart; the app's own entry
    // named the install folder, so that one is fine.
    claim.filter(|c| !matches!(c, Claim::Short) || !short_name(i))
}

/// What else has a name like that of the folder the app was installed in, when all of it
/// is known to be somewhere else.
fn elsewhere(others: &crate::unclaimed::Alive, i: &RecordItem) -> Option<Evidence> {
    let own = |e: &Evidence| e.kind == EvidenceKind::InstallFolder;
    match &i.target {
        Target::Folder { path } if i.evidence.iter().any(own) => {
            others.named_elsewhere(path, file_name(path))
        }
        _ => None,
    }
}

/// Who else uses something on a record, by name.
pub(crate) fn users_of(others: &crate::unclaimed::Alive, i: &RecordItem) -> Vec<String> {
    match claim_on(others, i) {
        Some(Claim::App(a)) => vec![a],
        Some(Claim::Maker(a)) => vec![format!("{a}, which has the same maker")],
        Some(Claim::Thing(what)) => vec![what],
        Some(Claim::Short) => vec!["another app".into()],
        // Said in full, because the user can settle it.
        Some(Claim::Download(file)) => vec![format!(
            "{file} in Downloads. If that is only its setup file, delete it and look again"
        )],
        None => vec![],
    }
}

/// Who else may use something on the record of a removed app.
pub(crate) fn who_uses(
    s: &Scan,
    others: &crate::unclaimed::Alive,
    rec: &AppRecord,
    i: &RecordItem,
) -> Who {
    let has = |k: EvidenceKind| i.evidence.iter().any(|e| e.kind == k);
    let maker = key(&clean_publisher(&rec.app.publisher));
    let (path, reg) = match &i.target {
        Target::Folder { path }
            if parent(path).is_some_and(|p| file_name(&p).eq_ignore_ascii_case("packages")) =>
        {
            return Who::Free(None)
        }
        Target::Folder { path } => (Some(path.as_str()), None),
        Target::RegKey { hive, key, .. } if settings_of(*hive, key) => (None, Some(key.as_str())),
        _ => return Who::Free(None),
    };
    let full = path.or(reg).unwrap_or_default();
    let name = file_name(full).trim_start_matches('.');
    // Common Files is there to be shared: what is registered in it is used, and another app
    // of the maker may use the rest.
    let common = ["CommonProgramFiles", "CommonProgramFiles(x86)"];
    let mut common = common.iter().filter_map(|n| s.view.env(n));
    if path.is_some_and(|p| common.any(|c| is_within(p, &c))) {
        if let Some(what) = registered_in(s, full) {
            return Who::Held(Claim::Thing(what));
        }
        if let Some(app) = others.of_maker(&maker) {
            let why =
                format!("{app} is installed, which has the same maker, and apps share this folder");
            return Who::Doubt(Evidence::new(EvidenceKind::SimilarName, why));
        }
    }
    // "zephyrnote-updater" is as much in use as "Zephyrnote" is.
    let me = Name::of(name);
    let base = names_of(rec)
        .into_iter()
        .filter(|n| me.is_part_of(&Name::of(n)))
        .max_by_key(String::len);
    let up = parent(full).unwrap_or_default();
    others.who(
        s,
        &Asked {
            path,
            name: base.as_deref().unwrap_or(name),
            maker: &maker,
            own: has(EvidenceKind::InstallFolder),
            in_maker: maker.len() >= 3 && key(file_name(&up)) == maker,
            full: Name::of(&clean_app_name(&rec.app.name)).likeness(&me) == Likeness::Same,
            exact: base.is_some()
                || names_of(rec)
                    .iter()
                    .any(|n| Name::of(n).likeness(&me) == Likeness::Same),
            made: has(EvidenceKind::CreatedDuringInstall),
        },
    )
}

/// A component or a counter that names a file in this folder which is still there.
fn registered_in(s: &Scan, dir: &str) -> Option<String> {
    use residue_core::cmdline::CmdTarget;
    let there = |p: &str| is_within(p, dir) && !surely_missing(s.view, p);
    let classes = s.classes().iter().flat_map(|r| &r.items);
    let mut commands = classes.flat_map(|c| &c.commands);
    if commands.any(|c| matches!(s.resolve(c), CmdTarget::Path(p) if there(&p))) {
        return Some("a component that is registered in it".into());
    }
    let mut shared = s.inv.shared.iter().flat_map(|r| &r.items);
    shared
        .any(|d| there(&d.path))
        .then(|| "an app that counts its files".into())
}

/// Settings of an app: the user's, or those for everyone.
pub(crate) fn settings_of(hive: Hive, key: &str) -> bool {
    let t = Target::RegKey {
        hive,
        view: RegView::Native64,
        key: key.into(),
    };
    is_settings(key) || protect::trace(&t) == Some(protect::Trace::SettingsForAll)
}

/// Why something on a record stays because of who else uses it.
pub(crate) fn why_held(claim: &Claim) -> String {
    match claim {
        Claim::App(a) => format!("Used by {a}"),
        Claim::Maker(a) => format!("May be used by {a}, which has the same maker"),
        Claim::Thing(what) => format!("Used by {what}"),
        Claim::Short => "Used by another app".into(),
        Claim::Download(file) => format!(
            "Used by {file} in Downloads. If that is only its setup file, delete it and look again"
        ),
    }
}

/// Whether something was found by its name alone, which only begins with that of the app
/// or of one of its programs: "Orbit Networks" after Orbit was uninstalled.
pub fn only_begins_like(rec: &AppRecord, i: &RecordItem) -> bool {
    let name = match &i.target {
        Target::Folder { path } => file_name(path),
        Target::RegKey { key, .. } => file_name(key),
        _ => return false,
    };
    let by_name = |e: &Evidence| e.kind == EvidenceKind::NamedAfterApp;
    if i.evidence.is_empty() || !i.evidence.iter().all(by_name) {
        return false;
    }
    let me = Name::of(name);
    let own: Vec<Name> = names_of(rec).iter().map(|n| Name::of(n)).collect();
    own.iter().any(|n| me.says_more_than(n))
        && !own
            .iter()
            .any(|n| !me.says_more_than(n) && n.likeness(&me) != Likeness::Different)
}

fn short_name(i: &RecordItem) -> bool {
    matches!(&i.target, Target::Folder { path } if key(file_name(path)).len() < 3)
        && i.evidence
            .iter()
            .any(|e| e.kind == EvidenceKind::InstallFolder)
}
