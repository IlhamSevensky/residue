//! What removed apps left in Software\Classes: components (COM classes), file types for
//! all users and entries in Explorer's right-click menu.
//!
//! Many of these keys point to files that are missing on a healthy PC, and their names
//! say little. So one is a leftover only when everything it starts is in the own folder
//! of an app that this scan knows to be removed. A missing file alone is not enough.

use residue_core::app::RecordItem;
use residue_core::cmdline::CmdTarget;
use residue_core::names::clean_app_name;
use residue_core::paths::{is_judgeable, is_within, normalize};
use residue_core::protect::{self, class_part, ClassPart};
use residue_core::*;

use crate::Scan;

/// Says what such a key is.
pub(crate) fn words(hive: Hive, key: &str, app: &str) -> String {
    match class_part(hive, key) {
        Some(ClassPart::MenuEntry) => format!("Entry of {app} in Explorer's right-click menu."),
        Some(ClassPart::FileType) => format!("File type that opens with {app}."),
        _ => format!("Component of {app} that other programs could load."),
    }
}

/// A recording alone doesn't show that one of these keys is only the app's.
pub(crate) fn only_recorded(i: &RecordItem) -> Option<String> {
    let Target::RegKey { hive, key, .. } = &i.target else {
        return None;
    };
    let starts = i
        .evidence
        .iter()
        .any(|e| e.kind == EvidenceKind::StartsAppProgram);
    (class_part(*hive, key).is_some() && !starts).then(|| "Shared key (classes)".into())
}

/// The own folders of apps that are surely removed, and whose they were.
fn folders_of_removed(s: &Scan) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut lines = std::collections::HashMap::new();
    for e in s.inv.uninstall.iter().flat_map(|r| &r.items) {
        // Any program can make a line of the person's with the name of one for everyone.
        if let (Some(hive), Some(view)) = (e.hive, e.view) {
            lines.insert((hive, view, normalize(&e.key)), e);
        }
    }
    for f in s.findings.iter().filter(|f| f.protected.is_none()) {
        let sure = f.evidence.iter().any(|e| {
            matches!(
                e.kind,
                EvidenceKind::OwnerUninstalled
                    | EvidenceKind::KnownAppGone
                    | EvidenceKind::InstallFolder
            )
        });
        match &f.target {
            Target::Folder { path } if sure => out.push((path.clone(), f.app_guess.clone())),
            // An entry in Installed apps whose uninstaller and folder are gone.
            Target::RegKey { hive, view, key } => {
                if let Some(e) = lines.get(&(*hive, *view, normalize(key))) {
                    let dir = e.install_location.trim().trim_matches('"').to_string();
                    out.push((dir, clean_app_name(&e.display_name)));
                }
            }
            _ => {}
        }
    }
    out.retain(|(dir, _)| {
        let t = Target::Folder { path: dir.clone() };
        is_judgeable(dir) && protect::check(&t, &s.config.roots).is_none()
    });
    // Another app may be installed in the same place by now.
    let there: Vec<String> = s
        .inv
        .uninstall
        .iter()
        .flat_map(|r| &r.items)
        .map(|e| normalize(e.install_location.trim().trim_matches('"')))
        // One on a drive that isn't there now counts too.
        .filter(|d| d.len() > 3 && s.view.path_state(d) != residue_core::system::PathState::Missing)
        .collect();
    out.retain(|(dir, _)| !there.iter().any(|t| is_within(t, dir) || is_within(dir, t)));
    out
}

pub(crate) fn detect(s: &mut Scan) {
    let removed = folders_of_removed(s);
    if removed.is_empty() {
        return;
    }
    let read = s.classes().clone();
    s.cover("components_and_menus", read.as_ref());
    let Ok(read) = read else { return };
    for e in read.items {
        let programs: Option<Vec<String>> = e
            .commands
            .iter()
            .map(|c| match s.resolve(c) {
                CmdTarget::Path(p) => Some(p),
                _ => None,
            })
            .collect();
        let Some(programs) = programs.filter(|p| !p.is_empty()) else {
            continue;
        };
        let holds = |dir: &str| programs.iter().all(|p| is_within(p, dir));
        let Some((_, app)) = removed.iter().find(|(dir, _)| holds(dir)) else {
            continue;
        };
        let f = Finding::new(
            Target::RegKey {
                hive: e.hive,
                view: e.view,
                key: e.key.clone(),
            },
            app.clone(),
            EvidenceClass::Strong,
            60,
            vec![Evidence::new(
                EvidenceKind::StartsAppProgram,
                format!("Starts {}, in the folder of {app}", programs[0]),
            )],
            words(e.hive, &e.key, app),
        );
        let why = protect::shared_link(&f.target);
        let had = |h: &Finding| residue_core::app::same_target(&h.target, &f.target);
        if !s.findings.iter().any(had) {
            s.add_with(f, why);
        }
    }
}
