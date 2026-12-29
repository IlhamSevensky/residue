//! Moving files and folders in and out of quarantine.
//!
//! A move is a rename on the same drive through one opened handle: what was
//! checked is what is moved, and either all of it moves or none of it.

use std::ffi::OsStr;
use std::fs;
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};

use residue_core::paths::{is_judgeable, normalize, parent};
use residue_quarantine::{OpError, Saved};
use windows::core::{PCWSTR, PWSTR};
use windows::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows::Wdk::Storage::FileSystem::{
    FileRenameInformation, NtCreateFile, NtSetInformationFile, FILE_CREATE, FILE_DIRECTORY_FILE,
    FILE_NON_DIRECTORY_FILE, FILE_OPEN_REPARSE_POINT, FILE_SYNCHRONOUS_IO_NONALERT,
    NTCREATEFILE_CREATE_OPTIONS,
};
use windows::Win32::Foundation::{
    RtlNtStatusToDosError, ERROR_ACCESS_DENIED, HANDLE, OBJ_CASE_INSENSITIVE, OBJ_DONT_REPARSE,
    UNICODE_STRING, WIN32_ERROR,
};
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
    real_path(h.0)
}

pub(crate) fn path_of(f: &fs::File) -> Result<String, OpError> {
    real_path(HANDLE(f.as_raw_handle()))
}

