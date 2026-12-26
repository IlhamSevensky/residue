//! Known apps: which folder belongs to which app, from `data/known-apps`.
//!
//! The list names a folder that nothing on this PC claims, and says what is there
//! while its app is installed (a settings key, a program folder). Only when such a
//! sign is known, is outside the folder itself and is surely gone does a folder
//! become a likely leftover. A find by this list alone never starts selected.

use std::sync::{Arc, OnceLock};

use residue_core::paths::{expand_env, is_within, name_fits, parent, path_fits};
use residue_core::system::SystemView;
use residue_core::Hive;

use crate::surely_missing;
use crate::unclaimed::{Alive, Claim};

const LIST: &str = include_str!("../../../data/known-apps/known-apps.tsv");

/// The places that folders in the list are in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Local,
    Roaming,
    LocalLow,
    /// AppData\Local\Programs.
    Programs,
    ProgramData,
    ProgramFiles,
}

impl Place {
    fn read(word: &str) -> Option<Place> {
        Some(match word {
            "LOCAL" => Place::Local,
            "ROAMING" => Place::Roaming,
            "LOCALLOW" => Place::LocalLow,
            "PROGRAMS" => Place::Programs,
            "PROGRAMDATA" => Place::ProgramData,
            "PROGRAMFILES" => Place::ProgramFiles,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownApp {
    pub name: String,
    /// The place, and the folder in it: `App`, or `Maker\App`. `*` is any text.
    pub folders: Vec<(Place, String)>,
    /// Registry keys and program folders that are there while it is installed.
    pub signs: Vec<String>,
}

/// The list. The default is the one that Residue comes with.
#[derive(Debug, Clone)]
pub struct Known(Arc<Vec<KnownApp>>);

impl Default for Known {
    fn default() -> Self {
        static BUNDLED: OnceLock<Known> = OnceLock::new();
        BUNDLED.get_or_init(|| Known::parse(LIST)).clone()
    }
}

/// What the signs of a known app say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Signs {
    /// None that says anything: only the folder itself is known.
    None,
    /// At least one is there, or can't be told.
    There,
    /// All are surely gone. The first of them.
    Gone(String),
}

impl Known {
    /// One app per line: name, folders and signs, with a tab in between.
    pub fn parse(text: &str) -> Known {
        let list = |s: &str| -> Vec<String> {
            let parts = s.split(';').map(str::trim).filter(|p| !p.is_empty());
            parts.map(str::to_string).collect()
        };
        let apps = text
            .lines()
            .filter(|l| !l.starts_with('#'))
            .filter_map(|l| {
                let mut fields = l.split('\t');
                let name = fields.next()?.trim().to_string();
                let folders: Vec<_> = list(fields.next()?)
                    .iter()
                    .filter_map(|f| {
                        let (place, rest) = f.split_once('\\')?;
                        Some((Place::read(place)?, rest.to_string()))
                    })
                    .collect();
                let signs = list(fields.next().unwrap_or(""));
                (!name.is_empty() && !folders.is_empty()).then_some(KnownApp {
                    name,
                    folders,
                    signs,
                })
            })
            .collect();
        Known(Arc::new(apps))
    }

    pub fn apps(&self) -> &[KnownApp] {
        &self.0
    }

    /// The app a folder belongs to: `folder` is its path inside the place. A name
    /// written out wins over one with a `*`.
    pub fn owner(&self, place: Place, folder: &str) -> Option<&KnownApp> {
        let has = |a: &&KnownApp, stars: bool| {
            a.folders
                .iter()
                .any(|(p, f)| *p == place && f.contains('*') == stars && path_fits(f, folder))
        };
        let mut apps = self.0.iter();
        let mut again = self.0.iter();
        apps.find(|a| has(a, false))
            .or_else(|| again.find(|a| has(a, true)))
    }

    /// Whether the list knows folders of apps inside this maker's folder.
    pub fn is_maker(&self, place: Place, folder: &str) -> bool {
        let inside = |f: &str| {
            f.split_once('\\')
                .is_some_and(|(m, _)| name_fits(m, folder))
        };
        let mut all = self.0.iter().flat_map(|a| &a.folders);
        all.any(|(p, f)| *p == place && inside(f))
    }

    /// Every `Maker\App` folder, for the list of what may be removed.
    pub fn nested(&self) -> impl Iterator<Item = (Place, &str)> {
        let all = self.0.iter().flat_map(|a| &a.folders);
        all.filter(|(p, f)| {
            f.contains('\\') && !(*p == Place::Local && f.starts_with("Packages\\"))
        })
        .map(|(p, f)| (*p, f.as_str()))
    }
}

/// Whether something installed or running has the name of a known app, or of one of
/// its other folders. The best answer: an installed app, then anything else.
pub(crate) fn in_use(alive: &Alive, app: &KnownApp) -> Option<Claim> {
    let folders = app.folders.iter().map(|(_, f)| f.as_str());
    let names = folders
        .filter_map(|f| f.rsplit('\\').next())
        .filter(|n| !n.contains('*'));
    let mut best: Option<Claim> = None;
    for name in std::iter::once(app.name.as_str()).chain(names) {
        match alive.claim(None, name) {
            Some(c @ Claim::App(_)) => return Some(c),
            Some(c @ Claim::Thing(_)) => best = Some(c),
            // The maker has other apps here: nothing about this one.
            Some(c @ (Claim::Maker(_) | Claim::Download(_))) => {
                best.get_or_insert(c);
            }
            Some(Claim::Short) | None => {}
        }
    }
    best
}

/// Looks for the signs that a known app is installed. Those inside `folder`, the
/// one in question, say nothing: it stays after an uninstall.
pub(crate) fn signs(view: &dyn SystemView, app: &KnownApp, folder: &str) -> Signs {
    let mut gone = None;
    for sign in &app.signs {
        let state = if sign.starts_with('%') {
            program_sign(view, sign, folder)
        } else {
            key_sign(view, sign)
        };
        match state {
            Some(true) => return Signs::There,
            Some(false) => {
                gone.get_or_insert_with(|| sign.clone());
            }
            None => {}
        }
    }
    gone.map_or(Signs::None, Signs::Gone)
}

/// Whether a key is there, in either registry view. A key that can't be told counts
/// as there. `None` never happens for a key: it is always outside the folder.
fn key_sign(view: &dyn SystemView, sign: &str) -> Option<bool> {
    let (hive, key) = sign.split_once('\\')?;
    let mut places: Vec<(Hive, String)> = Vec::new();
    let mut both = |hive: Hive, key: &str| {
        places.push((hive, key.to_string()));
        if let Some((soft, rest)) = key.split_once('\\') {
            if soft.eq_ignore_ascii_case("software") {
                places.push((hive, format!(r"{soft}\WOW6432Node\{rest}")));
            }
        }
    };
    match hive.to_uppercase().as_str() {
        "HKCU" => both(Hive::CurrentUser, key),
        "HKLM" => both(Hive::LocalMachine, key),
        "HKCR" => {
            for hive in [Hive::CurrentUser, Hive::LocalMachine] {
                both(hive, &format!(r"Software\Classes\{key}"));
            }
        }
        _ => return Some(true),
    }
    let missing = |(hive, key): &(Hive, String)| view.key_exists(*hive, key) == Some(false);
    Some(key.contains('*') || !places.iter().all(missing))
}

/// Whether a program folder is there, in either Program Files. `None` when it is
/// inside the folder in question.
fn program_sign(view: &dyn SystemView, sign: &str, folder: &str) -> Option<bool> {
    let rest = &sign[sign.find('\\')?..];
    let mut told = None;
    for var in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"] {
        let Some(root) = view.env(var).filter(|v| !v.is_empty()) else {
            continue;
        };
        let path = format!("{}{rest}", expand_env(&root, &|n| view.env(n)));
        if is_within(&path, folder) {
            continue;
        }
        if !missing(view, &path) {
            return Some(true);
        }
        told = Some(false);
    }
    told
}

/// Whether nothing fits a path that may hold a `*` in its last part.
fn missing(view: &dyn SystemView, path: &str) -> bool {
    if !path.contains('*') {
        return surely_missing(view, path);
    }
    let Some(up) = parent(path).filter(|p| !p.contains('*')) else {
        return false;
    };
    if surely_missing(view, &up) {
        return true;
    }
    let files = view.list_files(&up);
    match view.list_dirs(&up) {
        Ok(dirs) => {
            !dirs.iter().any(|d| path_fits(path, &d.path))
                && !files.iter().any(|f| path_fits(path, &format!(r"{up}\{f}")))
        }
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bundled_list_reads() {
        let known = Known::default();
        assert!(known.apps().len() > 1800, "{}", known.apps().len());
        assert!(known.nested().count() > 700);
        for a in known.apps() {
            for (_, f) in &a.folders {
                let parts: Vec<&str> = f.split('\\').collect();
                assert!(parts.len() <= 2, "{}: {f}", a.name);
                assert!(!parts.iter().any(|p| p.trim_matches('*').len() < 2), "{f}");
                // Never Windows' own, and never a whole maker of drivers.
                let top = crate::unclaimed::key(parts[0]);
                assert!(
                    parts[0] == "Packages" || !crate::unclaimed::is_system_dir(parts[0]),
                    "{}: {f}",
                    a.name
                );
                assert!(parts.len() == 2 || !["google", "nvidia"].contains(&top.as_str()));
            }
        }
    }

    #[test]
    fn owners() {
        let k = Known::parse(
            "# comment\nHarbor Notes\tROAMING\\Harbor Notes;LOCAL\\Harbor\\Notes*\tHKCU\\Software\\Harbor\nHarbor Any\tROAMING\\Harbor*\t\nbroken\nNo place\tNOWHERE\\x\t\n",
        );
        assert_eq!(k.apps().len(), 2);
        let name = |p, f: &str| k.owner(p, f).map(|a| a.name.clone());
        assert_eq!(
            name(Place::Roaming, "harbor notes").as_deref(),
            Some("Harbor Notes")
        );
        assert_eq!(
            name(Place::Roaming, "Harbor Mail").as_deref(),
            Some("Harbor Any")
        );
        assert_eq!(
            name(Place::Local, r"Harbor\Notes 2").as_deref(),
            Some("Harbor Notes")
        );
        assert_eq!(name(Place::Local, "Harbor"), None);
        assert_eq!(name(Place::LocalLow, "Harbor Notes"), None);
        assert!(k.is_maker(Place::Local, "harbor"));
        assert!(!k.is_maker(Place::Roaming, "Harbor Notes"));
        assert_eq!(
            k.nested().collect::<Vec<_>>(),
            [(Place::Local, r"Harbor\Notes*")]
        );
    }
}
