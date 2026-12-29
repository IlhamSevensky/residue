//! What removal and restore may touch at all. The protected rules in
//! `residue-core` say what is forbidden; this list says what is allowed, and
//! anything not on it is refused. Both are asked, before a removal and again
//! before a restore.

use std::sync::Arc;

use residue_core::app::same_target;
use residue_core::inside::holders;
use residue_core::paths::{file_name, is_judgeable, is_within, normalize, parent, path_fits};
use residue_core::protect::{self, ProtectedRoots, CLASSES_NEVER};
use residue_core::{Hive, Target};

use crate::ops::OpError;

/// The places leftovers are found in on this PC.
#[derive(Debug, Clone, Default)]
pub struct AllowList {
    pub protected: ProtectedRoots,
    /// Folders whose direct subfolders may be removed: Program Files, ProgramData,
    /// the AppData folders and the Store app data folder.
    pub folder_parents: Vec<String>,
    /// Folders of known apps inside a maker's folder, in full, where `*` in a name is
    /// any text. Only what a scan names; everything else in there can't be removed.
    pub known_nested: Arc<[String]>,
    /// Caches of developer tools: exactly these folders.
    pub caches: Vec<String>,
    /// The Start menu's own folders. A folder directly in one may be removed when
    /// it is empty, which is checked right before.
    pub menu_roots: Vec<String>,
    /// Folders that hold shortcuts: Start menu, desktop, Startup.
    pub shortcut_roots: Vec<String>,
    /// Places that many apps share, whose folders may only go when the record of a removed
    /// app names them.
    pub shared: SharedPlaces,
    /// How far this one job may reach.
    pub reach: Reach,
}

/// See [`AllowList::shared`]. An empty text is a place that isn't there.
#[derive(Debug, Clone, Default)]
pub struct SharedPlaces {
    /// `Common Files`: a folder in it, or in a maker's folder there.
    pub common_files: Vec<String>,
    /// The user's folder for temporary files.
    pub temp: String,
    /// The user's own folder: only names that begin with a dot.
    pub profile: String,
    /// The user's folder that Windows writes crash reports to.
    pub crash_reports: String,
}

impl SharedPlaces {
    /// A plugin of the app that is in another app's data: `AppData\Local\Tarnwick\plugins\Zephyrnote`.
    /// Only in what is the user's own.
    fn is_deep_in_appdata(&self, path: &str) -> bool {
        let data = normalize(&format!(r"{}\AppData", self.profile));
        if self.profile.is_empty() || !is_within(path, &data) {
            return false;
        }
        let path = normalize(path);
        let parts: Vec<&str> = path[data.len()..].split('\\').skip(1).collect();
        // Local, the other app, a folder in it, and the plugin.
        let shared = ["microsoft", "packages", "temp"];
        matches!(parts.as_slice(), [_, app, _, _, ..] if !shared.contains(app))
    }

    /// `zephyrnote.exe.4312.dmp`, as Windows names them: after the program and the number it
    /// ran under. Only this user's, not those that another person has.
    fn is_crash_report(&self, path: &str) -> bool {
        let p = normalize(path);
        let folder = normalize(&self.crash_reports);
        let name = file_name(&p).strip_suffix(".dmp");
        let parts = name.and_then(|n| n.rsplit_once('.'));
        is_judgeable(path)
            && !folder.is_empty()
            && parent(&p).is_some_and(|d| d == folder)
            && parts.is_some_and(|(program, number)| {
                let digits = !number.is_empty() && number.chars().all(|c| c.is_ascii_digit());
                digits && program.ends_with(".exe") && program.len() > 4
            })
    }

