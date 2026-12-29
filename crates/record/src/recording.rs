//! From "what is new" and "who made it" to app records.
//!
//! A thing goes on an app's record only when the installation's own processes
//! made it, or when it points to something they made. Everything else that is
//! new is kept apart as not confirmed, or left out when another program made it.

use std::collections::HashMap;

use residue_core::app::*;
use residue_core::names::{clean_app_name, is_generic_name};
use residue_core::paths::{file_name, is_someone_elses, is_within, normalize, parent};
use residue_core::system::{PathState, SystemView};
use residue_core::{Evidence, EvidenceKind, Hive, RegView, Target};

use crate::baseline::{compare, App, Baseline, Fresh, Thing};
use crate::ledger::{Crew, Ledger, Made, Trail};

/// Everything a finished recording is made from.
pub struct Input<'a> {
    pub before: &'a Baseline,
    pub after: &'a Baseline,
    /// Who made what; `None` when Windows did not allow listening, or after a
    /// restart in the middle.
    pub ledger: Option<&'a Ledger>,
    /// The setup program's file name, when one was chosen.
    pub setup: Option<String>,
    /// Where that file is.
    pub setup_path: Option<String>,
    /// Its process, as a place in the ledger.
    pub setup_process: Option<usize>,
    /// Reports that Windows had to drop.
    pub lost: u32,
    pub interrupted: Option<Interruption>,
    pub finished_at: String,
    /// Folders of Residue itself.
    pub own_dirs: Vec<String>,
    /// For what the recorder saw on its own.
    pub auto: Option<Auto>,
}

/// What is different when nobody started the recording.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Auto {
    /// An app was opened for the first time, some time after its installation.
    pub opening: bool,
    /// New keys of which only the end of the name is known, at each place where such a
    /// key is.
    pub doubtful: Vec<residue_core::trace::Key>,
    /// The recorder was stopped for a while in the middle.
    pub paused: bool,
    /// The setup was still open after hours, so nobody waited for its end.
    pub endless: bool,
}

/// Why a recording could not see everything to its end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interruption {
    Restart,
    Closed,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Output {
    /// One record per app; the main app first.
    pub records: Vec<AppRecord>,
    /// New things that other programs made in the meantime.
    pub left_out: usize,
}

fn target_path(t: &Target) -> Option<&str> {
    match t {
        Target::File { path } | Target::Folder { path } | Target::Shortcut { path } => Some(path),
        _ => None,
    }
}

fn target_key(t: &Target) -> Option<residue_core::trace::Key> {
    match t {
        Target::RegKey { hive, key, .. } => Some(residue_core::trace::Key {
            hive: *hive,
            path: key.clone(),
        }),
        _ => None,
    }
}

struct Build<'a> {
    view: &'a dyn SystemView,
    i: &'a Input<'a>,
    /// The person's own folder.
    profile: String,
    windows: String,
    /// Places whose contents come and go, or belong to Windows.
    noise: Vec<String>,
    crew: Crew,
    fresh: Fresh,
    /// Processes that made the app's entry but also do other work, such as a
    /// game launcher that was already open.
    launchers: Vec<usize>,
    /// Folders that hold many apps. One can be new too, such as the folder for
    /// apps of one user, but it is never an app's own.
    shelves: Vec<String>,
}

fn trail(i: &Input, fresh: &Fresh, windows: &str) -> Trail {
    let mine: Vec<&App> = fresh.apps.iter().chain(&fresh.updated).collect();
    Trail {
        setup: i.setup_process,
        entries: mine
            .iter()
            .filter(|a| !a.shared_part)
            .filter_map(|a| a.key.clone())
            .collect(),
        other_apps: i
            .before
            .apps
            .iter()
            .filter(|a| {
                !a.install_dir.is_empty() && !mine.iter().any(|m| m.identity.id == a.identity.id)
            })
            .map(|a| a.install_dir.clone())
            .collect(),
        windows_dir: windows.to_string(),
    }
}

