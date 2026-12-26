//! Which programs are using a file or folder.

use std::path::{Path, PathBuf};

use residue_core::paths::is_within;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::ERROR_MORE_DATA;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::RestartManager::*;
use windows::Win32::System::Threading::*;

use crate::{from_wide, wide, Handle};

/// Windows can only be asked about files, so this many are looked at per folder.
const MAX_FILES: usize = 4_000;

/// Full paths of the programs running right now, as far as this user may see them.
pub fn running() -> Vec<String> {
    let mut out = Vec::new();
    // SAFETY: plain snapshot calls with a correctly sized entry.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).map(Handle) else {
            return out;
        };
        let mut e = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snap.0, &mut e).is_ok();
        while more {
            if let Some(p) = image_path(e.th32ProcessID) {
                out.push(p);
            }
            more = Process32NextW(snap.0, &mut e).is_ok();
        }
    }
    out.sort();
    out.dedup();
    out
}

fn image_path(pid: u32) -> Option<String> {
    let mut buf = vec![0u16; 32_768];
    let mut n = buf.len() as u32;
    // SAFETY: `n` holds the buffer's size.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
            .map(Handle)
            .ok()?;
        QueryFullProcessImageNameW(h.0, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n)
            .ok()?;
    }
    Some(String::from_utf16_lossy(&buf[..n as usize]))
}

/// Programs started from inside `folder`.
pub fn running_inside(folder: &str) -> Vec<String> {
    running()
        .into_iter()
        .filter(|p| is_within(p, folder))
        .collect()
}

/// Names of the programs that have `path`, or a file inside it, open. Empty when
/// Windows can't tell.
pub fn who_uses(path: &Path) -> Vec<String> {
    let mut names: Vec<String> = running_inside(&path.to_string_lossy())
        .iter()
        .map(|p| residue_core::paths::file_name(p).to_string())
        .collect();
    if names.is_empty() {
        let mut files = Vec::new();
        collect(path, &mut files);
        names = restart_manager(&files);
    }
    names.sort();
    names.dedup();
    names
}

fn collect(path: &Path, out: &mut Vec<PathBuf>) {
    let mut stack = vec![path.to_path_buf()];
    while let Some(p) = stack.pop() {
        if out.len() >= MAX_FILES {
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

fn restart_manager(files: &[PathBuf]) -> Vec<String> {
    if files.is_empty() {
        return Vec::new();
    }
    let wides: Vec<Vec<u16>> = files.iter().map(wide).collect();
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
                        .map(|p| from_wide(&p.strAppName))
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
