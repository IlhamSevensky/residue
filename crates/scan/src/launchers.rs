//! Games installed through Steam and the Epic Games Launcher, from the launchers'
//! own manifests.

use residue_core::paths::{normalize, parent};
use residue_core::system::{PathState, SystemView};

use crate::Inventory;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Launcher {
    Steam,
    Epic,
}

#[derive(Debug, Clone)]
pub(crate) struct Game {
    pub launcher: Launcher,
    /// Steam's app id, or Epic's app name.
    pub key: String,
    pub name: String,
    pub version: String,
    /// Steam games often keep their data in a folder named after this one
    /// rather than after their title.
    pub dir: String,
    pub bytes: Option<u64>,
}

impl Game {
    pub fn id(&self) -> String {
        match self.launcher {
            Launcher::Steam => format!("STEAM:{}", self.key),
            Launcher::Epic => format!("EPIC:{}", self.key),
        }
    }
}

/// Quoted key and value pairs of a Valve KeyValues (.vdf, .acf) file, in order.
fn vdf_pairs(text: &str) -> Vec<(String, String)> {
    let mut tokens: Vec<Option<String>> = Vec::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                let mut t = String::new();
                while let Some(c) = chars.next() {
                    match c {
                        '\\' => {
                            if let Some(n) = chars.next() {
                                t.push(n);
                            }
                        }
                        '"' => break,
                        _ => t.push(c),
                    }
                }
                tokens.push(Some(t));
            }
            '{' | '}' => tokens.push(None),
            _ => {}
        }
    }
    tokens
        .windows(2)
        .filter_map(|w| match (&w[0], &w[1]) {
            (Some(k), Some(v)) => Some((k.to_lowercase(), v.clone())),
            _ => None,
        })
        .collect()
}

/// Steam's library folders, each with the ids Steam lists for it.
fn steam_libraries(view: &dyn SystemView, inv: &Inventory) -> Vec<(String, Vec<String>)> {
    let mut roots: Vec<String> = Vec::new();
    for e in inv.uninstall.iter().flat_map(|r| &r.items) {
        if !e.display_name.trim().eq_ignore_ascii_case("steam") {
            continue;
        }
        let dir = e.install_location.trim().trim_matches('"');
        let by_command = || parent(e.uninstall_string.trim().trim_matches('"'));
        if !dir.is_empty() {
            roots.push(dir.to_string());
        } else if let Some(d) = by_command() {
            roots.push(d);
        }
    }
    if let Some(p) = view.env("ProgramFiles(x86)") {
        roots.push(format!(r"{p}\Steam"));
    }
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for root in roots {
        let text = view.read_text(&format!(r"{root}\steamapps\libraryfolders.vdf"));
        out.push((root, Vec::new()));
        // Each library is its "path", and later its "apps": id and size pairs.
        for (k, v) in vdf_pairs(text.as_deref().unwrap_or_default()) {
            if k == "path" {
                out.push((v, Vec::new()));
            } else if k.chars().all(|c| c.is_ascii_digit()) {
                if let Some(lib) = out.last_mut() {
                    lib.1.push(k);
                }
            }
        }
    }
    let mut merged: Vec<(String, Vec<String>)> = Vec::new();
    for (lib, ids) in out {
        match merged
            .iter_mut()
            .find(|m| normalize(&m.0) == normalize(&lib))
        {
            Some(m) => m.1.extend(ids),
            None => merged.push((lib, ids)),
        }
    }
    merged
}

/// Whether a launcher still has a game, read from its own files. `None` when it
/// can't be told: a library on an unplugged drive, or a file being rewritten.
pub(crate) fn still_has(view: &dyn SystemView, inv: &Inventory, id: &str) -> Option<bool> {
    if let Some(key) = id.strip_prefix("STEAM:") {
        let manifest = format!("appmanifest_{key}.acf");
        for (lib, ids) in steam_libraries(view, inv) {
            let apps = format!(r"{lib}\steamapps");
            if view.path_state(&apps) != PathState::Exists {
                if ids.iter().any(|i| i == key) {
                    return None;
                }
                continue;
            }
            if view
                .list_files(&apps)
                .iter()
                .any(|f| f.eq_ignore_ascii_case(&manifest))
            {
                return Some(true);
            }
        }
    }
    if id.starts_with("EPIC:") {
        let dir = format!(r"{}\{EPIC_MANIFESTS}", view.env("ProgramData")?);
        let whole = |f: &String| {
            view.read_text(&format!(r"{dir}\{f}"))
                .is_some_and(|t| serde_json::from_str::<serde_json::Value>(&t).is_ok())
        };
        let items = view.list_files(&dir);
        if !items
            .iter()
            .filter(|f| f.to_lowercase().ends_with(".item"))
            .all(whole)
        {
            return None;
        }
    }
    Some(false)
}

const EPIC_MANIFESTS: &str = r"Epic\EpicGamesLauncher\Data\Manifests";

pub(crate) fn games(view: &dyn SystemView, inv: &Inventory) -> Vec<Game> {
    let mut out = Vec::new();
    for (lib, _) in steam_libraries(view, inv) {
        let apps = format!(r"{lib}\steamapps");
        for f in view.list_files(&apps) {
            let lower = f.to_lowercase();
            if !(lower.starts_with("appmanifest_") && lower.ends_with(".acf")) {
                continue;
            }
            let Some(t) = view.read_text(&format!(r"{apps}\{f}")) else {
                continue;
            };
            let pairs = vdf_pairs(&t);
            let get = |k: &str| pairs.iter().find(|(pk, _)| pk == k).map(|(_, v)| v.clone());
            if let (Some(name), Some(dir)) = (get("name"), get("installdir")) {
                out.push(Game {
                    launcher: Launcher::Steam,
                    key: get("appid").unwrap_or_else(|| {
                        lower["appmanifest_".len()..lower.len() - ".acf".len()].to_string()
                    }),
                    name,
                    version: String::new(),
                    dir: format!(r"{apps}\common\{dir}"),
                    bytes: get("sizeondisk").and_then(|b| b.parse().ok()),
                });
            }
        }
    }
    // Epic Games Launcher: one JSON manifest per installed game.
    if let Some(pd) = view.env("ProgramData") {
        let dir = format!(r"{pd}\{EPIC_MANIFESTS}");
        for f in view.list_files(&dir) {
            if !f.to_lowercase().ends_with(".item") {
                continue;
            }
            let Some(t) = view.read_text(&format!(r"{dir}\{f}")) else {
                continue;
            };
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&t) else {
                continue;
            };
            let text = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
            let (name, loc) = (text("DisplayName"), text("InstallLocation"));
            let (key, main) = (text("AppName"), text("MainGameAppName"));
            // An add-on sits in its game's folder and goes with it.
            let is_addon = !main.is_empty() && main != key;
            if !name.is_empty() && !loc.is_empty() && !is_addon {
                out.push(Game {
                    launcher: Launcher::Epic,
                    key: if key.is_empty() { f } else { key },
                    name,
                    version: text("AppVersionString"),
                    dir: loc,
                    bytes: v.get("InstallSize").and_then(|x| x.as_u64()),
                });
            }
        }
    }
    out
}