/// Turns a recording into app records. Empty when nothing new was installed.
pub fn build(view: &dyn SystemView, i: &Input) -> Output {
    let mut fresh = compare(i.before, i.after);
    let env = |n: &str| view.env(n).unwrap_or_default();
    let windows = env("SystemRoot");
    let mut trail = trail(i, &fresh, &windows);
    let mut crew = i.ledger.map(|l| l.crew(&trail)).unwrap_or_default();
    // The same version installed once more: its line in Installed apps is the
    // same, but the setup wrote it again.
    if let (Some(l), true) = (i.ledger, i.setup_process.is_some()) {
        let again = |a: &&App| {
            let same = |b: &App| b.identity.id == a.identity.id;
            !fresh.apps.iter().chain(&fresh.updated).any(same)
                && a.key
                    .as_ref()
                    .and_then(|k| l.key_maker(k))
                    .is_some_and(|m| crew.ours.contains(&m.by))
        };
        let again: Vec<App> = i.after.apps.iter().filter(again).cloned().collect();
        if !again.is_empty() {
            fresh.updated.extend(again);
            trail = self::trail(i, &fresh, &windows);
            crew = l.crew(&trail);
        }
    }
    let launchers = match (i.ledger, i.setup_process) {
        (Some(l), None) => trail
            .entries
            .iter()
            .filter_map(|k| l.key_maker(k))
            .map(|m| m.by)
            .filter(|p| !crew.ours.contains(p))
            .collect(),
        _ => Vec::new(),
    };
    let mut noise: Vec<String> = ["TEMP", "TMP"].iter().map(|n| env(n)).collect();
    noise.push(windows.clone());
    noise.extend(i.own_dirs.clone());
    for (root, sub) in [
        ("ProgramData", "Package Cache"),
        ("LOCALAPPDATA", "Temp"),
        ("SystemDrive", "$Recycle.Bin"),
        ("SystemDrive", "Config.Msi"),
        ("SystemDrive", "System Volume Information"),
    ] {
        noise.push(format!(r"{}\{sub}", env(root)));
    }
    noise.retain(|n| n.len() > 3 && !n.starts_with('\\'));
    Build {
        view,
        i,
        profile: env("USERPROFILE"),
        windows,
        noise,
        crew,
        fresh,
        launchers,
        shelves: crate::baseline::roots(view),
    }
    .run()
}

/// Shares of the registry that belong to Windows itself or to its installer.
fn is_windows_key(hive: Hive, key: &str) -> bool {
    let k = normalize(key);
    let p: Vec<&str> = k
        .split('\\')
        .filter(|s| !s.is_empty() && *s != "wow6432node")
        .collect();
    match p.as_slice() {
        ["software", "microsoft", "windows", "currentversion", list, _, ..] => {
            !matches!(*list, "uninstall" | "app paths")
        }
        ["software", "microsoft" | "policies" | "appdatalow", ..] => true,
        ["software", "classes", "installer" | "local settings" | "virtualstore", ..] => true,
        ["software", _, ..] => false,
        // Services come from the list of services, the rest is Windows' own.
        _ => {
            let _ = hive;
            true
        }
    }
}

/// Folders called Microsoft hold Windows' own things and those of many apps.
fn in_microsoft_folder(path: &str) -> bool {
    normalize(path).split('\\').any(|s| s == "microsoft")
}

