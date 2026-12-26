//! Moving files and folders in and out of quarantine.
//!
//! A move is a rename on the same drive through one opened handle: what was
//! checked is what is moved, and either all of it moves or none of it.

use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

use residue_core::paths::{is_judgeable, normalize, parent};
use residue_quarantine::{OpError, Saved};
use windows::core::PCWSTR;
use windows::Win32::Foundation::ERROR_ACCESS_DENIED;
use windows::Win32::Storage::FileSystem::*;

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
    fs::create_dir_all(&up).map_err(io)?;
    move_item(kept, original, folder)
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
    let up = |p: &Path| p.parent().map(Path::to_path_buf).ok_or(OpError::Missing);
    let _from_parent = hold_folder(&up(from)?)?;
    let _to_parent = hold_folder(&up(to)?)?;
    let h = open(
        from,
        DELETE.0 | FILE_READ_ATTRIBUTES.0 | SYNCHRONIZE.0,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
    )
    .map_err(|e| name_users(e, from))?;
    check_real(&h, from, folder)?;
    rename(&h, to).map_err(|e| {
        // The handle already proves that we may delete it, so "access denied"
        // here means something inside is open.
        if code(&e) == ERROR_ACCESS_DENIED.0 {
            name_users(OpError::InUse(Vec::new()), from)
        } else {
            name_users(from_win(e), from)
        }
    })
}

fn name_users(e: OpError, path: &Path) -> OpError {
    match e {
        OpError::InUse(_) => OpError::InUse(inuse::who_uses(path)),
        e => e,
    }
}

/// Renames through the handle. Fails if `to` exists.
fn rename(h: &Handle, to: &Path) -> windows::core::Result<()> {
    let name: Vec<u16> = {
        let mut w = wide(verbatim(to));
        w.pop();
        w
    };
    let head = std::mem::offset_of!(FILE_RENAME_INFO, FileName);
    let bytes = (head + (name.len() + 1) * 2).max(size_of::<FILE_RENAME_INFO>());
    // u64 elements, so the buffer is aligned for the struct's handle.
    let mut buf = vec![0u64; bytes.div_ceil(8)];
    let info = buf.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // SAFETY: the buffer is zeroed, aligned and big enough for the header, the
    // name and a final zero. All zero also means "do not replace".
    unsafe {
        (*info).FileNameLength = (name.len() * 2) as u32;
        std::ptr::copy_nonoverlapping(
            name.as_ptr(),
            buf.as_mut_ptr().cast::<u8>().add(head).cast::<u16>(),
            name.len(),
        );
        SetFileInformationByHandle(h.0, FileRenameInfo, buf.as_ptr().cast(), bytes as u32)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_folder_and_its_parents_stay_where_they_are() {
        let base = std::env::temp_dir().join(format!("residue-hold-{}", std::process::id()));
        // The runner's temp path can hold a short name such as RUNNER~1.
        fs::create_dir_all(&base).unwrap();
        let base = fs::canonicalize(&base).unwrap();
        let base = PathBuf::from(base.to_str().unwrap().trim_start_matches(r"\\?\"));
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
