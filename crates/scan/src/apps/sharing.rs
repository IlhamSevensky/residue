//! What else on the PC uses the things on an app's record.

use residue_core::app::*;
use residue_core::cmdline::CmdTarget;
use residue_core::names::{clean_app_name, clean_publisher, name_from_path, Likeness, Name};
use residue_core::paths::{file_name, is_within, normalize, parent};
use residue_core::system::PathState;
use residue_core::*;

use super::record::{common_files, is_settings, names_of, own_names};
use super::{entry_id, local_dir, uninstall_target, way_of};
use crate::unclaimed::{is_system_dir, key, left_alone_by_name, roots, Claim, Left, User};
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
    let msi = super::msi_codes(s);
    let mut out = Vec::new();
    for e in s.inv.uninstall.iter().flat_map(|r| &r.items) {
        let Some(line) = uninstall_target(e).filter(|t| rec.has(t)) else {
            continue;
        };
        let dir = local_dir(&e.install_location);
        let dead = crate::proofs::is_dead(s, e, &msi);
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
            if protect::is_part_of_windows(path) {
                return Some("Windows or other apps may use it".into());
            }
            if !direct || own {
                return None;
            }
            file_name(path)
        }
        t @ Target::RegKey { key, .. } if is_settings_key(t) => match protect::shared_link(t) {
            None => file_name(key),
            why => return why,
        },
        t => return protect::shared_link(t),
    };
    left_alone_by_name(name)
        .or_else(|| is_system_dir(name).then(|| "Windows or other apps may use it".to_string()))
}

/// Settings of an app, the user's or those for everyone: `SOFTWARE\<app>` or
/// `SOFTWARE\<maker>\<app>`.
fn is_settings_key(t: &Target) -> bool {
    protect::trace(t) == Some(protect::Trace::SettingsForAll)
        || matches!(t, Target::RegKey { key, .. } if is_settings(key))
}

/// Whether this is the data folder of a Store app: `%LOCALAPPDATA%\Packages\<app>`.
fn is_store_data(s: &Scan, path: &str) -> bool {
    let local = s.view.env("LOCALAPPDATA").filter(|l| !l.is_empty());
    let all = local.map(|l| normalize(&format!(r"{l}\Packages")));
    all.is_some() && parent(path).map(|p| normalize(&p)) == all
}

/// Who else may use something on the record of a removed app. Only folders and settings are
/// told apart by their names; the rest points to exactly one program, which is the app's.
pub(crate) fn user_of(
    s: &Scan,
    others: &crate::unclaimed::Alive,
    rec: &AppRecord,
    i: &RecordItem,
) -> User {
    let app = clean_app_name(&rec.app.name);
    let (path, full) = match &i.target {
        // Windows gives each Store app a data folder that is only its own.
        Target::Folder { path } if is_store_data(s, path) => return User::Nobody(None),
        Target::Folder { path } => (Some(path.as_str()), path),
        t @ Target::RegKey { key, .. } if is_settings_key(t) => (None, key),
        // It leads to the settings with the app's name.
        t if protect::trace(t) == Some(protect::Trace::DefaultApp) => (None, &app),
        _ => return User::Nobody(None),
    };
    let me = Name::of(file_name(full));
    let own: Vec<Name> = own_names(s, rec).iter().map(|n| Name::of(n)).collect();
    // "zephyrnote-updater" is as much in use as "Zephyrnote" is.
    let base = me.base().filter(|b| own.iter().any(|n| n.key() == b.key()));
    let me = base.unwrap_or(me);
    let maker = key(&clean_publisher(&rec.app.publisher));
    if let Some(path) = path.filter(|p| common_files(s).iter().any(|c| is_within(p, c))) {
        if let Some(user) = user_of_common_files(s, others, path, &maker) {
            return user;
        }
    }
    let made = is_made(rec, &i.target);
    if let Some(e) = path
        .filter(|_| made)
        .and_then(|p| in_folder_of(s, others, p))
    {
        return User::May(e);
    }
    let maker_only = me.key() == maker && !own.iter().any(|n| n.key() == maker);
    let mut may = None;
    if maker_only {
        // A recording names the outermost folder. What the app has in it says who uses it.
        for target in inside_of(s, &i.target, &own_names(s, rec)) {
            let part = RecordItem {
                doubted: false,
                target,
                ..i.clone()
            };
            match user_of(s, others, rec, &part) {
                User::Nobody(_) => {}
                User::May(e) => may = may.or(Some(e)),
                user => return user,
            }
        }
    }
    let up = parent(full).unwrap_or_default();
    // What is said of the folder itself can be more.
    let user = others.user_of(
        s,
        &Left {
            path,
            maker: &maker,
            installed_in: i
                .evidence
                .iter()
                .any(|e| e.kind == EvidenceKind::InstallFolder),
            in_makers: maker.len() >= 3 && key(file_name(&up)) == maker,
            apps_name: key(&app) == me.key(),
            exact: own.iter().any(|n| n.key() == me.key()),
            made,
            name: me,
        },
    );
    match (user, may) {
        (User::Nobody(_), Some(e)) => User::May(e),
        (user, _) => user,
    }
}

