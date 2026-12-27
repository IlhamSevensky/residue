//! Moving files and folders in and out of quarantine.
//!
//! A move is a rename on the same drive through one opened handle: what was
//! checked is what is moved, and either all of it moves or none of it.

use std::ffi::OsStr;
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use residue_core::paths::{is_judgeable, normalize, parent};
use residue_quarantine::{OpError, Saved};
use windows::core::PCWSTR;
use windows::Wdk::Storage::FileSystem::{FileRenameInformation, NtSetInformationFile};
use windows::Win32::Foundation::{RtlNtStatusToDosError, ERROR_ACCESS_DENIED, WIN32_ERROR};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::IO_STATUS_BLOCK;

use crate::{code, from_win, inuse, wide, Handle};

/// Shortcuts are tiny; anything bigger is not one and is never copied.
const MAX_COPY: u64 = 1024 * 1024;

pub(crate) fn io(e: std::io::Error) -> OpError {
    match e.raw_os_error() {
        Some(c) => crate::from_code(c as u32),
        None => OpError::Io(e.to_string()),
    }
}

pub fn present(path: &Path) -> Result<bool, OpError> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(io(e)),
    }
}

fn text(path: &Path) -> Result<&str, OpError> {
    match path.to_str() {
        Some(s) if is_judgeable(s) => Ok(s),
        _ => Err(OpError::Refused("Not a normal path on a drive.".into())),
    }
}

/// Opens the thing itself: never through a link at the end of the path.
fn open(path: &Path, access: u32, share: FILE_SHARE_MODE) -> Result<Handle, OpError> {
    let w = wide(verbatim(path));
    // SAFETY: `w` is zero-terminated and outlives the call.
    unsafe {
        CreateFileW(
            PCWSTR(w.as_ptr()),
            access,
            share,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            None,
        )
    }
    .map(Handle)
    .map_err(from_win)
}

/// `\\?\C:\...`, so names longer than 260 characters work.
fn verbatim(path: &Path) -> PathBuf {
    let s = path.as_os_str().to_string_lossy().replace('/', "\\");
    if s.starts_with(r"\\") {
        path.to_path_buf()
    } else {
        PathBuf::from(format!(r"\\?\{s}"))
    }
}

/// Refuses links and anything reached through one.
fn check_real(h: &Handle, path: &Path, folder: bool) -> Result<(), OpError> {
    let mut info = FILE_ATTRIBUTE_TAG_INFO::default();
    // SAFETY: the buffer is the size that is passed.
    unsafe {
        GetFileInformationByHandleEx(
            h.0,
            FileAttributeTagInfo,
            (&raw mut info).cast(),
            size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
        )
    }
    .map_err(from_win)?;
    if info.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(OpError::Refused(
            "This is a link or a cloud file, so it is left alone.".into(),
        ));
    }
    if (info.FileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0) != folder {
        return Err(OpError::Refused("It is not what the scan found.".into()));
    }
    let real = final_path(h)?;
    if normalize(&real) != normalize(text(path)?) {
        return Err(OpError::Refused(
            "It is reached through a link, so it is left alone.".into(),
        ));
    }
    Ok(())
}