    fn holds(&self, path: &str) -> bool {
        let Some(up) = parent(path).filter(|_| is_judgeable(path)) else {
            return false;
        };
        let same = |a: &str, b: &str| !a.is_empty() && normalize(a) == normalize(b);
        let common = |p: &str| self.common_files.iter().any(|c| same(c, p));
        let of_windows = [path, &up].iter().any(|p| {
            let name = file_name(p).to_lowercase();
            protect::WINDOWS_COMMON.contains(&name.as_str())
        });
        (!of_windows && (common(&up) || parent(&up).is_some_and(|p| common(&p))))
            || same(&self.temp, &up)
            || self.is_deep_in_appdata(path)
            || (same(&self.profile, &up) && protect::is_apps_dot_folder(file_name(path)))
    }
}

/// What the allow-list adds for one job.
#[derive(Debug, Clone, Default)]
pub enum Reach {
    /// The leftovers a normal scan finds.
    #[default]
    Scan,
    /// What the record of one uninstalled app names: also its folder inside a
    /// maker's folder, and its settings.
    App(Vec<Target>),
    /// Putting back whatever may have been removed in either way.
    Restore,
}

impl AllowList {
    /// Whether this is a folder directly in the Start menu.
    pub fn is_menu_folder(&self, path: &str) -> bool {
        let up = parent(path).filter(|_| is_judgeable(path));
        up.is_some_and(|p| {
            let p = normalize(&p);
            self.menu_roots.iter().any(|r| normalize(r) == p)
        })
    }

    pub fn check(&self, target: &Target) -> Result<(), OpError> {
        let said = self.decide(target);
        // What a normal scan can't be sure of, and the review of the one app can.
        let is_later = protect::trace(target).is_some()
            || match target {
                Target::RegKey { hive, key, .. } => is_settings(*hive, key),
                Target::File { path } => self.shared.is_crash_report(path),
                _ => false,
            };
        if matches!(self.reach, Reach::Scan)
            && said.is_err()
            && is_later
            && protect::check_named(target, &self.protected).is_none()
        {
            return Err(OpError::Refused("A scan can only show this. Right after an uninstall, Residue can move it if only that app uses it.".into()));
        }
        said
    }