/// Whether a settings key is called what the app or one of its programs is, and not only what
/// its maker is, or holds nothing but keys that are.
pub(crate) fn is_apps_key(s: &Scan, rec: &AppRecord, hive: Hive, key: &str) -> bool {
    has_apps_name(rec, key)
        || s.view
            .only_keys_in(hive, key)
            .is_some_and(|all| !all.is_empty() && all.iter().all(|k| has_apps_name(rec, k)))
}

fn has_apps_name(rec: &AppRecord, key_path: &str) -> bool {
    let last = Name::of(file_name(key_path));
    let base = last.base();
    let maker = key(&clean_publisher(&rec.app.publisher));
    let own = names_of(rec);
    let own = own.iter().map(|n| Name::of(n));
    let mut own =
        own.filter(|n| n.key() != maker || n.key() == key(&clean_app_name(&rec.app.name)));
    own.any(|n| n.key() == last.key() || base.as_ref().is_some_and(|b| b.key() == n.key()))
}

/// What says that something is the app's own: worked out once for a record, which can have
/// thousands of items.
pub(crate) struct Own {
    app: Name,
    /// Its programs, without the tools of others that came with it.
    programs: Vec<String>,
    /// The folders it was installed in.
    homes: Vec<String>,
    names: Vec<Name>,
}

impl Own {
    pub(crate) fn of(s: &Scan, rec: &AppRecord) -> Self {
        /// Any program can write a record with as many as it likes.
        const MOST: usize = 200;
        let maker = key(&clean_publisher(&rec.app.publisher));
        let app = Name::of(&clean_app_name(&rec.app.name));
        let is_apps = |p: &&String| {
            Name::of(&name_from_path(p)).likeness(&app) != Likeness::Different
                || maker.len() >= 3
                    && s.view
                        .program_maker(p)
                        .is_some_and(|m| key(&clean_publisher(&m)) == maker)
        };
        let programs = rec.programs.iter().filter(is_apps).take(MOST);
        let is_home = |i: &&RecordItem| {
            let mut why = i.evidence.iter();
            why.any(|e| e.kind == EvidenceKind::InstallFolder)
        };
        let folder = |i: &RecordItem| match &i.target {
            Target::Folder { path } => Some(path.clone()),
            _ => None,
        };
        let homes = rec.items.iter().filter(is_home).filter_map(folder);
        let mut out = Own {
            programs: programs.cloned().collect(),
            homes: homes.take(MOST).collect(),
            names: Vec::new(),
            app,
        };
        let mut names = vec![
            clean_app_name(&rec.app.name),
            clean_publisher(&rec.app.publisher),
        ];
        // What the app's own folder is called: "Microsoft VS Code".
        let all = rec.items.iter().filter_map(folder);
        let around =
            all.filter(|p| out.programs.iter().any(|q| is_within(q, p)) && !out.is_above(p));
        names.extend(out.homes.iter().map(|h| file_name(h).to_string()));
        names.extend(around.map(|p| file_name(&p).to_string()));
        let mut names: Vec<Name> = names.iter().map(|n| Name::of(n)).collect();
        // Its own programs, but not the tools of others that came with it.
        let programs = own_names(s, rec);
        let is_own = |p: &Name| names.iter().any(|n| n.has_words(p.key()));
        let programs = programs.iter().map(|p| Name::of(p)).filter(is_own);
        let programs: Vec<Name> = programs.collect();
        names.extend(programs);
        out.names = names;
        out
    }

    /// Whether the app's own folder is in this one, such as `Games`: a setup can be the first to
    /// make that.
    fn is_above(&self, path: &str) -> bool {
        // `Games\Aurora\aurora.exe`
        let named = |p: &String| {
            let below = normalize(p);
            let first = below
                .strip_prefix(&normalize(path))
                .and_then(|r| r.trim_start_matches('\\').split_once('\\'));
            first.is_some_and(|(f, _)| Name::of(f).begins_with_words_of(&self.app))
        };
        let is_below = |home: &String| is_within(home, path) && normalize(home) != normalize(path);
        self.programs.iter().any(named) || self.homes.iter().any(is_below)
    }
}

/// Whether only a recording tells that a folder or settings key is the app's: neither the
/// app's name nor its maker's is in the path, at most that of a tool that came with it.
/// The setup or the app can have been the first to make something that other tools use
/// too, such as `.gradle`.
pub(crate) fn only_recorded_here(s: &Scan, own: &Own, i: &RecordItem) -> bool {
    use EvidenceKind::*;
    let is_seen = |e: &Evidence| e.kind.is_from_a_recording();
    // Its name can be that of a tool that came with the app. That is looked at below.
    let says_no_more = |e: &Evidence| is_seen(e) || e.kind == NamedAfterApp;
    if !i.evidence.iter().any(is_seen) || !i.evidence.iter().all(says_no_more) {
        return false;
    }
    let below = match &i.target {
        Target::Folder { path } => {
            let there = |p: &&String| s.view.path_state(p) != PathState::Missing;
            // The app itself is in it.
            let mut inside = own.programs.iter().filter(|p| is_within(p, path));
            if !own.is_above(path) && inside.any(|p| there(&p)) {
                return false;
            }
            let mut tops = roots(s);
            tops.extend(s.view.env("USERPROFILE"));
            let top = tops
                .iter()
                .filter(|r| is_within(path, r))
                .max_by_key(|r| r.len());
            top.and_then(|r| path.get(r.trim_end_matches('\\').len()..))
                .unwrap_or(path)
        }
        Target::RegKey { key, .. } if is_settings(key) => {
            key.split_once('\\').map_or(key.as_str(), |(_, k)| k)
        }
        _ => return false,
    };
    !below.split('\\').filter(|p| !p.is_empty()).any(|p| {
        let part = Name::of(p.trim_start_matches(['.', '_']));
        own.names.iter().any(|n| part.begins_with_words_of(n))
    })
}