/// The path Windows really has for an open handle, as `C:\...`.
fn final_path(h: &Handle) -> Result<String, OpError> {
    let mut buf = vec![0u16; 1024];
    loop {
        // SAFETY: Windows writes at most `buf.len()` characters.
        let n =
            unsafe { GetFinalPathNameByHandleW(h.0, &mut buf, GETFINALPATHNAMEBYHANDLE_FLAGS(0)) }
                as usize;
        if n == 0 {
            return Err(from_win(windows::core::Error::from_thread()));
        }
        if n < buf.len() {
            let s = String::from_utf16_lossy(&buf[..n]);
            return Ok(s.strip_prefix(r"\\?\").unwrap_or(&s).to_string());
        }
        buf.resize(n + 1, 0);
    }
}

/// Holds a folder open so that neither it nor anything above it can be renamed
/// or swapped for a link while we work inside it.
pub(crate) fn hold_folder(path: &Path) -> Result<Handle, OpError> {
    let h = open(
        path,
        FILE_READ_ATTRIBUTES.0 | FILE_LIST_DIRECTORY.0,
        FILE_SHARE_READ | FILE_SHARE_WRITE,
    )?;
    check_real(&h, path, true)?;
    Ok(h)
}

pub fn capture(path: &Path, folder: bool) -> Result<Saved, OpError> {
    let p = text(path)?;
    let h = open(
        path,
        FILE_READ_ATTRIBUTES.0,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
    )?;
    check_real(&h, path, folder)?;
    Ok(Saved::Path {
        name: residue_core::paths::file_name(p).to_string(),
    })
}

/// Moves `from` to `to`, which must not exist yet.
pub fn take(from: &Path, to: &Path, folder: bool) -> Result<(), OpError> {
    move_item(from, to, folder)
}

/// Moves an item from quarantine to its original place. Never overwrites.
pub fn put_back(kept: &Path, original: &Path, folder: bool) -> Result<(), OpError> {
    if present(original)? {
        return Err(OpError::Exists);
    }
    let up = parent(text(original)?).ok_or(OpError::Missing)?;
    let _held = make_folder(Path::new(&up))?;
    move_item(kept, original, folder)
}

/// Makes a folder and the missing ones above it, one at a time, and holds them. Never
/// through a link: someone could have put one where a folder of the app was.
pub(crate) fn make_folder(path: &Path) -> Result<Vec<Handle>, OpError> {
    let mut missing = vec![path.to_path_buf()];
    let mut held = Vec::new();
    while let Some(at) = missing.last() {
        match hold_folder(at) {
            Ok(h) => {
                held.push(h);
                missing.pop();
                break;
            }
            Err(OpError::Missing) => {
                let up = at.parent().ok_or(OpError::Missing)?.to_path_buf();
                missing.push(up);
            }
            Err(e) => return Err(e),
        }
    }
    while let Some(at) = missing.pop() {
        match fs::create_dir(verbatim(&at)) {
            Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(io(e)),
            _ => held.push(hold_folder(&at)?),
        }
    }
    Ok(held)
}

fn same_drive(a: &Path, b: &Path) -> Result<bool, OpError> {
    let letter = |p: &Path| text(p).map(|s| s.as_bytes()[0].to_ascii_lowercase());
    Ok(letter(a)? == letter(b)?)
}

fn move_item(from: &Path, to: &Path, folder: bool) -> Result<(), OpError> {
    if !same_drive(from, to)? {
        return if folder {
            Err(OpError::Refused(
                "It is on another drive than Quarantine.".into(),
            ))
        } else {
            copy_small(from, to)
        };
    }
    // Windows lets a folder move while a program in it runs, so this is asked.
    let running = inuse::running_inside(text(from)?);
    if !running.is_empty() {
        return Err(OpError::InUse(inuse::names(&running)));
    }
    let _from_parent = hold_folder(above(from)?)?;
    let to_parent = hold_folder(above(to)?)?;
    let name = to.file_name().ok_or(OpError::Missing)?;
    let h = open(
        from,
        DELETE.0 | FILE_READ_ATTRIBUTES.0 | SYNCHRONIZE.0,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
    )
    .map_err(|e| name_users(e, from))?;
    check_real(&h, from, folder)?;
    rename(&h, &to_parent, name).map_err(|e| {
        // The handle already proves that we may delete it, so "access denied"
        // here means something inside is open.
        if code(&e) == ERROR_ACCESS_DENIED.0 {
            name_users(OpError::InUse(Vec::new()), from)
        } else {
            name_users(from_win(e), from)
        }
    })
}

fn above(path: &Path) -> Result<&Path, OpError> {
    path.parent().ok_or(OpError::Missing)
}

fn name_users(e: OpError, path: &Path) -> OpError {
    match e {
        OpError::InUse(_) => OpError::InUse(inuse::who_uses(path)),
        e => e,
    }
}

/// Moves what the handle stands for into the folder `into`, as `name`. Fails if there is
/// something already. The folder is told by its handle and not by its path, because an
/// empty one can turn into a link even while it is held.
fn rename(h: &Handle, into: &Handle, name: &OsStr) -> windows::core::Result<()> {
    let name: Vec<u16> = name.encode_wide().collect();
    let head = std::mem::offset_of!(FILE_RENAME_INFO, FileName);
    let bytes = (head + (name.len() + 1) * 2).max(size_of::<FILE_RENAME_INFO>());
    // u64 elements, so the buffer is aligned for the struct's handle.
    let mut buf = vec![0u64; bytes.div_ceil(8)];
    let info = buf.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    let mut done = IO_STATUS_BLOCK::default();
    // SAFETY: the buffer is zeroed, aligned and big enough for the header, the
    // name and a final zero. All zero also means "do not replace".
    unsafe {
        (*info).RootDirectory = into.0;
        (*info).FileNameLength = (name.len() * 2) as u32;
        std::ptr::copy_nonoverlapping(
            name.as_ptr(),
            buf.as_mut_ptr().cast::<u8>().add(head).cast::<u16>(),
            name.len(),
        );
        let status = NtSetInformationFile(
            h.0,
            &mut done,
            buf.as_ptr().cast(),
            bytes as u32,
            FileRenameInformation,
        );
        if status.is_ok() {
            return Ok(());
        }
        Err(windows::core::Error::from(WIN32_ERROR(
            RtlNtStatusToDosError(status),
        )))
    }
}

/// For a shortcut on another drive than quarantine: copy, compare, then delete.
fn copy_small(from: &Path, to: &Path) -> Result<(), OpError> {
    let read = |p: &Path| -> Result<Vec<u8>, OpError> {
        let f = fs::File::open(p).map_err(io)?;
        if f.metadata().map_err(io)?.len() > MAX_COPY {
            return Err(OpError::Refused("Too big for a shortcut.".into()));
        }
        let mut b = Vec::new();
        f.take(MAX_COPY).read_to_end(&mut b).map_err(io)?;
        Ok(b)
    };
    let _from_parent = hold_folder(above(from)?)?;
    let _to_parent = hold_folder(above(to)?)?;
    let h = open(from, FILE_READ_ATTRIBUTES.0, FILE_SHARE_READ)?;
    check_real(&h, from, false)?;
    let bytes = read(from)?;
    let mut out = fs::File::create_new(to).map_err(io)?;
    let copied = out
        .write_all(&bytes)
        .and_then(|()| out.sync_all())
        .map_err(io);
    drop(out);
    let done = copied.and_then(|()| {
        if read(to)? != bytes {
            return Err(OpError::Io("The copy is not the same.".into()));
        }
        drop(h);
        fs::remove_file(from).map_err(io)
    });
    if done.is_err() {
        let _ = fs::remove_file(to);
    }
    done
}

/// Deletes a folder in quarantine. Links inside it are deleted, not followed.
pub fn delete_tree(path: &Path) -> Result<(), OpError> {
    match fs::remove_dir_all(verbatim(path)) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        r => r.map_err(io),
    }
}

/// Has Windows delete a file or an empty folder the next time it starts.
pub(crate) fn delete_at_restart(path: &Path) {
    let w = wide(path);
    // SAFETY: a zero-terminated path; no new name means "delete".
    let _ = unsafe {
        MoveFileExW(
            PCWSTR(w.as_ptr()),
            PCWSTR::null(),
            MOVEFILE_DELAY_UNTIL_REBOOT,
        )
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn room(name: &str) -> PathBuf {
        let base = std::env::temp_dir().join(format!("residue-{name}-{}", std::process::id()));
        // The runner's temp path can hold a short name such as RUNNER~1.
        fs::create_dir_all(&base).unwrap();
        let base = fs::canonicalize(&base).unwrap();
        PathBuf::from(base.to_str().unwrap().trim_start_matches(r"\\?\"))
    }

    /// Turns an empty folder into a junction, as another program could at any moment.
    fn turn_into_link(folder: &Path, to: &Path) {
        const SET_REPARSE_POINT: u32 = 0x0009_00A4;
        let real: Vec<u16> = OsStr::new(&format!(r"\??\{}", to.display()))
            .encode_wide()
            .collect();
        let bytes = (real.len() * 2) as u16;
        let mut data = 0xA000_0003u32.to_le_bytes().to_vec();
        // Lengths: the rest, then both names; the second one is empty.
        for n in [8 + bytes + 4, 0, 0, bytes, bytes + 2, 0] {
            data.extend(n.to_le_bytes());
        }
        data.extend(real.iter().chain(&[0, 0]).flat_map(|c| c.to_le_bytes()));
        let all = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
        let h = open(folder, FILE_WRITE_ATTRIBUTES.0, all).unwrap();
        // SAFETY: a live handle, and a buffer with its own length.
        unsafe {
            windows::Win32::System::IO::DeviceIoControl(
                h.0,
                SET_REPARSE_POINT,
                Some(data.as_ptr().cast()),
                data.len() as u32,
                None,
                0,
                None,
                None,
            )
        }
        .unwrap();
        assert!(fs::symlink_metadata(folder).unwrap().is_symlink());
    }

    #[test]
    fn a_folder_that_turns_into_a_link_leads_nowhere() {
        let base = room("turn");
        let [item, into, elsewhere] = ["item", "into", "elsewhere"].map(|n| base.join(n));
        for d in [&item, &into, &elsewhere] {
            fs::create_dir(d).unwrap();
        }
        fs::write(item.join("a.txt"), b"alpha").unwrap();
        let held = hold_folder(&into).unwrap();
        let h = open(
            &item,
            DELETE.0 | SYNCHRONIZE.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        )
        .unwrap();
        turn_into_link(&into, &elsewhere);
        let moved = rename(&h, &held, OsStr::new("item"));
        println!("{moved:?}");
        assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
        drop((h, held));
        assert!(hold_folder(&into).is_err());
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn missing_folders_are_never_made_through_a_link() {
        let base = room("make");
        let [maker, elsewhere] = ["Maker", "elsewhere"].map(|n| base.join(n));
        fs::create_dir(&elsewhere).unwrap();
        let deep = maker.join("Harbor").join("Data");
        assert_eq!(make_folder(&deep).unwrap().len(), 4);
        assert!(deep.is_dir());
        fs::remove_dir_all(maker.join("Harbor")).unwrap();
        turn_into_link(&maker, &elsewhere);
        assert!(matches!(make_folder(&deep), Err(OpError::Refused(_))));
        assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
        fs::remove_dir(&maker).unwrap();
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_held_folder_and_its_parents_stay_where_they_are() {
        let base = room("hold");
        let deep = base.join("a").join("b");
        fs::create_dir_all(&deep).unwrap();
        let held = hold_folder(&deep).unwrap();
        for (from, to) in [
            (deep.clone(), base.join("a").join("c")),
            (base.join("a"), base.join("z")),
        ] {
            assert!(fs::rename(&from, &to).is_err(), "{from:?} was renamed");
        }
        // Working inside the held folder is still possible.
        fs::write(deep.join("x"), b"x").unwrap();
        fs::rename(deep.join("x"), deep.join("y")).unwrap();
        drop(held);
        fs::rename(base.join("a"), base.join("z")).unwrap();
        fs::remove_dir_all(&base).unwrap();
    }
}
