//! Folders that are empty once the app is gone.

use residue_core::app::*;
use residue_core::names::{clean_app_name, clean_publisher};
use residue_core::paths::{file_name, normalize, parent};
use residue_core::*;

use super::record::named_after;
use crate::unclaimed::{holds_no_files, is_system_dir, key, left_alone_by_name, menu_roots, roots};
use crate::Scan;

/// Start menu folders that the app's shortcuts were in and that are empty now.
pub(crate) fn empty_menu_folders(s: &Scan, rec: &AppRecord) -> Vec<(String, FolderFacts)> {
    let menus: Vec<String> = menu_roots(s).iter().map(|r| normalize(r)).collect();
    let mut out: Vec<(String, FolderFacts)> = Vec::new();
    for i in &rec.items {
        let Target::Shortcut { path } = &i.target else {
            continue;
        };
        let Some(dir) = parent(path) else { continue };
        if !parent(&dir).is_some_and(|p| menus.contains(&normalize(&p)))
            || out.iter().any(|(p, _)| normalize(p) == normalize(&dir))
            || protect::is_windows_menu_folder(file_name(&dir))
            || is_system_dir(file_name(&dir))
            || !holds_no_files(s, &dir, 3)
        {
            continue;
        }
        if let Some(c) = s.view.folder_facts(&dir) {
            out.push((dir, c));
        }
    }
    out
}

/// The empty folder that an app's own folder was in, such as `Pinecone` for
/// `Pinecone\Reel`: directly in Program Files or AppData, with the name of the
/// app or its maker, and used by nobody else.
pub(crate) fn empty_parents(
    s: &Scan,
    rec: &AppRecord,
    others: &crate::unclaimed::Alive,
) -> Vec<(String, FolderFacts)> {
    let mut names = vec![
        clean_app_name(&rec.app.name),
        clean_publisher(&rec.app.publisher),
    ];
    names.retain(|n| key(n).len() >= 3);
    let roots: Vec<String> = roots(s).iter().map(|r| normalize(r)).collect();
    let mut out: Vec<(String, FolderFacts)> = Vec::new();
    for up in crate::review::folders(rec).iter().filter_map(|f| parent(f)) {
        let name = file_name(&up);
        let target = Target::Folder { path: up.clone() };
        if !parent(&up).is_some_and(|p| roots.contains(&normalize(&p)))
            || out.iter().any(|(p, _)| normalize(p) == normalize(&up))
            || rec.has(&target)
            || is_system_dir(name)
            || left_alone_by_name(name).is_some()
            || !named_after(name, &names)
            || protect::check(&target, &s.config.roots).is_some()
            || others.claim(Some(&up), name).is_some()
        {
            continue;
        }
        let no_folders = s.view.list_dirs(&up).is_ok_and(|d| d.is_empty());
        if let Some(c) = s.view.folder_facts(&up) {
            if no_folders && c.complete && c.files == 0 && c.cloud == 0 {
                out.push((up, c));
            }
        }
    }
    out
}
