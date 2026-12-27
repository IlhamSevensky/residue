//! Which programs have a file open, as Windows' Restart Manager tells it. It only looks.

use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::ERROR_MORE_DATA;
use windows::Win32::System::RestartManager::*;

/// Names of the programs that have `path`, or a file inside it, open. Windows can only be
/// asked about files, so at most `most` are looked at. With `apps_only`, Explorer and
/// services are left out: Windows' search and an antivirus look into every folder. Empty
/// when Windows can't tell.
pub fn who_has_open(path: &Path, most: usize, apps_only: bool) -> Vec<String> {
    let mut files = Vec::new();
    collect(path, most, &mut files);
    let mut names = restart_manager(&files, apps_only);
    names.sort();
    names.dedup();
    names
}

fn text(buf: &[u16]) -> String {
    let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

fn collect(path: &Path, most: usize, out: &mut Vec<PathBuf>) {
    let mut stack = vec![path.to_path_buf()];
    while let Some(p) = stack.pop() {
        if out.len() >= most {
            return;
        }
        let Ok(md) = std::fs::symlink_metadata(&p) else {
            continue;
        };
        if md.is_file() {
            out.push(p);
        } else if md.is_dir() {
            stack.extend(
                std::fs::read_dir(&p)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|e| e.path()),
            );
        }
    }
}

fn restart_manager(files: &[PathBuf], apps_only: bool) -> Vec<String> {
    if files.is_empty() {
        return Vec::new();
    }
    let wides: Vec<Vec<u16>> = files
        .iter()
        .map(|f| f.as_os_str().encode_wide().chain([0]).collect())
        .collect();
    let names: Vec<PCWSTR> = wides.iter().map(|w| PCWSTR(w.as_ptr())).collect();
    let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
    let mut session = 0u32;
    // SAFETY: the key buffer has the documented size; every name is zero-terminated
    // and lives until the session ends.
    unsafe {
        if RmStartSession(&mut session, None, PWSTR(key.as_mut_ptr())).0 != 0 {
            return Vec::new();
        }
        let mut found = Vec::new();
        if RmRegisterResources(session, Some(&names), None, None).0 == 0 {
            let mut room = 16u32;
            for _ in 0..4 {
                let mut list = vec![RM_PROCESS_INFO::default(); room as usize];
                let (mut needed, mut count, mut reasons) = (0u32, room, 0u32);
                let e = RmGetList(
                    session,
                    &mut needed,
                    &mut count,
                    Some(list.as_mut_ptr()),
                    &mut reasons,
                );
                if e == ERROR_MORE_DATA {
                    room = needed + 8;
                    continue;
                }
                if e.0 == 0 {
                    found = list[..count as usize]
                        .iter()
                        .filter(|p| {
                            // `RmCritical` counts as an app: it is also what Windows
                            // says of one that this person may not close.
                            !apps_only || ![RmExplorer, RmService].contains(&p.ApplicationType)
                        })
                        .map(|p| text(&p.strAppName))
                        .filter(|n| !n.is_empty())
                        .collect();
                }
                break;
            }
        }
        let _ = RmEndSession(session);
        found
    }
}
