//! Shortcuts in the Start menu, on the desktop and in Startup folders, for the
//! current user and for all users. Read with the shell's own link reader, and
//! Windows Installer for advertised shortcuts. Links and junctions inside the
//! folders are not followed.

use std::path::{Path, PathBuf};

use residue_core::paths::is_within;
use residue_core::system::*;
use windows::core::{Interface, GUID, PCWSTR, PWSTR};
use windows::Win32::System::ApplicationInstallationAndServicing::MsiGetShortcutTargetW;
use windows::Win32::System::Com::{
    CoCreateInstance, CoTaskMemFree, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ,
};
use windows::Win32::UI::Shell::{
    FOLDERID_CommonPrograms, FOLDERID_CommonStartup, FOLDERID_Desktop, FOLDERID_Programs,
    FOLDERID_PublicDesktop, FOLDERID_Startup, IShellLinkW, SHGetKnownFolderPath, ShellLink,
    KF_FLAG_DONT_VERIFY, SLGP_RAWPATH,
};

use super::com::Com;
use super::wide;

/// How deep to look inside a Start menu folder.
const MAX_DEPTH: usize = 6;

fn known(id: &GUID) -> Option<String> {
    // SAFETY: Windows allocates the text, which is freed once.
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.filter(|s| !s.is_empty())
    }
}

pub fn read() -> Result<Read<ShortcutEntry>, SourceError> {
    let _com = Com::init();

    let startup: Vec<String> = [&FOLDERID_Startup, &FOLDERID_CommonStartup]
        .into_iter()
        .filter_map(known)
        .collect();
    let roots = [
        (&FOLDERID_Programs, ShortcutPlace::StartMenu),
        (&FOLDERID_CommonPrograms, ShortcutPlace::StartMenu),
        (&FOLDERID_Startup, ShortcutPlace::Startup),
        (&FOLDERID_CommonStartup, ShortcutPlace::Startup),
        (&FOLDERID_Desktop, ShortcutPlace::Desktop),
        (&FOLDERID_PublicDesktop, ShortcutPlace::Desktop),
    ];
    let mut out = Read::default();
    let mut seen = std::collections::HashSet::new();
    let mut any_root = false;
    for (id, place) in roots {
        let Some(root) = known(id) else {
            out.errors
                .push(format!("A {place:?} folder could not be located"));
            continue;
        };
        any_root = true;
        let mut files = Vec::new();
        walk(Path::new(&root), 0, &mut files, &mut out.errors);
        for f in files {
            let path = f.to_string_lossy().to_string();
            if !seen.insert(path.to_lowercase()) {
                continue;
            }
            // The Start menu walk also passes through the Startup folders.
            let place = if place == ShortcutPlace::StartMenu
                && startup.iter().any(|s| is_within(&path, s))
            {
                ShortcutPlace::Startup
            } else {
                place
            };
            match read_link(&path) {
                Ok((target, msi_product)) => out.items.push(ShortcutEntry {
                    path,
                    place,
                    target,
                    msi_product,
                }),
                Err(e) => out.errors.push(format!("{path}: {e}")),
            }
        }
    }
    if !any_root {
        return Err(SourceError::new("No shortcut folders could be located"));
    }
    Ok(out)
}

fn walk(dir: &Path, depth: usize, files: &mut Vec<PathBuf>, errors: &mut Vec<String>) {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) => {
            if depth == 0 && e.kind() == std::io::ErrorKind::NotFound {
                return;
            }
            errors.push(format!("{}: {}", dir.display(), e));
            return;
        }
    };
    for e in entries.flatten() {
        let Ok(t) = e.file_type() else { continue };
        // file_type does not follow links: a symlink or junction is skipped.
        if t.is_symlink() {
            continue;
        }
        let p = e.path();
        if t.is_dir() {
            if depth < MAX_DEPTH {
                walk(&p, depth + 1, files, errors);
            }
        } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) {
            files.push(p);
        }
    }
}

/// Returns the raw target (unexpanded, empty if not a file) and, for an
/// advertised shortcut, its Windows Installer product code.
fn read_link(path: &str) -> Result<(String, Option<String>), String> {
    let w = wide(path);
    // SAFETY: `w` is zero-terminated, the buffers have the documented sizes, and COM is
    // on for this thread.
    unsafe {
        let mut product = [0u16; 39];
        let r = MsiGetShortcutTargetW(
            PCWSTR(w.as_ptr()),
            Some(PWSTR(product.as_mut_ptr())),
            None,
            None,
        );
        if r == 0 {
            let len = product
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(product.len());
            let code = String::from_utf16_lossy(&product[..len]);
            if !code.is_empty() {
                return Ok((String::new(), Some(code)));
            }
        }
        let link: IShellLinkW =
            CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(|e| e.message())?;
        let file: IPersistFile = link.cast().map_err(|e| e.message())?;
        file.Load(PCWSTR(w.as_ptr()), STGM_READ)
            .map_err(|e| e.message())?;
        let mut buf = vec![0u16; 1024];
        link.GetPath(&mut buf, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)
            .map_err(|e| e.message())?;
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Ok((String::from_utf16_lossy(&buf[..len]), None))
    }
}
