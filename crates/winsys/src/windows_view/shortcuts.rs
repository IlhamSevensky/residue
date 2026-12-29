//! Shortcuts in the Start menu, on the desktop and in Startup folders, for the
//! current user and for all users. Read with the shell's own link reader. Links and junctions inside the
//! folders are not followed.

use std::path::{Path, PathBuf};

use residue_core::paths::is_within;
use residue_core::system::*;
use windows::core::{GUID, PCWSTR};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{
    FOLDERID_CommonPrograms, FOLDERID_CommonStartup, FOLDERID_Desktop, FOLDERID_Programs,
    FOLDERID_PublicDesktop, FOLDERID_Startup, SHGetKnownFolderPath, KF_FLAG_DONT_VERIFY,
    SLGP_RAWPATH,
};

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::*;

use super::com::Com;
use super::wide;
use crate::link;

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
        // Their own programs can change most of these folders.
        let listed = crate::rights::with_usual_rights(|| {
            walk(Path::new(&root), 0, &mut files, &mut out.errors)
        });
        if listed.is_err() {
            out.errors.push(format!("{root}: could not be read"));
        }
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
                Ok(link) => out.items.push(ShortcutEntry {
                    path,
                    place,
                    ..link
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

/// Returns the raw target (unexpanded, empty if not a file) with what is given to it and, for
/// an advertised shortcut, its Windows Installer product code.
fn read_link(path: &str) -> Result<ShortcutEntry, String> {
    let entry = |target, msi_product| ShortcutEntry {
        path: String::new(),
        place: ShortcutPlace::StartMenu,
        target,
        msi_product,
        given: Vec::new(),
        folder: String::new(),
    };
    let bytes = link::bytes_of(Path::new(path)).map_err(|e| e.to_string())?;
    if let Some(code) = link::product_of(&bytes) {
        return Ok(entry(String::new(), Some(code)));
    }
    let mut buf = vec![0u16; 1024];
    let (mut given, mut folder) = (vec![0u16; 0x8000], vec![0u16; 0x8000]);
    let read = link::ask(&bytes, |link| {
        // SAFETY: a live object and buffers of their own size.
        unsafe {
            link.GetPath(&mut buf, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)?;
            link.GetArguments(&mut given)?;
            link.GetWorkingDirectory(&mut folder)
        }
    });
    read.map_err(|e| e.message())?;
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    if is_cut_off(len) {
        return Err("Its target is too long to read.".into());
    }
    let target = String::from_utf16_lossy(&buf[..len]);
    let target = moved_to(&bytes, &target).unwrap_or(target);
    let text = |b: &[u16]| {
        let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
        String::from_utf16_lossy(&b[..end])
    };
    let env = crate::places::variable;
    let given = residue_core::started::started_by(&text(&given), &env);
    let long = |p: String| crate::short::with_long_names(p);
    Ok(ShortcutEntry {
        given: given.into_iter().map(long).collect(),
        folder: long(residue_core::paths::expand_env(&text(&folder), &env)),
        ..entry(long(target), None)
    })
}

/// Where the target of a shortcut is now, when it isn't in its place any more: Windows gives
/// a file with a shortcut a mark that goes along when it is moved or renamed, and finds it
/// again by that. Only this PC's own drives are looked at.
fn moved_to(link: &[u8], target: &str) -> Option<String> {
    let target = &residue_core::paths::expand_env(target, &crate::places::variable);
    let there = |p: &str| match std::fs::symlink_metadata(p) {
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
        Ok(_) => true,
    };
    if !residue_core::paths::is_drive_absolute(target) || there(target) {
        return None;
    }
    let mark = mark_in(link)?;
    let own = target.chars().next()?.to_ascii_uppercase();
    let drives = std::iter::once(own).chain(('A'..='Z').filter(|d| *d != own));
    drives
        .filter(|d| is_fixed(*d))
        .find_map(|d| marked(d, mark))
}

/// The mark of a shortcut's target, from the part that Windows calls the tracker data.
fn mark_in(link: &[u8]) -> Option<GUID> {
    const HEAD: [u8; 16] = [0x60, 0, 0, 0, 3, 0, 0, 0xa0, 0x58, 0, 0, 0, 0, 0, 0, 0];
    let at = link.windows(HEAD.len()).position(|w| w == HEAD)?;
    // The name of a PC and the mark of a drive come first.
    let id = link.get(at + 48..at + 64)?;
    let part = |n: usize, len: usize| id.get(n..n + len);
    Some(GUID {
        data1: u32::from_le_bytes(part(0, 4)?.try_into().ok()?),
        data2: u16::from_le_bytes(part(4, 2)?.try_into().ok()?),
        data3: u16::from_le_bytes(part(6, 2)?.try_into().ok()?),
        data4: part(8, 8)?.try_into().ok()?,
    })
}

fn is_fixed(drive: char) -> bool {
    let root = wide(&format!(r"{drive}:\"));
    // SAFETY: a zero-terminated text that outlives the call. 3 is a fixed drive.
    unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) == 3 }
}

/// The place of the file with this mark on a drive.
fn marked(drive: char, mark: GUID) -> Option<String> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    let root = std::fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(format!(r"{drive}:\"))
        .ok()?;
    let id = FILE_ID_DESCRIPTOR {
        dwSize: size_of::<FILE_ID_DESCRIPTOR>() as u32,
        Type: ObjectIdType,
        Anonymous: FILE_ID_DESCRIPTOR_0 { ObjectId: mark },
    };
    let all = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
    let mut buf = [0u16; 2048];
    // SAFETY: a live handle and a live description with its own size; Windows writes at most
    // `buf.len()` characters, and the handle is closed once.
    let len = unsafe {
        let root = HANDLE(root.as_raw_handle());
        let how = FILE_FLAG_BACKUP_SEMANTICS;
        let h = OpenFileById(root, &id, FILE_READ_ATTRIBUTES.0, all, None, how).ok()?;
        let len = GetFinalPathNameByHandleW(h, &mut buf, FILE_NAME_NORMALIZED);
        let _ = CloseHandle(h);
        len as usize
    };
    let path = String::from_utf16_lossy(buf.get(..len).filter(|p| !p.is_empty())?);
    let path = path.trim_start_matches(r"\\?\").to_string();
    // One in the Recycle Bin isn't used.
    let gone = path.to_lowercase().contains(r"\$recycle.bin\");
    (residue_core::paths::is_drive_absolute(&path) && !gone).then_some(path)
}

/// Windows gives only the beginning of a longer target, which can be another program.
fn is_cut_off(length: usize) -> bool {
    length + 1 >= windows::Win32::Foundation::MAX_PATH as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A shortcut to a program that the person moved still works.
    #[test]
    fn a_target_that_was_moved_is_found_again() {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::System::Ioctl::*;
        let dir = std::env::temp_dir().join(format!("residue-moved-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Zephyr")).unwrap();
        let (old, new) = (dir.join("zephyr.exe"), dir.join(r"Zephyr\tool.exe"));
        std::fs::write(&old, b"x").unwrap();
        let mut id = FILE_OBJECTID_BUFFER::default();
        let file = std::fs::File::open(&old).unwrap();
        // SAFETY: a live handle and a buffer with its own size.
        unsafe {
            windows::Win32::System::IO::DeviceIoControl(
                HANDLE(file.as_raw_handle()),
                FSCTL_CREATE_OR_GET_OBJECT_ID,
                None,
                0,
                Some((&raw mut id).cast()),
                size_of::<FILE_OBJECTID_BUFFER>() as u32,
                Some(&mut 0),
                None,
            )
        }
        .unwrap();
        drop(file);
        let head = [0x60u8, 0, 0, 0, 3, 0, 0, 0xa0, 0x58, 0, 0, 0, 0, 0, 0, 0];
        let link = [&[1u8; 90][..], &head, &[0; 32], &id.ObjectId, &[0; 32]].concat();
        let find = || moved_to(&link, &old.to_string_lossy());
        assert_eq!(find(), None, "it is still there");
        std::fs::rename(&old, &new).unwrap();
        let found = find().expect("found again");
        assert!(found.ends_with(r"\Zephyr\tool.exe"), "{found}");
        // Also one that begins with a variable.
        let below = old.to_string_lossy().to_string();
        let home = std::env::var("USERPROFILE").unwrap();
        if let Some(rest) = below.strip_prefix(&home) {
            let target = format!("%USERPROFILE%{rest}");
            assert!(moved_to(&link, &target).is_some());
        }
        std::fs::remove_file(&new).unwrap();
        assert_eq!(find(), None);
        assert_eq!(mark_in(&head), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_long_target_is_no_other_program() {
        assert!(!is_cut_off(r"C:\Orbit\orbit.exe".len()));
        assert!(!is_cut_off(258) && is_cut_off(259));
    }
}