    fn decide(&self, target: &Target) -> Result<(), OpError> {
        let no = |why: &str| Err(OpError::Refused(why.to_string()));
        let named = match &self.reach {
            Reach::Scan => false,
            Reach::App(own) => own.iter().any(|t| same_target(t, target)),
            Reach::Restore => true,
        };
        let forbidden = match named {
            true => protect::check_named(target, &self.protected),
            false => protect::check(target, &self.protected),
        };
        if let Some(why) = forbidden {
            return Err(OpError::Refused(format!("Protected: {why}.")));
        }
        // The registry can hold names that no app has and that read as something else.
        let odd = |t: &str| t.chars().any(char::is_control);
        if matches!(target, Target::RegKey { key, .. } if odd(key))
            || matches!(target, Target::RegValue { key, name, .. } if odd(key) || odd(name))
        {
            return no("Its name holds characters that can't be shown.");
        }
        // What was moved before this rule may still go back.
        if let (Some(why), false) = (
            protect::shared_link(target),
            matches!(self.reach, Reach::Restore),
        ) {
            return Err(OpError::Refused(format!("Protected: {why}.")));
        }
        // What Windows keeps about one program or app goes with the app it is about.
        if protect::is_told_by_scan(target) || (named && protect::trace(target).is_some()) {
            return Ok(());
        }
        match target {
            Target::Folder { path } if self.is_menu_folder(path) => {
                if protect::is_windows_menu_folder(file_name(path)) {
                    no("Windows keeps this Start menu folder.")
                } else {
                    Ok(())
                }
            }
            Target::Folder { path } => {
                let is_root = |p: &str| {
                    let p = normalize(p);
                    self.folder_parents.iter().any(|r| normalize(r) == p)
                };
                let up = parent(path).filter(|_| is_judgeable(path));
                let direct = up.as_deref().is_some_and(is_root);
                // A game's folder in one of Steam's libraries, on any drive.
                let game = up
                    .as_deref()
                    .is_some_and(|p| normalize(p).ends_with(r"\steamapps\common"));
                let deeper = up.and_then(|p| parent(&p)).as_deref().is_some_and(is_root);
                let known = || deeper && self.known_nested.iter().any(|p| path_fits(p, path));
                let cache = || self.caches.iter().any(|c| normalize(c) == normalize(path));
                let app = matches!(self.reach, Reach::App(_));
                // A cache in a folder that may be removed whole. That it is one is
                // checked right before.
                let part = || {
                    let mut up = holders(path).into_iter().take(6);
                    is_judgeable(path)
                        && up.any(|p| self.check(&Target::Folder { path: p }).is_ok())
                };
                let shared = || named && self.shared.holds(path);
                let windows = protect::is_part_of_windows(path);
                if direct
                    || (named && deeper && !windows)
                    || shared()
                    || (!app && (game || cache() || known()))
                    || part()
                {
                    Ok(())
                } else {
                    no("Folders in this place can only be viewed.")
                }
            }
            Target::Shortcut { path } => {
                let lnk = normalize(path).ends_with(".lnk");
                if lnk
                    && is_judgeable(path)
                    && self.shortcut_roots.iter().any(|r| is_within(path, r))
                {
                    Ok(())
                } else {
                    no("Not a Start menu, desktop or Startup shortcut.")
                }
            }
            Target::File { path } if named && self.shared.is_crash_report(path) => Ok(()),
            Target::File { .. } => no("Single files can only be viewed."),
            Target::RegKey { hive, key, .. } => {
                if key_allowed(*hive, key) || (named && is_settings(*hive, key)) {
                    Ok(())
                } else {
                    no("This settings key can only be viewed.")
                }
            }
            Target::RegValue {
                hive, key, name, ..
            } if protect::is_firewall_rule(*hive, key, name)
                || protect::is_event_sound(*hive, key, name) =>
            {
                Ok(())
            }
            Target::RegValue { key, .. } => {
                let k = normalize(key);
                let known = [
                    r"\currentversion\run",
                    r"\currentversion\runonce",
                    r"\currentversion\shareddlls",
                    r"\windows nt\currentversion\fonts",
                ];
                if known.iter().any(|e| k.ends_with(e)) {
                    Ok(())
                } else {
                    no("Not a startup, shared file, font, sound or firewall entry.")
                }
            }
            Target::Service { name } => {
                let plain = !name.is_empty()
                    && name.len() <= 256
                    && !name.contains(['\\', '/'])
                    && !name.chars().any(char::is_control);
                if plain {
                    Ok(())
                } else {
                    no("Not a service name.")
                }
            }
            Target::Task { path } => {
                if path.starts_with('\\') && !path.contains("..") && path.len() > 1 {
                    Ok(())
                } else {
                    no("Not a task path.")
                }
            }
        }
    }
}

/// An app's own settings: directly in HKCU\Software, or in its maker's key.
fn is_settings(hive: Hive, key: &str) -> bool {
    let k = normalize(key);
    let parts: Vec<&str> = k.split('\\').collect();
    hive == Hive::CurrentUser
        && matches!(parts.as_slice(), ["software", top] | ["software", top, _]
            if !["classes", "microsoft", "policies", "wow6432node"].contains(top))
}

/// Installed apps entries, App Paths, "Open with" and a user's file types.
fn key_allowed(hive: Hive, key: &str) -> bool {
    let k = normalize(key);
    let parts: Vec<&str> = k
        .split('\\')
        .filter(|s| !s.is_empty() && *s != "wow6432node")
        .collect();
    match parts.as_slice() {
        ["software", "microsoft", "windows", "currentversion", "uninstall" | "app paths", _] => {
            true
        }
        ["software", "classes", "applications", _] => true,
        ["software", "classes", name] if hive == Hive::CurrentUser => {
            !name.starts_with('.') && !CLASSES_NEVER.contains(name)
        }
        _ => protect::class_part(hive, key).is_some(),
    }
}