impl Build<'_> {
    fn run(self) -> Output {
        let mut out = Output::default();
        let mut items = Items::default();
        let mut unsure = Items::default();
        let when = self.i.before.taken_at.get(..10).unwrap_or_default();
        let made = |detail: String| Evidence::new(EvidenceKind::CreatedDuringInstall, detail);
        // What the installation's own processes made and is still there.
        if let Some(l) = self.i.ledger {
            {
                let path = r"C:\Windows\Temp\recdump.txt";
                let bn = |s: &str| s.rsplit(['\\', '/']).next().unwrap_or(s).to_string();
                let mut d = format!("ours={:?} shared={:?}\n", self.crew.ours, self.crew.shared);
                for (i, p) in l.procs.iter().enumerate() {
                    d += &format!(
                        "proc {} pid={} img={} parent={:?} before={} person={:?} ours={} shared={}\n",
                        i, p.pid, bn(&p.image), p.parent, p.before, p.person,
                        self.crew.ours.contains(&i), self.crew.shared.contains(&i)
                    );
                }
                for m in l.paths() {
                    d += &format!("PATH keep={} by={} {}\n", self.crew.ours.contains(&m.by), m.by, m.path);
                }
                for k in l.keys() {
                    d += &format!("KEY keep={} by={} {:?}|{}\n", self.crew.ours.contains(&k.by), k.by, k.key.hive, k.key.path);
                }
                let _ = std::fs::write(&path, d);
            }
            let made_by_us: Vec<Made> = l
                .paths()
                .filter(|m| self.crew.ours.contains(&m.by))
                .filter(|m| !self.is_shelf(m))
                .cloned()
                .collect();
            for m in &made_by_us {
                let Some(target) = self.path_target(&m.path, m.folder) else {
                    continue;
                };
                if m.moved {
                    let detail =
                        "The installer renamed it from something that may be older".to_string();
                    unsure.push(target, unconfirmed(detail));
                } else {
                    items.push(target, made(self.made_text(m.by, when)));
                }
            }
            for k in l.keys().filter(|k| self.crew.ours.contains(&k.by)) {
                let key = &k.key;
                if is_windows_key(key.hive, &key.path)
                    || self.view.key_exists(key.hive, &key.path) != Some(true)
                {
                    continue;
                }
                let target = Target::RegKey {
                    hive: key.hive,
                    view: key.view(),
                    key: key.path.clone(),
                };
                items.push(target, made(self.made_text(k.by, when)));
            }
        }
        for key in self.i.auto.iter().flat_map(|a| &a.doubtful) {
            if is_windows_key(key.hive, &key.path) {
                continue;
            }
            let target = Target::RegKey {
                hive: key.hive,
                view: key.view(),
                key: key.path.clone(),
            };
            if !items.has(&target) {
                let detail = "The installer created a setting with this name, but Residue couldn't see whether it was this one";
                unsure.push(target, unconfirmed(detail.into()));
            }
        }
        // The app's own line in Installed apps, and the folder it names. That is
        // enough when a launcher made it, or when nobody could listen.
        let new = self.fresh.apps.iter().chain(&self.fresh.updated);
        for a in new.filter(|a| !a.shared_part) {
            if let Some(key) = &a.key {
                let target = Target::RegKey {
                    hive: key.hive,
                    view: key.view(),
                    key: key.path.clone(),
                };
                let e = Evidence::new(
                    EvidenceKind::UninstallEntry,
                    "The app's line in Installed apps",
                );
                match items.get(&target) {
                    Some(i) => i.evidence.push(e),
                    None => items.push(target, e),
                }
            }
            let dir = &a.install_dir;
            let new = self.is_new_folder(dir);
            if new && self.path_target(dir, true).is_some() && !items.covers(dir) {
                let e = Evidence::new(
                    EvidenceKind::InstallFolder,
                    format!(
                        "{} was installed in it on {when}",
                        clean_app_name(&a.identity.name)
                    ),
                );
                items.push(Target::Folder { path: dir.clone() }, e);
            }
        }

        // What is new in Windows' lists.
        for t in &self.fresh.things {
            if self.skip(t) || items.has_with_what_is_in_it(&t.target) {
                continue;
            }
            let into = t.points_to.iter().find(|p| items.covers(p));
            if let Some(p) = into {
                let e = Evidence::new(
                    EvidenceKind::LinkedDuringInstall,
                    format!("Added on {when} and uses {p}"),
                );
                items.push(t.target.clone(), e);
                continue;
            }
            // It uses a program of something else.
            if !t.points_to.is_empty() {
                out.left_out += 1;
                continue;
            }
            match self.maker(&t.target) {
                Some(by) if self.crew.ours.contains(&by) => items.push(t.target.clone(),
                    made(format!("Created by the installer on {when}")),
                ),
                Some(by) if self.crew.shared.contains(&by) => unsure.push(t.target.clone(),
                    unconfirmed("Created by Windows Installer while another installation was running too".into()),
                ),
                Some(by) if self.launchers.contains(&by) => unsure.push(t.target.clone(),
                    unconfirmed(format!("Created by {}, which was already open and does other things too", self.name_of(by))),
                ),
                Some(_) => out.left_out += 1,
                None => unsure.push(t.target.clone(),
                    unconfirmed("Appeared during the installation, but Residue couldn't see which program created it".into()),
                ),
            }
        }
        // Not seen being made, but it has the app's name.
        let full = items.full || unsure.full;
        let mut items = items.list;
        let (named, unsure): (Vec<_>, Vec<_>) = unsure
            .list
            .into_iter()
            .partition(|i| self.named_after(&i.target).is_some());
        for mut i in named {
            let app = self.named_after(&i.target).unwrap_or_default();
            i.evidence.push(Evidence::new(
                EvidenceKind::NamedAfterApp,
                format!("Has the name of {app}"),
            ));
            items.push(i);
        }
        self.records(&mut out, items, unsure, full);
        out
    }

    fn made_text(&self, by: usize, when: &str) -> String {
        let image = self
            .i
            .ledger
            .and_then(|l| l.procs.get(by))
            .map(|p| &p.image);
        let new_program = |p: &String| {
            !p.is_empty()
                && !self.is_noise(p)
                && self.i.ledger.is_some_and(|l| l.maker_of(p).is_some())
        };
        let opening = self.i.auto.as_ref().is_some_and(|a| a.opening);
        if opening || image.is_some_and(new_program) {
            format!("Created when the app was opened on {when}")
        } else {
            format!("Created by the installer on {when}")
        }
    }

    /// Whether this is a new folder that holds many apps. What is in it by now can be
    /// anyone's.
    fn is_shelf(&self, m: &Made) -> bool {
        self.shelves.iter().any(|s| is_within(s, &m.path))
    }

    fn named_after(&self, t: &Target) -> Option<String> {
        let name = match t {
            Target::Folder { path } => file_name(path),
            Target::RegKey { key, .. } => file_name(key),
            _ => return None,
        };
        self.fresh
            .apps
            .iter()
            .chain(&self.fresh.updated)
            .filter(|a| !a.shared_part)
            .map(|a| clean_app_name(&a.identity.name))
            .find(|a| residue_scan::apps::is_named_after(name, a))
    }

    fn is_new_folder(&self, dir: &str) -> bool {
        if dir.is_empty() || self.view.path_state(dir) != PathState::Exists {
            return false;
        }
        let same = |t: &&Thing| target_path(&t.target).is_some_and(|p| is_within(dir, p));
        self.fresh.things.iter().find(same).is_some()
            || self
                .i
                .ledger
                .and_then(|l| l.maker_of(dir))
                .is_some_and(|m| !m.moved)
    }

    /// Windows' own additions, such as a service that points into its folder.
    fn skip(&self, t: &Thing) -> bool {
        if let Some(p) = target_path(&t.target) {
            if self.is_noise(p) || self.shelves.iter().any(|s| is_within(s, p)) {
                return true;
            }
        }
        if let Target::RegKey { hive, key, .. } = &t.target {
            if is_windows_key(*hive, key) {
                return true;
            }
        }
        !t.points_to.is_empty() && t.points_to.iter().all(|p| is_within(p, &self.windows))
            // A service or task without a program can't be judged at all.
            || (t.points_to.is_empty()
                && matches!(
                    t.target,
                    Target::Service { .. } | Target::Task { .. } | Target::RegValue { .. }
                ))
    }

    fn is_noise(&self, path: &str) -> bool {
        // Any program can report what never happened, and an administrator's Residue reads
        // more than the person may.
        is_someone_elses(path, &self.profile)
            || self.noise.iter().any(|n| is_within(path, n))
            || (in_microsoft_folder(path) && !normalize(path).ends_with(".lnk"))
    }

    fn maker(&self, t: &Target) -> Option<usize> {
        let l = self.i.ledger?;
        if let Some(p) = target_path(t) {
            return l.maker_of(p).map(|m| m.by);
        }
        l.key_maker(&target_key(t)?).map(|m| m.by)
    }

    fn name_of(&self, by: usize) -> String {
        let image = self
            .i
            .ledger
            .and_then(|l| l.procs.get(by))
            .map(|p| file_name(&p.image).to_string())
            .unwrap_or_default();
        if image.is_empty() {
            "a program".into()
        } else {
            image
        }
    }

    /// The target for a path that is still there and is an app's business. One that the person
    /// can't see may be another person's.
    fn path_target(&self, path: &str, folder: bool) -> Option<Target> {
        if self.is_noise(path) || self.view.path_state(path) != PathState::Exists {
            return None;
        }
        let path = path.to_string();
        let l = path.to_lowercase();
        Some(if folder {
            Target::Folder { path }
        } else if l.ends_with(".lnk") {
            Target::Shortcut { path }
        } else if self.view.folder_facts(&path).is_some() {
            Target::Folder { path }
        } else {
            Target::File { path }
        })
    }

    /// Deals the items out: what is in an app's own folder is that app's, the
    /// rest is the main app's.
    fn records(
        self,
        out: &mut Output,
        mut items: Vec<RecordItem>,
        unsure: Vec<RecordItem>,
        full: bool,
    ) {
        for i in items.iter_mut() {
            if let Target::Folder { path } = &i.target {
                i.contents = self.view.folder_facts(path);
            }
        }
        let mut apps: Vec<AppIdentity> = Vec::new();
        let mut dirs: Vec<String> = Vec::new();
        let new = self.fresh.apps.iter().chain(&self.fresh.updated);
        for a in new.filter(|a| !a.shared_part) {
            apps.push(a.identity.clone());
            dirs.push(a.install_dir.clone());
        }
        if let Some(main) = self.main_app(&apps, &dirs, &items) {
            apps.swap(0, main);
            dirs.swap(0, main);
        }
        if apps.is_empty() {
            // Nothing in Installed apps: a portable app, or a shared part alone.
            if items.is_empty() {
                return;
            }
            apps.push(self.unregistered(&items));
            dirs.push(String::new());
        }
        let not_read = self.not_read(full);
        let note = InstallNote {
            started_at: self.i.before.taken_at.clone(),
            finished_at: self.i.finished_at.clone(),
            setup: self.i.setup.clone(),
            setup_path: self.i.setup_path.clone(),
            version: String::new(),
            complete: not_read.is_empty(),
            automatic: self.i.auto.is_some(),
        };
        let opening = self.i.auto.as_ref().is_some_and(|a| a.opening);
        let new = |id: &AppIdentity| self.fresh.apps.iter().any(|a| a.identity.id == id.id);
        for id in &apps {
            let mut r = AppRecord::new(
                id.clone(),
                RecordOrigin::InstallRecording,
                self.i.finished_at.clone(),
            );
            r.not_read = not_read.clone();
            // Opening an app adds to its record, but nothing was installed.
            if !opening {
                r.installs = vec![InstallNote {
                    version: id.version.clone(),
                    ..note.clone()
                }];
                r.unseen = note.automatic && new(id);
            }
            out.records.push(r);
        }
        let others: Vec<String> = apps.iter().skip(1).map(|a| a.name.clone()).collect();
        for mut i in items {
            let place = place_of(&i.target);
            let owner = (1..apps.len()).find(|&n| {
                place.as_ref().is_some_and(|p| {
                    !dirs[n].is_empty() && (is_within(p, &dirs[n]) || is_within(&dirs[n], p))
                }) || entry_of(&i.target, &apps[n].id)
            });
            if owner.is_none() && !entry_of(&i.target, &apps[0].id) {
                // Made by the same installer, so the other apps may need it.
                let inside = place
                    .as_ref()
                    .is_some_and(|p| !dirs[0].is_empty() && is_within(p, &dirs[0]));
                if !inside {
                    i.used_by = others.clone();
                }
            }
            // Each of them is there once.
            out.records[owner.unwrap_or(0)].items.push(i);
        }
        out.records[0].unconfirmed = unsure;
        for (r, home) in out.records.iter_mut().zip(&dirs) {
            r.programs = self.programs(r, home);
        }
    }

    /// The app that was meant: the one whose name is most like the setup's, then
    /// one with a folder that was made now, then the first.
    fn main_app(
        &self,
        apps: &[AppIdentity],
        dirs: &[String],
        items: &[RecordItem],
    ) -> Option<usize> {
        let plain = |s: &str| -> String {
            s.chars()
                .filter(|c| c.is_alphanumeric())
                .flat_map(char::to_lowercase)
                .collect()
        };
        let setup = plain(self.i.setup.as_deref().unwrap_or_default());
        (0..apps.len()).max_by_key(|&n| {
            let name = plain(&apps[n].name);
            let first = plain(apps[n].name.split_whitespace().next().unwrap_or_default());
            let named = if name.len() >= 3 && setup.contains(&name) {
                2
            } else {
                u8::from(first.len() >= 3 && setup.contains(&first))
            };
            let made = !dirs[n].is_empty() && covered(items, &dirs[n]);
            (named, made, std::cmp::Reverse(n))
        })
    }

    fn unregistered(&self, items: &[RecordItem]) -> AppIdentity {
        let folder = items.iter().find_map(|i| match &i.target {
            Target::Folder { path } => Some(file_name(path).to_string()),
            _ => None,
        });
        let setup = self
            .i
            .setup
            .as_deref()
            .map(residue_core::names::name_from_path)
            .filter(|s| !is_generic_name(s));
        let name = folder.or(setup).unwrap_or_else(|| "Unnamed app".into());
        AppIdentity {
            id: format!("RECORDED:{name}"),
            name,
            publisher: String::new(),
            version: String::new(),
            source: AppSource::Classic,
            all_users: false,
        }
    }

    /// Programs in the recorded folders: what says that an app without a line in
    /// Installed apps is still there. They also say what else is the app's, so not those of
    /// others: a setup can be the first to make `Games`, and the person looks at the recording
    /// days later.
    fn programs(&self, app: &AppRecord, home: &str) -> Vec<String> {
        const MAX: usize = 50;
        /// Seconds. A setup can end before what it started does.
        const LATER: i64 = 60 * 60;
        // An app without a line can have brought itself up to date since.
        let has_line = !app.app.id.starts_with("RECORDED:");
        let end = residue_core::time::seconds(&self.i.finished_at).filter(|_| has_line);
        let came_later = |p: &str| {
            let made = end.zip(self.view.made_at(p));
            made.is_some_and(|(end, ms)| (ms / 1000) as i64 - end > LATER)
        };
        let mut out = Vec::new();
        let mut look = |dir: &str| {
            for f in self.view.list_files(dir) {
                let p = format!(r"{dir}\{f}");
                if f.to_lowercase().ends_with(".exe") && out.len() < MAX && !came_later(&p) {
                    out.push(p);
                }
            }
        };
        for i in &app.items {
            if let Target::Folder { path } = &i.target {
                let path = match !home.is_empty() && is_within(home, path) {
                    true => home,
                    false => path,
                };
                look(path);
                for d in self.view.list_dirs(path).unwrap_or_default() {
                    if !d.is_link {
                        look(&d.path);
                    }
                }
            }
        }
        out.sort();
        out.dedup();
        out
    }

    fn not_read(&self, full: bool) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        match self.i.interrupted {
            Some(Interruption::Restart) => {
                out.push("The PC restarted before the recording was finished".into());
            }
            Some(Interruption::Closed) => {
                out.push("Residue was closed before the recording was finished".into());
            }
            None if self.i.ledger.is_none() => {
                out.push("Recorded without administrator permission".into());
            }
            None => {}
        }
        if let Some(auto) = &self.i.auto {
            if auto.paused {
                out.push("The recorder was stopped for a while in the middle".into());
            }
            if auto.endless {
                out.push("The setup stayed open for hours, so the end wasn't recorded".into());
            }
        }
        if full || self.i.lost > 0 || self.i.ledger.is_some_and(|l| l.overflow) {
            out.push("Too much happened at once, so some changes were missed".into());
        }
        if !self.crew.shared.is_empty() {
            out.push("Another installation was running at the same time".into());
        }
        let mut gaps: Vec<&String> = self
            .i
            .before
            .gaps
            .iter()
            .chain(&self.i.after.gaps)
            .collect();
        gaps.sort();
        gaps.dedup();
        out.extend(gaps.iter().map(|g| format!("Couldn't read: {g}")));
        out
    }
}

