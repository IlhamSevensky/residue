//! Which programs are using a file or folder.

use std::path::Path;

use residue_core::paths::is_within;

use crate::account::with_own_rights;

/// Windows can only be asked about files, so this many are looked at per folder.
const MAX_FILES: usize = 4_000;

/// Programs started from inside `folder`.
pub fn running_inside(folder: &str) -> Vec<String> {
    with_own_rights(residue_winsys::running_programs)
        .into_iter()
        .filter(|p| is_within(p, folder))
        .collect()
}

/// The process numbers of programs started from inside `folder`.
pub fn processes_inside(folder: &str) -> Vec<u32> {
    with_own_rights(residue_winsys::processes)
        .into_iter()
        .filter(|(_, _, p)| is_within(p, folder))
        .map(|(pid, _, _)| pid)
        .collect()
}

/// File names of programs, each once.
pub fn names(programs: &[String]) -> Vec<String> {
    let mut out: Vec<String> = programs
        .iter()
        .map(|p| residue_core::paths::file_name(p).to_string())
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Names of the programs that have `path`, or a file inside it, open. Empty when
/// Windows can't tell.
pub fn who_uses(path: &Path) -> Vec<String> {
    let mut names = names(&running_inside(&path.to_string_lossy()));
    if names.is_empty() {
        names = with_own_rights(|| residue_winsys::who_has_open(path, MAX_FILES, false));
    }
    names
}