fn real_path(h: HANDLE) -> Result<String, OpError> {
    let mut buf = vec![0u16; 1024];
    loop {
        // SAFETY: Windows writes at most `buf.len()` characters.
        let n = unsafe { GetFinalPathNameByHandleW(h, &mut buf, GETFINALPATHNAMEBYHANDLE_FLAGS(0)) }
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

/// The place that a path really leads to, through every link, also one whose folder is gone.
/// What isn't there yet is taken as it is written, below the lowest folder that is.
pub(crate) fn leads_to(path: &Path) -> Option<String> {
    // Windows follows no more in one path either.
    const MOST: usize = 63;
    let mut path = path.to_path_buf();
    for _ in 0..MOST {
        match one_link_on(&path)? {
            Way::Goes(on) => path = on,
            Way::Ends(real) => return Some(real),
        }
    }
    None
}

enum Way {
    Goes(PathBuf),
    Ends(String),
}

fn one_link_on(path: &Path) -> Option<Way> {
    use std::os::windows::fs::OpenOptionsExt;
    let look = |p: &Path| {
        fs::OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES.0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
            .open(p)
    };
    let join = |at: PathBuf, rest: &Path| match rest.as_os_str().is_empty() {
        true => at,
        false => at.join(rest),
    };
    for at in path.ancestors() {
        let rest = path.strip_prefix(at).ok()?;
        if let Ok(file) = look(at) {
            let real = join(path_of(&file).ok()?.into(), rest);
            return Some(Way::Ends(real.to_string_lossy().into_owned()));
        }
        if let Ok(to) = fs::read_link(at) {
            return Some(Way::Goes(join(at.parent()?.join(to), rest)));
        }
    }
    None
}

/// What tells this file or folder from every other one, also from one that takes its name later.
/// It stays the same when it is moved on the same drive.
pub(crate) fn identity(path: &Path) -> Result<String, OpError> {
    let all = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
    identity_of(&open(path, FILE_READ_ATTRIBUTES.0, all)?)
}

/// The same for an open one.
fn identity_of(h: &Handle) -> Result<String, OpError> {
    let mut id = FILE_ID_INFO::default();
    // SAFETY: the buffer is the size that is passed.
    unsafe {
        let size = size_of::<FILE_ID_INFO>() as u32;
        GetFileInformationByHandleEx(h.0, FileIdInfo, (&raw mut id).cast(), size)
    }
    .map_err(from_win)?;
    let number = u128::from_le_bytes(id.FileId.Identifier);
    Ok(format!("{:x}-{number:x}", id.VolumeSerialNumber))
}

/// Where the links in a kept folder lead to, seen from the place it had.
pub(crate) fn links_in(kept: &Path, original: &Path) -> Result<Vec<String>, OpError> {
    let mut out = Vec::new();
    let mut folders = vec![(kept.to_path_buf(), original.to_path_buf())];
    while let Some((dir, was)) = folders.pop() {
        for e in fs::read_dir(&dir).map_err(io)? {
            let e = e.map_err(io)?;
            let kind = e.file_type().map_err(io)?;
            if kind.is_symlink() {
                let to = match fs::read_link(e.path()) {
                    // Of another kind, such as one that only Linux programs follow.
                    Err(_) if fs::metadata(e.path()).is_err() => continue,
                    to => was.join(to.map_err(io)?),
                };
                out.push(leads_to(&to).unwrap_or_else(|| to.to_string_lossy().into_owned()));
            } else if kind.is_dir() {
                folders.push((e.path(), was.join(e.file_name())));
            }
        }
    }
    Ok(out)
}

/// Writes a file for a program that has no lesser rights to do it with, in a folder that others
/// may be able to change. They could lead its name to another file: with a link in its place, or
/// by turning an empty folder into one.
pub fn write_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind, Write};
    const NETWORK: &str = r"\\?\UNC\";
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(ErrorKind::InvalidInput.into());
    };
    let dir = fs::canonicalize(if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    })?;
    let dir = dir.to_string_lossy().into_owned();
    if dir.starts_with(NETWORK) {
        return residue_core::keep::replace(path, bytes);
    }
    let dir = Path::new(dir.strip_prefix(r"\\?\").unwrap_or(&dir));
    let other = |e: OpError| Error::other(e.to_string());
    let held = hold_folder(dir).map_err(other)?;
    // Whatever becomes of the folder's name, all of this stays in the folder that is held.
    let me = std::process::id();
    let mut tries = 0u32;
    let mut file = loop {
        let mut new = name.to_os_string();
        new.push(format!(".{me:x}-{tries:x}.tmp"));
        match new_file(&held, &new) {
            Err(OpError::Exists) if tries < 100 => tries += 1,
            r => break r.map_err(other)?,
        }
    };
    let done = file
        .write_all(bytes)
        .and_then(|()| file.sync_all())
        .and_then(|()| {
            let h = HANDLE(file.as_raw_handle());
            Ok(rename_to(h, &held, name, true)?)
        });
    if done.is_err() {
        let _ = delete(&file);
    }
    done
}

/// Opens the folder that a person chose, wherever it is, to make something in it.
pub(crate) fn open_chosen(path: &Path) -> Result<fs::File, OpError> {
    let w = wide(path.canonicalize().map_err(io)?);
    let access = FILE_READ_ATTRIBUTES.0 | FILE_LIST_DIRECTORY.0;
    // SAFETY: `w` is zero-terminated and outlives the call.
    let h = unsafe {
        CreateFileW(
            PCWSTR(w.as_ptr()),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        )
    };
    h.map(|h| as_file(Handle(h))).map_err(from_win)
}

/// Makes a new folder or file in the one that is open, and keeps it from getting another name
/// or being swapped for a link for as long as it is open itself.
pub(crate) fn new_in(folder: &fs::File, name: &OsStr, is_file: bool) -> Result<fs::File, OpError> {
    let parent = Handle(HANDLE(folder.as_raw_handle()));
    let made = match is_file {
        true => new_file(&parent, name),
        false => {
            let access = FILE_READ_ATTRIBUTES | FILE_LIST_DIRECTORY | SYNCHRONIZE;
            let share = FILE_SHARE_READ | FILE_SHARE_WRITE;
            make_new(&parent, name, access, share, FILE_DIRECTORY_FILE).map(as_file)
        }
    };
    // It is the caller's to close.
    std::mem::forget(parent);
    made
}

/// A new file to write to, which nobody else can move or delete meanwhile.
fn new_file(folder: &Handle, name: &OsStr) -> Result<fs::File, OpError> {
    let access = FILE_GENERIC_WRITE | DELETE | SYNCHRONIZE;
    make_new(
        folder,
        name,
        access,
        FILE_SHARE_READ,
        FILE_NON_DIRECTORY_FILE,
    )
    .map(as_file)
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

/// Who may do what with a file or folder, or `None` for a link and what is behind one. It
/// only looks, so no program that has it open can keep this from working.
pub(crate) fn sddl_of_real(path: &Path, folder: bool) -> Result<Option<String>, OpError> {
    let all = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
    let h = open(path, FILE_READ_ATTRIBUTES.0 | READ_CONTROL.0, all)?;
    match check_real(&h, path, folder) {
        Ok(()) => crate::machine::handle_sddl(&h).map(Some),
        Err(OpError::Refused(_)) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Opens something in quarantine to copy it. Others can have a right to change what is in
/// a kept folder, so it is never a link.
pub(crate) fn open_kept(path: &Path, folder: bool) -> Result<fs::File, OpError> {
    let what = match folder {
        true => FILE_READ_ATTRIBUTES.0 | FILE_LIST_DIRECTORY.0,
        false => FILE_GENERIC_READ.0,
    };
    let h = open(path, what, FILE_SHARE_READ | FILE_SHARE_WRITE)?;
    check_real(&h, path, folder)?;
    Ok(as_file(h))
}

fn as_file(h: Handle) -> fs::File {
    use std::os::windows::io::FromRawHandle;
    // SAFETY: `h` is a live handle of our own, which the file closes from now on.
    let file = unsafe { fs::File::from_raw_handle(h.0 .0) };
    std::mem::forget(h);
    file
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
    move_item(from, to, folder).map(drop)
}

/// Moves an item from quarantine to its original place. Never overwrites. Returns the identity
/// of the item and of every folder that was made for it.
pub fn put_back(kept: &Path, original: &Path, folder: bool) -> Result<Vec<String>, OpError> {
    if present(original)? {
        return Err(OpError::Exists);
    }
    let up = parent(text(original)?).ok_or(OpError::Missing)?;
    let (_held, mut made) = make_folder(Path::new(&up))?;
    made.extend(move_item(kept, original, folder)?);
    Ok(made)
}

/// Makes a folder and the missing ones above it, one at a time, and holds them. Never
/// through a link: someone could have put one where a folder of the app was. Also returns the
/// identity of those that it made.
pub(crate) fn make_folder(path: &Path) -> Result<(Vec<Handle>, Vec<String>), OpError> {
    let mut missing = vec![path.to_path_buf()];
    let (mut held, mut made) = (Vec::new(), Vec::new());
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
        let parent = held.last().ok_or(OpError::Missing)?;
        match make_in(parent, at.file_name().ok_or(OpError::Missing)?) {
            Ok(new) => made.push(identity_of(&new)?),
            Err(OpError::Exists) => {}
            Err(e) => return Err(e),
        }
        held.push(hold_folder(&at)?);
    }
    Ok((held, made))
}

/// Makes a folder in the one that the handle stands for, and not in one that a link in its
/// place leads to. See [`rename`].
fn make_in(parent: &Handle, name: &OsStr) -> Result<Handle, OpError> {
    let all = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
    let access = FILE_READ_ATTRIBUTES | SYNCHRONIZE;
    make_new(parent, name, access, all, FILE_DIRECTORY_FILE)
}

/// The same for a folder or a file, which must not be there yet.
fn make_new(
    parent: &Handle,
    name: &OsStr,
    access: FILE_ACCESS_RIGHTS,
    share: FILE_SHARE_MODE,
    kind: NTCREATEFILE_CREATE_OPTIONS,
) -> Result<Handle, OpError> {
    let mut name: Vec<u16> = name.encode_wide().collect();
    let bytes = u16::try_from(name.len() * 2).map_err(|_| OpError::Missing)?;
    let text = UNICODE_STRING {
        Length: bytes,
        MaximumLength: bytes,
        Buffer: PWSTR(name.as_mut_ptr()),
    };
    let what = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: parent.0,
        ObjectName: &raw const text,
        Attributes: OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
        ..Default::default()
    };
    let (mut made, mut done) = (HANDLE::default(), IO_STATUS_BLOCK::default());
    // SAFETY: the name, the parent and the out pointers live through the call.
    let status = unsafe {
        NtCreateFile(
            &mut made,
            access,
            &what,
            &mut done,
            None,
            FILE_ATTRIBUTE_NORMAL,
            share,
            FILE_CREATE,
            kind | FILE_SYNCHRONOUS_IO_NONALERT | FILE_OPEN_REPARSE_POINT,
            None,
            0,
        )
    };
    if status.is_ok() {
        return Ok(Handle(made));
    }
    // SAFETY: only turns one number into another.
    Err(crate::from_code(unsafe { RtlNtStatusToDosError(status) }))
}

fn same_drive(a: &Path, b: &Path) -> Result<bool, OpError> {
    let letter = |p: &Path| text(p).map(|s| s.as_bytes()[0].to_ascii_lowercase());
    Ok(letter(a)? == letter(b)?)
}

/// Returns the identity of what was moved, if it is still the same file or folder.
fn move_item(from: &Path, to: &Path, folder: bool) -> Result<Option<String>, OpError> {
    if !same_drive(from, to)? {
        return if folder {
            Err(OpError::Refused(
                "It is on another drive than Quarantine.".into(),
            ))
        } else {
            copy_small(from, to).map(|()| None)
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
    })?;
    // It is there now, whatever Windows says of its number.
    Ok(identity_of(&h).ok())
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
    rename_to(h.0, into, name, false)
}

/// The same, and with `over` in place of a file that has the name.
fn rename_to(h: HANDLE, into: &Handle, name: &OsStr, over: bool) -> windows::core::Result<()> {
    let name: Vec<u16> = name.encode_wide().collect();
    let head = std::mem::offset_of!(FILE_RENAME_INFO, FileName);
    let bytes = (head + (name.len() + 1) * 2).max(size_of::<FILE_RENAME_INFO>());
    // u64 elements, so the buffer is aligned for the struct's handle.
    let mut buf = vec![0u64; bytes.div_ceil(8)];
    let info = buf.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    let mut done = IO_STATUS_BLOCK::default();
    // SAFETY: the buffer is zeroed, aligned and big enough for the header, the
    // name and a final zero.
    unsafe {
        (*info).Anonymous.ReplaceIfExists = over.into();
        (*info).RootDirectory = into.0;
        (*info).FileNameLength = (name.len() * 2) as u32;
        std::ptr::copy_nonoverlapping(
            name.as_ptr(),
            buf.as_mut_ptr().cast::<u8>().add(head).cast::<u16>(),
            name.len(),
        );
        let status = NtSetInformationFile(
            h,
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

/// For a shortcut on another drive than quarantine: copy, compare, then delete. All of it
/// by handles, for the reason that [`rename`] gives.
fn copy_small(from: &Path, to: &Path) -> Result<(), OpError> {
    let _from_parent = hold_folder(above(from)?)?;
    let to_parent = hold_folder(above(to)?)?;
    let name = to.file_name().ok_or(OpError::Missing)?;
    let rights = FILE_GENERIC_READ | DELETE;
    let h = open(from, rights.0, FILE_SHARE_READ).map_err(|e| name_users(e, from))?;
    check_real(&h, from, false)?;
    let mut old = as_file(h);
    let bytes = all_of(&mut old)?;
    let rights = rights | FILE_GENERIC_WRITE;
    let none = FILE_SHARE_MODE(0);
    let mut new = make_new(&to_parent, name, rights, none, FILE_NON_DIRECTORY_FILE).map(as_file)?;
    let done = new
        .write_all(&bytes)
        .and_then(|()| new.sync_all())
        .map_err(io)
        .and_then(|()| match all_of(&mut new)? == bytes {
            true => delete(&old),
            false => Err(OpError::Io("The copy is not the same.".into())),
        });
    if done.is_err() {
        let _ = delete(&new);
    }
    done
}

fn all_of(f: &mut fs::File) -> Result<Vec<u8>, OpError> {
    if f.metadata().map_err(io)?.len() > MAX_COPY {
        return Err(OpError::Refused("Too big for a shortcut.".into()));
    }
    let mut bytes = Vec::new();
    f.seek(SeekFrom::Start(0)).map_err(io)?;
    f.take(MAX_COPY).read_to_end(&mut bytes).map_err(io)?;
    Ok(bytes)
}

/// Deletes the file that is open here, whatever its path leads to by now.
pub(crate) fn delete(f: &fs::File) -> Result<(), OpError> {
    let info = FILE_DISPOSITION_INFO {
        DeleteFile: true.into(),
    };
    // SAFETY: a live handle, and a buffer with the size that is passed.
    unsafe {
        SetFileInformationByHandle(
            HANDLE(f.as_raw_handle()),
            FileDispositionInfo,
            (&raw const info).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    }
    .map_err(from_win)
}

/// Deletes a folder in quarantine. Links inside it are deleted, not followed.
pub fn delete_tree(path: &Path) -> Result<(), OpError> {
    match fs::remove_dir_all(verbatim(path)) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        r => r.map_err(io),
    }
}

/// Deletes a folder that the programs of some account could change until now, and returns
/// what is still open in it, for the next start of Windows. That deletes by path. So whoever
/// was given a way in loses it first, and what is in a folder that someone else still has open
/// to change stays instead: they could make it a link.
pub(crate) fn clear_out(path: &Path) -> Vec<PathBuf> {
    let mut later = Vec::new();
    clear_folder(path, &mut later);
    later
}

/// The folder above has to be closed to others. False when it stays.
fn clear_folder(path: &Path, later: &mut Vec<PathBuf>) -> bool {
    use crate::machine::{Descriptor, ADMINS};
    use windows::Win32::Security::*;
    let rights = FILE_LIST_DIRECTORY.0
        | FILE_READ_ATTRIBUTES.0
        | SYNCHRONIZE.0
        | READ_CONTROL.0
        | WRITE_DAC.0
        | WRITE_OWNER.0
        | DELETE.0;
    // Nobody can have it open to change it, and it stays where it is.
    let Ok(h) = open(path, rights, FILE_SHARE_READ) else {
        return false;
    };
    let Ok(closed) = Descriptor::parse(ADMINS) else {
        return false;
    };
    let folder = as_file(h);
    let is_link = folder.metadata().map(|m| !m.is_dir() || m.is_symlink());
    if is_link.unwrap_or(true) {
        return delete_whole(&folder).is_ok();
    }
    let what = OWNER_SECURITY_INFORMATION
        | DACL_SECURITY_INFORMATION
        | PROTECTED_DACL_SECURITY_INFORMATION;
    {
        use std::os::windows::io::AsRawHandle;
        // SAFETY: a live handle, and a descriptor that outlives the call.
        let done = unsafe {
            SetKernelObjectSecurity(HANDLE(folder.as_raw_handle()), what, closed.as_ptr())
        };
        if done.is_err() {
            return false;
        }
    }
    for e in fs::read_dir(verbatim(path)).into_iter().flatten().flatten() {
        let at = path.join(e.file_name());
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            clear_folder(&at, later);
            continue;
        }
        let all = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
        let done = open(&at, DELETE.0 | FILE_READ_ATTRIBUTES.0, all)
            .and_then(|h| delete_whole(&as_file(h)));
        if done.is_err() {
            later.push(at);
        }
    }
    if delete_whole(&folder).is_err() {
        later.push(path.to_path_buf());
    }
    true
}

/// The same as [`delete`], also for what is marked as read-only, and gone at once.
fn delete_whole(f: &fs::File) -> Result<(), OpError> {
    use std::os::windows::io::AsRawHandle;
    let info = FILE_DISPOSITION_INFO_EX {
        Flags: FILE_DISPOSITION_INFO_EX_FLAGS(
            FILE_DISPOSITION_FLAG_DELETE.0
                | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS.0
                | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE.0,
        ),
    };
    // SAFETY: a live handle, and a buffer with the size that is passed.
    unsafe {
        SetFileInformationByHandle(
            HANDLE(f.as_raw_handle()),
            FileDispositionInfoEx,
            (&raw const info).cast(),
            size_of::<FILE_DISPOSITION_INFO_EX>() as u32,
        )
    }
    .map_err(from_win)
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

    /// Someone who took the recording service over can open its folder to others.
    #[test]
    fn a_folder_that_others_could_change_is_closed_before_it_goes() {
        use std::os::windows::fs::OpenOptionsExt;
        let room = room("clear-out");
        let (dir, else_where) = (room.join("account"), room.join("else"));
        for d in [&dir.join("open"), &dir.join("held"), &else_where] {
            fs::create_dir_all(d).unwrap();
            fs::write(d.join("a.txt"), b"a").unwrap();
            fs::write(d.join("b.txt"), b"b").unwrap();
        }
        fs::create_dir_all(dir.join("link")).unwrap();
        turn_into_link(&dir.join("link"), &else_where);
        let busy = |p: &Path| {
            let mut how = fs::OpenOptions::new();
            how.read(true).share_mode(FILE_SHARE_READ.0).open(p)
        };
        let in_open = busy(&dir.join(r"open\a.txt")).unwrap();
        let in_held = busy(&dir.join(r"held\a.txt")).unwrap();
        // Another program can still change this folder.
        let held = open(
            &dir.join("held"),
            FILE_WRITE_DATA.0 | SYNCHRONIZE.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        )
        .unwrap();
        let later = clear_out(&dir);
        assert_eq!(
            later,
            [dir.join(r"open\a.txt"), dir.join("open"), dir.clone()]
        );
        assert!(!dir.join(r"open\b.txt").exists() && !dir.join("link").exists());
        let closed = crate::machine::path_sddl(&dir.join("open")).unwrap();
        assert!(!residue_core::acl::others_can_write(&closed), "{closed}");
        assert!(else_where.join("a.txt").exists());
        drop((in_open, in_held, held));
        assert!(clear_out(&dir).is_empty() && !dir.exists());
        fs::remove_dir_all(room).unwrap();
    }

    /// Residue can run as an account that has only an administrator's rights.
    #[test]
    fn a_file_for_the_person_is_written_through_no_link() {
        let room = room("write-new");
        let (dir, link) = (room.join("reports"), room.join("link"));
        fs::create_dir_all(&dir).unwrap();
        fs::create_dir_all(&link).unwrap();
        turn_into_link(&link, &dir);
        let other = room.join("other.txt");
        fs::write(&other, b"other").unwrap();
        fs::hard_link(&other, dir.join("a.json")).unwrap();
        let temp = format!("a.json.{:x}-0.tmp", std::process::id());
        fs::hard_link(&other, dir.join(temp)).unwrap();
        for at in [&dir, &link] {
            write_new(&at.join("a.json"), b"new").unwrap();
            assert_eq!(fs::read(&other).unwrap(), b"other");
            assert_eq!(fs::read(dir.join("a.json")).unwrap(), b"new");
        }
        // The file that had the other name isn't Residue's to delete.
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        fs::remove_dir(&link).unwrap();
        fs::remove_dir_all(room).unwrap();
    }

    /// Whoever may change the folder can empty it and make a link of it.
    #[test]
    fn what_is_new_stays_in_its_folder_and_keeps_its_name() {
        let room = room("new-in");
        let (chosen, away) = (room.join("chosen"), room.join("away"));
        fs::create_dir(&chosen).unwrap();
        fs::create_dir(&away).unwrap();
        let top = open_chosen(&chosen).unwrap();
        let sub = new_in(&top, "Orbit".as_ref(), false).unwrap();
        assert!(fs::rename(chosen.join("Orbit"), chosen.join("b")).is_err());
        assert!(fs::rename(&chosen, room.join("c")).is_err());
        turn_into_link(&chosen.join("Orbit"), &away);
        // Either in the real folder or not at all.
        let made = new_in(&sub, "run.bat".as_ref(), true);
        assert_eq!(fs::read_dir(&away).unwrap().count(), 0, "{made:?}");
        drop((made, sub));
        fs::remove_dir(chosen.join("Orbit")).unwrap();
        let mut file = new_in(&top, "a.txt".as_ref(), true).unwrap();
        file.write_all(b"a").unwrap();
        let path = chosen.join("a.txt");
        assert!(fs::rename(&path, chosen.join("b.txt")).is_err());
        assert!(fs::remove_file(&path).is_err());
        assert!(new_in(&top, "a.txt".as_ref(), true).is_err());
        delete(&file).unwrap();
        drop(file);
        assert!(!path.exists());
        drop(top);
        fs::remove_dir_all(room).unwrap();
    }

    /// A folder can go while the link to it stays.
    #[test]
    fn a_link_still_says_where_it_led_to() {
        let room = room("led-to");
        let (one, two, gone) = (room.join("one"), room.join("two"), room.join("gone"));
        for d in [&one.join("sub"), &two, &gone] {
            fs::create_dir_all(d).unwrap();
        }
        let link = one.join(r"sub\plugins");
        fs::create_dir(&link).unwrap();
        turn_into_link(&link, &two);
        let to_text = |p: &Path| p.to_string_lossy().into_owned();
        assert_eq!(links_in(&one, &one).unwrap(), [to_text(&two)]);
        fs::remove_dir(&two).unwrap();
        fs::create_dir(&two).unwrap();
        turn_into_link(&two, &gone);
        fs::remove_dir(&gone).unwrap();
        let program = leads_to(&link.join(r"bin\a.exe"));
        assert_eq!(program, Some(to_text(&gone.join(r"bin\a.exe"))));
        assert_eq!(leads_to(&link), Some(to_text(&gone)));
        assert_eq!(links_in(&one, &one).unwrap(), [to_text(&gone)]);
        // One that leads to itself.
        fs::remove_dir(&two).unwrap();
        fs::create_dir(&two).unwrap();
        turn_into_link(&two, &link);
        assert_eq!(leads_to(&link), None);
        fs::remove_dir_all(room).unwrap();
    }

    fn turn_into_link(folder: &Path, to: &Path) {
        assert!(turned_into_link(folder, to));
        assert!(fs::symlink_metadata(folder).unwrap().is_symlink());
    }

    /// Turns an empty folder into a junction, as another program could at any moment.
    fn turned_into_link(folder: &Path, to: &Path) -> bool {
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
        .is_ok()
    }

    /// Windows makes a link only of an empty folder.
    #[test]
    fn a_folder_with_something_in_it_becomes_no_link() {
        let base = std::env::temp_dir().join(format!("residue-anchor-{}", std::process::id()));
        fs::create_dir_all(&base).unwrap();
        assert!(turned_into_link(&base, &std::env::temp_dir()));
        fs::remove_dir(&base).unwrap();
        fs::create_dir_all(&base).unwrap();
        let inside = base.join("keep");
        crate::machine::make_private(&inside, crate::machine::ADMINS).unwrap();
        assert!(!turned_into_link(&base, &std::env::temp_dir()));
        fs::remove_dir_all(&base).unwrap();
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

    /// What a shortcut goes through whose desktop lies on another drive.
    #[test]
    fn a_shortcut_is_copied_into_the_folder_that_is_held() {
        let base = room("copy");
        let [desktop, into, elsewhere] = ["desktop", "into", "elsewhere"].map(|n| base.join(n));
        for d in [&desktop, &into, &elsewhere] {
            fs::create_dir(d).unwrap();
        }
        let (from, to) = (desktop.join("Orbit.lnk"), into.join("Orbit.lnk"));
        fs::write(&from, b"link").unwrap();
        copy_small(&from, &to).unwrap();
        assert!(!from.exists());
        assert_eq!(fs::read(&to).unwrap(), b"link");
        // Nothing is written over, and what was there stays.
        fs::write(&from, b"new").unwrap();
        assert_eq!(copy_small(&from, &to), Err(OpError::Exists));
        assert_eq!(fs::read(&from).unwrap(), b"new");
        assert_eq!(fs::read(&to).unwrap(), b"link");
        fs::remove_file(&to).unwrap();
        // It turns into a link between the look and the copy.
        let held = hold_folder(&into).unwrap();
        turn_into_link(&into, &elsewhere);
        let none = FILE_SHARE_MODE(0);
        let made = make_new(
            &held,
            OsStr::new("Orbit.lnk"),
            FILE_GENERIC_WRITE,
            none,
            FILE_NON_DIRECTORY_FILE,
        );
        println!("{:?}", made.map(drop));
        assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
        drop(held);
        fs::remove_dir(&into).unwrap();
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn missing_folders_are_never_made_through_a_link() {
        let base = room("make");
        let [maker, elsewhere] = ["Maker", "elsewhere"].map(|n| base.join(n));
        fs::create_dir(&elsewhere).unwrap();
        let deep = maker.join("Harbor").join("Data");
        let (held, made) = make_folder(&deep).unwrap();
        assert_eq!((held.len(), made.len()), (4, 3));
        assert_eq!(made[2], identity(&deep).unwrap());
        drop(held);
        assert_eq!(make_folder(&deep).unwrap().1.len(), 0);
        assert!(deep.is_dir());
        fs::remove_dir_all(maker.join("Harbor")).unwrap();
        turn_into_link(&maker, &elsewhere);
        assert!(matches!(make_folder(&deep), Err(OpError::Refused(_))));
        assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
        fs::remove_dir(&maker).unwrap();
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_folder_is_made_in_the_one_that_is_held() {
        let base = room("make-in");
        let [maker, elsewhere] = ["Maker", "elsewhere"].map(|n| base.join(n));
        for d in [&maker, &elsewhere] {
            fs::create_dir(d).unwrap();
        }
        let held = hold_folder(&maker).unwrap();
        make_in(&held, OsStr::new("Harbor")).unwrap();
        assert!(maker.join("Harbor").is_dir());
        let again = make_in(&held, OsStr::new("harbor")).map(drop);
        assert_eq!(again, Err(OpError::Exists));
        fs::remove_dir(maker.join("Harbor")).unwrap();
        // It turns into a link after it was looked at, and before the folder is made.
        turn_into_link(&maker, &elsewhere);
        println!("{:?}", make_in(&held, OsStr::new("Harbor")).map(drop));
        assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
        drop(held);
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