fn unconfirmed(detail: String) -> Evidence {
    Evidence::new(EvidenceKind::AppearedDuringInstall, detail)
}

/// More things than any app has outside its folders. Every one is looked at.
const MOST_ITEMS: usize = 20_000;

/// The things of a recording, each of them once. An installation can make a hundred
/// thousand, so a thing is looked up and not compared with all others.
#[derive(Default)]
struct Items {
    list: Vec<RecordItem>,
    places: HashMap<String, usize>,
    /// There were more than fit.
    full: bool,
}

impl Items {
    fn push(&mut self, target: Target, e: Evidence) {
        let name = name_of_target(&target);
        if self.places.contains_key(&name) {
            return;
        }
        if self.list.len() >= MOST_ITEMS {
            self.full = true;
            return;
        }
        self.places.insert(name, self.list.len());
        self.list.push(RecordItem {
            doubted: false,
            target,
            evidence: vec![e],
            used_by: Vec::new(),
            contents: None,
        });
    }

    fn get(&mut self, t: &Target) -> Option<&mut RecordItem> {
        let i = *self.places.get(&name_of_target(t))?;
        self.list.get_mut(i)
    }

    fn has(&self, t: &Target) -> bool {
        self.places.contains_key(&name_of_target(t))
    }

    /// Whether a folder in it is or holds this path, or a file in it is it.
    fn covers(&self, path: &str) -> bool {
        let path = normalize(path);
        let folder = |path: &str| Target::Folder { path: path.into() };
        self.has(&Target::File { path: path.clone() })
            || up_from(&path).any(|p| self.has(&folder(p)))
    }