/// What is in a folder or key under one of these names.
fn inside_of(s: &Scan, t: &Target, names: &[String]) -> Vec<Target> {
    let there = |t: &Target| match t {
        Target::Folder { path } => s.view.path_state(path) == PathState::Exists,
        Target::RegKey { hive, key, .. } => s.view.key_exists(*hive, key) == Some(true),
        _ => false,
    };
    let below = |name: &String| match t {
        Target::Folder { path } => Some(Target::Folder {
            path: format!(r"{path}\{name}"),
        }),
        Target::RegKey { hive, view, key } => Some(Target::RegKey {
            hive: *hive,
            view: *view,
            key: format!(r"{key}\{name}"),
        }),
        _ => None,
    };
    names.iter().filter_map(below).filter(there).collect()
}

/// Whether a recording saw the app's installer make this, or the folder or key it is in.
fn is_made(rec: &AppRecord, t: &Target) -> bool {
    let holds = |outer: &Target| match (outer, t) {
        (Target::Folder { path: o }, Target::Folder { path }) => is_within(path, o),
        (
            Target::RegKey {
                hive: h, key: o, ..
            },
            Target::RegKey { hive, key, .. },
        ) => h == hive && is_within(key, o),
        _ => false,
    };
    let made = |i: &&RecordItem| {
        let mut why = i.evidence.iter();
        why.any(|e| e.kind == EvidenceKind::CreatedDuringInstall)
    };
    rec.items.iter().filter(made).any(|i| holds(&i.target))
}

/// The installed app in whose data folder this is: a plugin can be a leftover there.
fn in_folder_of(s: &Scan, others: &crate::unclaimed::Alive, path: &str) -> Option<Evidence> {
    let roots: Vec<String> = roots(s).iter().map(|r| normalize(r)).collect();
    let direct = |p: &String| parent(p).is_some_and(|up| roots.contains(&normalize(&up)));
    let up = std::iter::successors(parent(path), |p| parent(p)).find(direct)?;
    match others.claim(Some(&up), file_name(&up))? {
        // The maker's own folder has a rule of its own.
        Claim::App(app) if parent(path).is_some_and(|p| normalize(&p) != normalize(&up)) => {
            let why = format!("It is in the folder of {app}, which is installed");
            Some(Evidence::new(EvidenceKind::SimilarName, why))
        }
        _ => None,
    }
}

/// Common Files is there to be shared. What is registered in one of its folders is used,
/// and another app of the maker may use the rest.
fn user_of_common_files(
    s: &Scan,
    others: &crate::unclaimed::Alive,
    dir: &str,
    maker: &str,
) -> Option<User> {
    let there = |p: &str| is_within(p, dir) && !surely_missing(s.view, p);
    let classes = s.classes().iter().flat_map(|r| &r.items);
    let mut starts = classes.flat_map(|c| &c.commands);
    if starts.any(|c| matches!(s.resolve(c), CmdTarget::Path(p) if there(&p))) {
        let what = "a component that is registered in it";
        return Some(User::Is(Claim::Thing(what.into())));
    }
    if s.inv
        .shared
        .iter()
        .flat_map(|r| &r.items)
        .any(|d| there(&d.path))
    {
        let what = "an app that shares files in it";
        return Some(User::Is(Claim::Thing(what.into())));
    }
    let app = others.app_of_maker(maker)?;
    let why = format!("{app} is installed too. It has the same maker, and apps share this folder");
    Some(User::May(Evidence::new(EvidenceKind::SimilarName, why)))
}

/// Who else uses something on a record, for people.
pub(crate) fn users_of(claim: &Claim) -> String {
    match claim {
        Claim::App(a) => a.clone(),
        Claim::Maker(a) => format!("{a}, which has the same maker"),
        Claim::Thing(what) => what.clone(),
        Claim::Short => "another app".into(),
        // Said in full, because the user can settle it.
        Claim::Download(file) => {
            format!("{file} in Downloads. If that is only its setup file, delete it and look again")
        }
    }
}

/// Why something on a record stays because of who else uses it.
pub(crate) fn why_used(claim: &Claim) -> String {
    let who = users_of(claim);
    match claim {
        // The name of the maker alone doesn't show that the other app uses it.
        Claim::Maker(_) => format!("May be used by {who}"),
        _ => format!("Used by {who}"),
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
