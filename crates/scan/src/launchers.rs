//! Games installed through Steam and the Epic Games Launcher, from the launchers'
//! own manifests.

use std::collections::HashSet;

use residue_core::paths::normalize;
use residue_core::system::SystemView;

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

pub(crate) fn games(view: &dyn SystemView, inv: &Inventory) -> Vec<Game> {
    let mut out = Vec::new();
    // Steam: its library list, then one manifest per installed game.
    let mut steam_roots: Vec<String> = Vec::new();
    if let Ok(r) = &inv.uninstall {
        for e in &r.items {
            if e.display_name.trim().eq_ignore_ascii_case("steam") && !e.install_location.is_empty()
            {
                steam_roots.push(e.install_location.trim().trim_matches('"').to_string());
            }
        }
    }
    if let Some(p) = view.env("ProgramFiles(x86)") {
        steam_roots.push(format!(r"{p}\Steam"));
    }
    let mut libraries: Vec<String> = Vec::new();
    for root in &steam_roots {
        libraries.push(root.clone());
        if let Some(t) = view.read_text(&format!(r"{root}\steamapps\libraryfolders.vdf")) {
            libraries.extend(
                vdf_pairs(&t)
                    .into_iter()
                    .filter(|(k, _)| k == "path")
                    .map(|(_, v)| v),
            );
        }
    }
    let mut seen = HashSet::new();
    libraries.retain(|l| seen.insert(normalize(l)));
    for lib in libraries {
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
        let dir = format!(r"{pd}\Epic\EpicGamesLauncher\Data\Manifests");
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