    fn has_with_what_is_in_it(&self, t: &Target) -> bool {
        if self.has(t) {
            return true;
        }
        match t {
            Target::RegKey { hive, key, .. } => up_from(&normalize(key)).any(|k| {
                [RegView::Native64, RegView::Wow32].iter().any(|view| {
                    self.has(&Target::RegKey {
                        hive: *hive,
                        view: *view,
                        key: k.into(),
                    })
                })
            }),
            _ => target_path(t).is_some_and(|p| self.covers(p)),
        }
    }
}

/// A path and everything above it.
fn up_from(path: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(Some(path), |p| Some(&p[..p.rfind('\\')?]))
}

/// The same for things that are already in a list.
fn covered(items: &[RecordItem], path: &str) -> bool {
    items.iter().any(|i| match &i.target {
        Target::Folder { path: f } => is_within(path, f),
        Target::File { path: f } => normalize(f) == normalize(path),
        _ => false,
    })
}

fn place_of(t: &Target) -> Option<String> {
    match t {
        Target::Folder { path } => Some(path.clone()),
        Target::File { path } => parent(path),
        _ => None,
    }
}

/// Whether the target is the line in Installed apps with this id.
fn entry_of(t: &Target, id: &str) -> bool {
    match t {
        Target::RegKey { hive, view, key } if normalize(key).contains(r"\uninstall\") => {
            residue_scan::apps::key_id(Some(*hive), Some(*view), file_name(key))
                .eq_ignore_ascii_case(id)
        }
        _ => false,
    }
}
