//! Reading, removing and restoring registry keys and values, as raw types and
//! bytes, so even values with odd types come back exactly.
//!
//! Some keys for everyone lie where any program may write, such as `Microsoft\Tracing`.
//! There a key can turn into a link to another one between two steps. So a key is removed
//! through the very handle that it was compared through, and a new one is made in its opened
//! parent, never through a link, and nobody else may change it until it is whole.

use residue_core::acl::others_can_write;
use residue_core::{Hive, RegView};
use residue_quarantine::{KeySnapshot, OpError, ValueSnapshot};
use windows::core::{PCWSTR, PWSTR};
use windows::Wdk::System::Registry::{KeyNameInformation, NtDeleteKey, NtQueryKey};
use windows::Win32::Foundation::{
    RtlNtStatusToDosError, ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, HANDLE,
};
use windows::Win32::Security::{
    DACL_SECURITY_INFORMATION, GROUP_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION,
    PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES,
};
use windows::Win32::System::Registry::*;

use crate::machine::{sddl_of, Descriptor};
use crate::{check, from_code, from_wide, wide};

/// Bigger or deeper than any app's own entry; refused instead of half read.
const MAX_DEPTH: usize = 64;
const MAX_BYTES: usize = 32 * 1024 * 1024;

pub(crate) struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the key is ours and still open.
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

fn root(hive: Hive) -> HKEY {
    match hive {
        Hive::LocalMachine => HKEY_LOCAL_MACHINE,
        Hive::CurrentUser => HKEY_CURRENT_USER,
    }
}

fn view_flag(view: RegView) -> REG_SAM_FLAGS {
    match view {
        RegView::Native64 => KEY_WOW64_64KEY,
        RegView::Wow32 => KEY_WOW64_32KEY,
    }
}

/// Opens the key itself, not what a registry link points to.
fn open_at(base: HKEY, path: &str, sam: REG_SAM_FLAGS) -> Result<Key, OpError> {
    let w = wide(path);
    let mut k = HKEY::default();
    // SAFETY: `w` is zero-terminated and outlives the call.
    check(unsafe {
        RegOpenKeyExW(
            base,
            PCWSTR(w.as_ptr()),
            Some(REG_OPTION_OPEN_LINK.0),
            sam,
            &mut k,
        )
    })?;
    Ok(Key(k))
}

pub(crate) fn open(
    hive: Hive,
    view: RegView,
    path: &str,
    sam: REG_SAM_FLAGS,
) -> Result<Key, OpError> {
    let k = open_at(root(hive), path, sam | view_flag(view))?;
    is_at(&k, hive, path)?;
    Ok(k)
}

/// Refuses a key that isn't really at `path` but was reached through a link: in a key for
/// everyone that any program may write to, any program can make one that leads to a key
/// that only administrators can change. The person's own keys are left to their rights.
fn is_at(k: &Key, hive: Hive, path: &str) -> Result<(), OpError> {
    if hive == Hive::LocalMachine && !is_same_place(&real_name(k)?, path) {
        return Err(OpError::Refused(
            "It is reached through a registry link, so it is left alone.".into(),
        ));
    }
    Ok(())
}

/// Whether the kernel's name of a key in `HKEY_LOCAL_MACHINE` is what `path` says. Windows'
/// own links count as the same: the current control set, and the 32-bit half.
fn is_same_place(real: &str, path: &str) -> bool {
    const MACHINE: &str = r"\registry\machine\";
    let parts = |t: &str| -> Vec<String> {
        let t = t.to_lowercase();
        let system = t.trim_start_matches('\\').starts_with(r"system\");
        t.split('\\')
            .filter(|p| !p.is_empty() && *p != "wow6432node")
            .enumerate()
            .map(|(i, p)| match p.strip_prefix("controlset") {
                Some(n)
                    if system
                        && i == 1
                        && n.len() == 3
                        && n.bytes().all(|b| b.is_ascii_digit()) =>
                {
                    "currentcontrolset".to_string()
                }
                _ => p.to_string(),
            })
            .collect()
    };
    let head = real.get(..MACHINE.len());
    head.is_some_and(|h| h.eq_ignore_ascii_case(MACHINE))
        && parts(&real[MACHINE.len()..]) == parts(path)
}

/// The kernel's name of an open key, such as `\REGISTRY\MACHINE\SOFTWARE\Zephyr`.
fn real_name(k: &Key) -> Result<String, OpError> {
    let mut size = 0u32;
    let mut buf = vec![0u32; 1024];
    loop {
        // SAFETY: a live key, and a buffer with its size in bytes.
        let status = unsafe {
            NtQueryKey(
                HANDLE(k.0 .0),
                KeyNameInformation,
                Some(buf.as_mut_ptr().cast()),
                (buf.len() * 4) as u32,
                &mut size,
            )
        };
        if status.is_ok() {
            break;
        }
        if (size as usize) <= buf.len() * 4 {
            // SAFETY: only turns one number into another.
            return Err(from_code(unsafe { RtlNtStatusToDosError(status) }));
        }
        buf.resize((size as usize).div_ceil(4), 0);
    }
    // The length in bytes, and then the name itself.
    let bytes = buf[0] as usize;
    let units = buf[1..].iter().flat_map(|u| [*u as u16, (*u >> 16) as u16]);
    Ok(String::from_utf16_lossy(
        &units.take(bytes / 2).collect::<Vec<u16>>(),
    ))
}

pub fn key_exists(hive: Hive, view: RegView, path: &str) -> Result<bool, OpError> {
    match open(hive, view, path, KEY_QUERY_VALUE) {
        Ok(_) => Ok(true),
        Err(OpError::Missing) => Ok(false),
        Err(e) => Err(e),
    }
}

/// The key with everything below it.
pub fn snapshot(hive: Hive, view: RegView, path: &str) -> Result<KeySnapshot, OpError> {
    let k = open(hive, view, path, KEY_READ)?;
    let leaf = path.rsplit('\\').next().unwrap_or(path);
    read(&k, leaf, 0, &mut MAX_BYTES.clone())
}

fn read(k: &Key, name: &str, depth: usize, left: &mut usize) -> Result<KeySnapshot, OpError> {
    if depth > MAX_DEPTH {
        return Err(OpError::Refused("The key is too deep to save.".into()));
    }
    let (values, class) = values(k, left)?;
    // SymbolicLinkValue: this key only points to another one.
    if values.iter().any(|v| v.vtype == REG_LINK.0) {
        return Err(a_link());
    }
    let mut keys = Vec::new();
    for n in subkeys(k)? {
        let sub = open_at(k.0, &n, KEY_READ)?;
        keys.push(read(&sub, &n, depth + 1, left)?);
    }
    Ok(KeySnapshot {
        name: name.to_string(),
        class,
        sddl: Some(key_sddl(k)?),
        values,
        keys,
    })
}

/// Which part of the registry [`texts_in`] reads. Unlike a key, threads can share it.
#[derive(Clone, Copy)]
pub(crate) enum Part {
    Everyone,
    Accounts,
}

impl Part {
    fn root(self) -> HKEY {
        match self {
            Part::Everyone => HKEY_LOCAL_MACHINE,
            Part::Accounts => HKEY_USERS,
        }
    }
}

/// The part of the network that an app added, as Windows lists it: a path in one byte for each
/// letter, and then other data.
fn in_catalog(name: &[u16], vtype: u32, data: &[u8]) -> Option<String> {
    let is_it = vtype == REG_BINARY.0 && String::from_utf16_lossy(name) == "PackedCatalogItem";
    let end = data.iter().position(|b| *b == 0).filter(|_| is_it)?;
    Some(String::from_utf8_lossy(&data[..end]).into_owned())
}

/// Gives `each` the key and the text for every text and every name of a value that can hold
/// a path, in this key and, with `below`, in all below it. Here nothing has to be exact, so an odd
/// value or name hides nothing else. Left out are what Windows keeps closed to administrators
/// too, and what is in `skip`, in lower case: whole paths, also below the part for 32-bit
/// programs, or names that a key can have anywhere.
pub(crate) fn texts_in(
    part: Part,
    path: &str,
    below: bool,
    skip: &[&str],
    each: &mut dyn FnMut(&str, &str),
) -> Result<(), OpError> {
    let (leaf, whole) = as_skipped(path);
    if skip.contains(&leaf.as_str()) || skip.contains(&whole.as_str()) {
        return Ok(());
    }
    match open_at(part.root(), path, KEY_READ | view_flag(RegView::Native64)) {
        Ok(k) => read_texts(&k, path, if below { 0 } else { usize::MAX }, skip, each),
        Err(OpError::Missing | OpError::AccessDenied) => Ok(()),
        Err(e) => Err(e),
    }
}

/// A text in the settings of an account, whose key begins with its identifier.
pub(crate) fn text_of_account(path: &str, name: &str) -> Result<String, OpError> {
    let k = open_at(
        HKEY_USERS,
        path,
        KEY_QUERY_VALUE | view_flag(RegView::Native64),
    )?;
    let v = get(&k, name)?.ok_or(OpError::Missing)?;
    Ok(crate::starts::text_of(v.vtype, &v.data).unwrap_or_default())
}

fn as_skipped(path: &str) -> (String, String) {
    let whole = path.to_lowercase().replace(r"wow6432node\", "");
    let leaf = whole.rsplit('\\').next().unwrap_or_default().to_string();
    (leaf, whole)
}

fn read_texts(
    k: &Key,
    path: &str,
    depth: usize,
    skip: &[&str],
    each: &mut dyn FnMut(&str, &str),
) -> Result<(), OpError> {
    // Some lists have the file in the value's name. Most of what is there can't be a path, and
    // there is a lot of it.
    let is = |u: u16, c: u8| u == u16::from(c);
    let may_name = |u: u16| b":%\\/".iter().any(|c| is(u, *c));
    // `-enc JgBD...`, which PowerShell reads as a command.
    let is_code = |u: &[u16]| {
        (is(u[0], b' ') || is(u[0], 0))
            && (is(u[1], b'-') || is(u[1], b'/') || (0x2013..=0x2015).contains(&u[1]))
            && (is(u[2], b'e') || is(u[2], b'E'))
    };
    let mut look = |name: &[u16], vtype: u32, data: &[u8]| {
        if let Some(file) = in_catalog(name, vtype, data) {
            each(path, &file);
        }
        if name.iter().any(|u| may_name(*u)) {
            each(path, &String::from_utf16_lossy(name));
        }
        let units = data.as_chunks::<2>().0;
        let units: Vec<u16> = units.iter().map(|u| u16::from_le_bytes(*u)).collect();
        let first = units
            .first()
            .map_or([0; 3], |a| [0, *a, *units.get(1).unwrap_or(&0)]);
        let named = units.iter().any(|u| may_name(*u));
        if named || is_code(&first) || units.windows(3).any(is_code) {
            let text = crate::starts::text_of(vtype, data).unwrap_or_default();
            text.split('\0').for_each(|t| each(path, t));
        }
        Ok(())
    };
    // Windows writes in some of these all the time.
    let mut read = each_value(k, &mut look);
    for _ in 0..5 {
        if !matches!(read, Err(OpError::Refused(_))) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
        read = each_value(k, &mut look);
    }
    match read {
        Ok(_) if depth == usize::MAX => return Ok(()),
        Ok(_) => {}
        Err(OpError::Missing) => return Ok(()),
        Err(e) => return Err(e),
    }
    if depth > MAX_DEPTH {
        return Err(OpError::Refused("The key is too deep.".into()));
    }
    let mut below = Vec::new();
    match each_key(k, &mut |name| {
        below.push([name, &[0]].concat());
        Ok(())
    }) {
        Ok(()) | Err(OpError::Missing) => {}
        Err(e) => return Err(e),
    }
    for name in below {
        let text = String::from_utf16_lossy(&name[..name.len() - 1]);
        let there = format!(r"{path}\{text}");
        let (leaf, whole) = as_skipped(&there);
        if skip.contains(&leaf.as_str()) || skip.contains(&whole.as_str()) {
            continue;
        }
        let mut sub = HKEY::default();
        // SAFETY: `name` ends with a zero and outlives the call.
        let sub = check(unsafe {
            let link = Some(REG_OPTION_OPEN_LINK.0);
            RegOpenKeyExW(k.0, PCWSTR(name.as_ptr()), link, KEY_READ, &mut sub)
        })
        .map(|()| Key(sub));
        match sub {
            Ok(sub) => read_texts(&sub, &there, depth + 1, skip, each)?,
            Err(OpError::Missing | OpError::AccessDenied) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// The names of the keys in a key for everyone. None when it isn't there.
pub(crate) fn keys_in(path: &str) -> Result<Vec<String>, OpError> {
    names_in(HKEY_LOCAL_MACHINE, path)
}

/// The accounts whose settings are loaded: of everyone who is signed in, and Windows' own.
/// What someone registered for themself has a name of its own, with `_Classes`.
pub(crate) fn accounts() -> Result<Vec<String>, OpError> {
    names_in(HKEY_USERS, "")
}

fn names_in(root: HKEY, path: &str) -> Result<Vec<String>, OpError> {
    let mut out = Vec::new();
    match open_at(root, path, KEY_READ | view_flag(RegView::Native64)) {
        Ok(k) => each_key(&k, &mut |name| {
            out.push(String::from_utf16_lossy(name));
            Ok(())
        })?,
        Err(OpError::Missing) => {}
        Err(e) => return Err(e),
    }
    Ok(out)
}

fn a_link() -> OpError {
    OpError::Refused("This is a registry link, so it is left alone.".into())
}

/// Whether a key, opened itself, only points to another one.
fn is_link(k: &Key) -> Result<bool, OpError> {
    let v = get(k, "SymbolicLinkValue")?;
    Ok(v.is_some_and(|v| v.vtype == REG_LINK.0))
}

fn subkeys(k: &Key) -> Result<Vec<String>, OpError> {
    let mut out = Vec::new();
    each_key(k, &mut |name| {
        out.push(exact(name)?);
        Ok(())
    })?;
    Ok(out)
}

fn each_key(k: &Key, each: &mut dyn FnMut(&[u16]) -> Result<(), OpError>) -> Result<(), OpError> {
    for i in 0.. {
        let mut name = [0u16; 256];
        let mut n = name.len() as u32;
        // SAFETY: `n` holds the buffer's size; a key name is at most 255 characters.
        let e = unsafe {
            RegEnumKeyExW(
                k.0,
                i,
                Some(PWSTR(name.as_mut_ptr())),
                &mut n,
                None,
                None,
                None,
                None,
            )
        };
        if e == ERROR_NO_MORE_ITEMS {
            break;
        }
        check(e)?;
        each(&name[..n as usize])?;
    }
    Ok(())
}

/// A name as text. One with a zero in it would be cut off by every call that takes it.
fn exact(name: &[u16]) -> Result<String, OpError> {
    match String::from_utf16(name) {
        Ok(n) if !n.contains('\0') => Ok(n),
        _ => Err(odd_name()),
    }
}

fn odd_name() -> OpError {
    OpError::Refused("It has a name that can't be saved exactly.".into())
}

/// All values, and the key's class when it has one.
fn values(k: &Key, left: &mut usize) -> Result<(Vec<ValueSnapshot>, Option<String>), OpError> {
    let mut out = Vec::new();
    let class = each_value(k, &mut |name, vtype, data| {
        // Windows writes strings in whole characters, so this could not come back.
        let is_text = [REG_SZ.0, REG_EXPAND_SZ.0, REG_MULTI_SZ.0].contains(&vtype);
        if is_text && data.len() % 2 != 0 {
            return Err(OpError::Refused(
                "It has a value that can't be saved exactly.".into(),
            ));
        }
        *left = left
            .checked_sub(data.len() + name.len() * 2 + 16)
            .ok_or_else(|| OpError::Refused("The key is too big to save.".into()))?;
        out.push(ValueSnapshot {
            name: exact(name)?,
            vtype,
            data: data.to_vec(),
        });
        Ok(())
    })?;
    Ok((out, (!class.is_empty()).then_some(class)))
}

/// What is done with a value: its name, kind and data.
type Each<'a> = &'a mut dyn FnMut(&[u16], u32, &[u8]) -> Result<(), OpError>;

/// Goes through all values. The answer is the key's class.
fn each_value(k: &Key, each: Each) -> Result<String, OpError> {
    let mut class = [0u16; 256];
    let mut class_len = class.len() as u32;
    let (mut max_name, mut max_data) = (0u32, 0u32);
    // SAFETY: every pointer is to a live local of the documented size.
    check(unsafe {
        RegQueryInfoKeyW(
            k.0,
            Some(PWSTR(class.as_mut_ptr())),
            Some(&mut class_len),
            None,
            None,
            None,
            None,
            None,
            Some(&mut max_name),
            Some(&mut max_data),
            None,
            None,
        )
    })?;
    let mut name = vec![0u16; max_name as usize + 1];
    let mut data = vec![0u8; max_data as usize];
    for i in 0.. {
        let (mut n, mut size, mut vtype) = (name.len() as u32, data.len() as u32, 0u32);
        // SAFETY: `n` and `size` hold the sizes of the two buffers.
        let e = unsafe {
            RegEnumValueW(
                k.0,
                i,
                Some(PWSTR(name.as_mut_ptr())),
                &mut n,
                None,
                Some(&mut vtype),
                Some(data.as_mut_ptr()),
                Some(&mut size),
            )
        };
        if e == ERROR_NO_MORE_ITEMS {
            break;
        }
        if e == ERROR_MORE_DATA {
            // Someone is writing to it right now.
            return Err(OpError::Refused("It changed while it was read.".into()));
        }
        check(e)?;
        each(&name[..n as usize], vtype, &data[..size as usize])?;
    }
    Ok(from_wide(&class[..class_len as usize]))
}

fn key_sddl(k: &Key) -> Result<String, OpError> {
    let what = OWNER_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
    let mut size = 0u32;
    // SAFETY: first call asks for the size, second fills a buffer of that size.
    unsafe {
        let _ = RegGetKeySecurity(k.0, what, None, &mut size);
        let mut buf = vec![0u64; (size as usize).div_ceil(8)];
        let sd = PSECURITY_DESCRIPTOR(buf.as_mut_ptr().cast());
        check(RegGetKeySecurity(k.0, what, Some(sd), &mut size))?;
        sddl_of(sd, what)
    }
}

/// Removes a key and all below it, if it is still what was saved.
pub fn remove_key(
    hive: Hive,
    view: RegView,
    path: &str,
    saved: &KeySnapshot,
) -> Result<(), OpError> {
    // Never the top of a hive or `Software` itself.
    if !path.contains('\\') {
        return Err(OpError::Refused("Not a key an app would own.".into()));
    }
    let k = open(hive, view, path, KEY_READ | delete_right())?;
    let leaf = path.rsplit('\\').next().unwrap_or(path);
    if !read(&k, leaf, 0, &mut MAX_BYTES.clone())?.same_content(saved) {
        return Err(changed());
    }
    delete_saved(k, saved)
}

/// Deletes a key and what is in it, one after the other, each while it is still what was saved.
/// An app that isn't gone after all can write to it in between, and there is no copy of that.
fn delete_saved(k: Key, saved: &KeySnapshot) -> Result<(), OpError> {
    if is_link(&k)? {
        return Err(changed());
    }
    for s in &saved.keys {
        match open_at(k.0, &s.name, KEY_READ | delete_right()) {
            Ok(sub) => delete_saved(sub, s)?,
            Err(OpError::Missing) => {}
            Err(e) => return Err(e),
        }
    }
    let now = KeySnapshot {
        values: values(&k, &mut MAX_BYTES.clone())?.0,
        ..Default::default()
    };
    let alone = KeySnapshot {
        values: saved.values.clone(),
        ..Default::default()
    };
    if !subkeys(&k)?.is_empty() || !now.same_content(&alone) {
        return Err(changed());
    }
    // Windows deletes no key that has another one in it.
    delete_key(&k)
}

/// Deletes a key with all that is in it now. A link in it goes, and not what it leads to.
#[cfg(test)]
fn delete(k: Key) -> Result<(), OpError> {
    if !is_link(&k)? {
        for n in subkeys(&k)? {
            delete(open_at(k.0, &n, KEY_READ | delete_right())?)?;
        }
    }
    delete_key(&k)
}

fn delete_key(k: &Key) -> Result<(), OpError> {
    // SAFETY: a live key that was opened with the right to delete it.
    let status = unsafe { NtDeleteKey(HANDLE(k.0 .0)) };
    if status.is_ok() {
        return Ok(());
    }
    // SAFETY: only turns one number into another.
    Err(from_code(unsafe { RtlNtStatusToDosError(status) }))
}

fn delete_right() -> REG_SAM_FLAGS {
    REG_SAM_FLAGS(windows::Win32::Storage::FileSystem::DELETE.0)
}

pub(crate) fn changed() -> OpError {
    OpError::Refused("It changed since the scan. Scan again.".into())
}

/// Whether a key that is there is what a removal or a restore left halfway: it and those in it
/// have the permissions that were saved, or those that [`create_in`] gives. Another program can
/// make a key for everyone with a name that is free, keep it open and go on writing to it. And a
/// newer setup can have made one that it closed to others.
fn is_ours(hive: Hive, now: &KeySnapshot, saved: &KeySnapshot) -> bool {
    let closed = |sddl: &str| {
        // `OW` is its owner, who is looked at too.
        !others_can_write(&sddl.replace(";;;OW)", ";;;BA)"))
    };
    let entries = |sddl: &str| {
        let all = sddl.split_once("D:").map(|(_, d)| d.split('(').skip(1));
        all.map(|a| a.map(String::from).collect::<Vec<_>>())
    };
    let sddl = now.sddl.as_deref();
    let is_anothers = hive == Hive::LocalMachine && !sddl.is_some_and(closed);
    let fits = match saved.sddl.as_deref() {
        Some(old) => {
            sddl == Some(old) || sddl.and_then(entries) == entries(NOBODY_ELSE) && !is_anothers
        }
        None => !is_anothers,
    };
    fits && now.keys.iter().all(|k| {
        let mut all = saved.keys.iter();
        let old = all.find(|s| s.name.eq_ignore_ascii_case(&k.name));
        old.is_some_and(|s| is_ours(hive, k, s))
    })
}

/// Creates the key again. With `fill`, adds what is missing to a half removed
/// key; anything different that is there now makes it [`OpError::Exists`].
pub fn restore_key(
    hive: Hive,
    view: RegView,
    path: &str,
    saved: &KeySnapshot,
    fill: bool,
) -> Result<(), OpError> {
    let there = match snapshot(hive, view, path) {
        Ok(now) if fill && saved.covers(&now) && is_ours(hive, &now, saved) => true,
        Ok(_) => return Err(OpError::Exists),
        Err(OpError::Missing) => false,
        Err(e) => return Err(e),
    };
    let (k, new) = create(hive, path, view_flag(view), saved)?;
    if !new && !there {
        // Something was quicker.
        return Err(OpError::Exists);
    }
    fill_key(&k, view_flag(view), saved)?;
    if snapshot(hive, view, path)?.same_content(saved) {
        Ok(())
    } else {
        Err(OpError::Io("The restored key is not the same.".into()))
    }
}

/// Opens `path` under `base` to write to it, and makes it when it is missing. Returns
/// whether it is new. What `like` holds is for the caller to fill in.
fn create(
    hive: Hive,
    path: &str,
    view: REG_SAM_FLAGS,
    like: &KeySnapshot,
) -> Result<(Key, bool), OpError> {
    let Some((up, leaf)) = path.rsplit_once('\\') else {
        return create_in(root(hive), path, view, like);
    };
    let w = wide(up);
    let mut parent = HKEY::default();
    // The way to it may lead through links of Windows' own, such as `CurrentControlSet`,
    // but through no other: see `is_at`.
    // SAFETY: `w` is zero-terminated and outlives the call.
    let opened = check(unsafe {
        RegOpenKeyExW(
            root(hive),
            PCWSTR(w.as_ptr()),
            None,
            KEY_CREATE_SUB_KEY | KEY_QUERY_VALUE | view,
            &mut parent,
        )
    });
    let parent = match opened {
        Ok(()) => Key(parent),
        Err(OpError::Missing) => create(hive, up, view, &KeySnapshot::default())?.0,
        Err(e) => return Err(e),
    };
    is_at(&parent, hive, up)?;
    create_in(parent.0, leaf, view, like)
}

/// Until a key has its content and its own permissions: whoever makes it, administrators and
/// Windows, and nobody who may write to the key above it.
const NOBODY_ELSE: &str = "D:P(A;CI;KA;;;OW)(A;CI;KA;;;SY)(A;CI;KA;;;BA)";

/// The same for a key directly in `parent`. A link in its place isn't followed.
fn create_in(
    parent: HKEY,
    name: &str,
    view: REG_SAM_FLAGS,
    like: &KeySnapshot,
) -> Result<(Key, bool), OpError> {
    let w = wide(name);
    let class = like.class.as_deref().map(wide);
    let private = match like.sddl {
        Some(_) => Some(Descriptor::parse(NOBODY_ELSE)?),
        None => None,
    };
    let security = private.as_ref().map(|d| SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: d.as_ptr().0,
        bInheritHandle: false.into(),
    });
    let mut k = HKEY::default();
    let mut how = REG_CREATE_KEY_DISPOSITION::default();
    // SAFETY: all strings are zero-terminated and outlive the call.
    check(unsafe {
        RegCreateKeyExW(
            parent,
            PCWSTR(w.as_ptr()),
            None,
            class
                .as_ref()
                .map_or(PCWSTR::null(), |c| PCWSTR(c.as_ptr())),
            REG_OPTION_NON_VOLATILE | REG_OPTION_OPEN_LINK,
            KEY_READ | KEY_WRITE | view,
            security.as_ref().map(std::ptr::from_ref),
            &mut k,
            Some(&mut how),
        )
    })?;
    let k = Key(k);
    if is_link(&k)? {
        return Err(a_link());
    }
    Ok((k, how == REG_CREATED_NEW_KEY))
}

/// [`create`] for a key that is only a place for values.
fn create_plain(hive: Hive, path: &str, view: REG_SAM_FLAGS) -> Result<Key, OpError> {
    create(hive, path, view, &KeySnapshot::default()).map(|(k, _)| k)
}

fn fill_key(k: &Key, view: REG_SAM_FLAGS, saved: &KeySnapshot) -> Result<(), OpError> {
    for v in &saved.values {
        if get(k, &v.name)?.is_none() {
            set(k, v)?;
        }
    }
    for sub in &saved.keys {
        let (below, _) = create_in(k.0, &sub.name, view, sub)?;
        fill_key(&below, view, sub)?;
    }
    // Permissions last: they may take away our own right to write.
    if let Some(sddl) = &saved.sddl {
        if key_sddl(k)? != *sddl {
            set_sddl(k, sddl)?;
        }
    }
    Ok(())
}

fn set_sddl(k: &Key, sddl: &str) -> Result<(), OpError> {
    // Without asking for it (AR), Windows drops the mark that the entries were
    // inherited (AI).
    let text = match sddl.split_once("D:") {
        Some((head, dacl)) => match dacl.split_once('(') {
            Some((flags, aces)) if flags.contains("AI") && !flags.contains("AR") => {
                format!("{head}D:{}({aces}", flags.replace("AI", "ARAI"))
            }
            _ => sddl.to_string(),
        },
        None => sddl.to_string(),
    };
    let d = Descriptor::parse(&text)?;
    let set = |rights: u32, what: windows::Win32::Security::OBJECT_SECURITY_INFORMATION| {
        let mut again = HKEY::default();
        // SAFETY: an empty sub key name opens the same key again with more rights.
        check(unsafe {
            RegOpenKeyExW(
                k.0,
                PCWSTR::null(),
                Some(REG_OPTION_OPEN_LINK.0),
                KEY_READ | REG_SAM_FLAGS(rights),
                &mut again,
            )
        })?;
        let again = Key(again);
        // SAFETY: the descriptor lives until the end of this function.
        check(unsafe { RegSetKeySecurity(again.0, what, d.as_ptr()) })
    };
    use windows::Win32::Storage::FileSystem::{WRITE_DAC, WRITE_OWNER};
    // As administrator, a new key belongs to the administrators. The person whose
    // key it was gets it back, where Windows allows that.
    let (dac, own) = (DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION);
    let both = || set(WRITE_DAC.0 | WRITE_OWNER.0, dac | own);
    let done = if d.may_set_owner() {
        both().is_ok()
    } else {
        // Windows Installer makes keys that belong to Windows' own account. An
        // administrator may give those back, and nothing here gives to anyone else.
        d.is_windows_own() && crate::account::with_restore_right(both).is_some_and(|r| r.is_ok())
    };
    if done {
        return Ok(());
    }
    set(WRITE_DAC.0, dac)
}

fn get(k: &Key, name: &str) -> Result<Option<ValueSnapshot>, OpError> {
    let w = wide(name);
    let mut room = 0u32;
    for _ in 0..4 {
        let mut data = vec![0u8; room as usize];
        let mut size = room;
        let mut vtype = REG_VALUE_TYPE(0);
        // SAFETY: `size` holds the buffer's size.
        let e = unsafe {
            RegQueryValueExW(
                k.0,
                PCWSTR(w.as_ptr()),
                None,
                Some(&mut vtype),
                Some(data.as_mut_ptr()),
                Some(&mut size),
            )
        };
        if e == ERROR_MORE_DATA || (e.0 == 0 && size > room) {
            room = size;
            continue;
        }
        return match check(e) {
            Ok(()) => {
                data.truncate(size as usize);
                Ok(Some(ValueSnapshot {
                    name: name.to_string(),
                    vtype: vtype.0,
                    data,
                }))
            }
            Err(OpError::Missing) => Ok(None),
            Err(e) => Err(e),
        };
    }
    Err(changed())
}

fn set(k: &Key, v: &ValueSnapshot) -> Result<(), OpError> {
    let w = wide(&v.name);
    // For text without a final zero Windows looks one character further and may
    // take it along, so there is one, and it is not zero.
    let mut data = v.data.clone();
    data.extend([1, 0]);
    // SAFETY: the name is zero-terminated; the data has its own length.
    check(unsafe {
        RegSetValueExW(
            k.0,
            PCWSTR(w.as_ptr()),
            None,
            REG_VALUE_TYPE(v.vtype),
            Some(&data[..v.data.len()]),
        )
    })
}

pub fn read_value(
    hive: Hive,
    view: RegView,
    key: &str,
    name: &str,
) -> Result<ValueSnapshot, OpError> {
    get(&open(hive, view, key, KEY_QUERY_VALUE)?, name)?.ok_or(OpError::Missing)
}

pub fn remove_value(
    hive: Hive,
    view: RegView,
    key: &str,
    name: &str,
    saved: &ValueSnapshot,
) -> Result<(), OpError> {
    let k = open(hive, view, key, KEY_QUERY_VALUE | KEY_SET_VALUE)?;
    if get(&k, name)?.ok_or(OpError::Missing)? != *saved {
        return Err(changed());
    }
    let w = wide(name);
    // SAFETY: `w` is zero-terminated and outlives the call.
    check(unsafe { RegDeleteValueW(k.0, PCWSTR(w.as_ptr())) })
}

/// Writes the value again. The key is created when it is gone.
pub fn restore_value(
    hive: Hive,
    view: RegView,
    key: &str,
    saved: &ValueSnapshot,
) -> Result<(), OpError> {
    let k = create_plain(hive, key, view_flag(view))?;
    if get(&k, &saved.name)?.is_some() {
        return Err(OpError::Exists);
    }
    set(&k, saved)
}

/// Waits until Windows has written the part of the registry that `path` is in to disk.
/// Otherwise it does that some time later, and a power cut takes the change back.
pub fn flush(hive: Hive, view: RegView, path: &str) -> Result<(), OpError> {
    let k = open(hive, view, path, KEY_QUERY_VALUE)?;
    // SAFETY: a live key.
    check(unsafe { RegFlushKey(k.0) })
}

/// Adds to an existing key what `saved` has and it doesn't; `skip` names direct
/// subkeys that are left out. Used for services, whose key Windows creates.
pub(crate) fn complete_key(
    hive: Hive,
    path: &str,
    saved: &KeySnapshot,
    skip: &[&str],
) -> Result<(), OpError> {
    let k = open(hive, RegView::Native64, path, KEY_READ | KEY_WRITE)?;
    let rest = KeySnapshot {
        keys: saved
            .keys
            .iter()
            .filter(|s| !skip.iter().any(|x| x.eq_ignore_ascii_case(&s.name)))
            .cloned()
            .collect(),
        ..saved.clone()
    };
    fill_key(&k, view_flag(RegView::Native64), &rest)
}

/// A plain text value, for the seals.
/// Makes a key for everyone with these permissions, if it isn't there yet.
pub(crate) fn make_closed(path: &str, sddl: &str) -> Result<(), OpError> {
    let view = view_flag(RegView::Native64);
    if key_exists(Hive::LocalMachine, RegView::Native64, path)? {
        return Ok(());
    }
    let like = KeySnapshot {
        sddl: Some(sddl.into()),
        ..Default::default()
    };
    let (k, _) = create(Hive::LocalMachine, path, view, &like)?;
    set_sddl(&k, sddl)
}

pub(crate) fn write_text(path: &str, name: &str, value: &str) -> Result<(), OpError> {
    let k = create_plain(Hive::LocalMachine, path, view_flag(RegView::Native64))?;
    let data = wide(value).iter().flat_map(|c| c.to_le_bytes()).collect();
    set(
        &k,
        &ValueSnapshot {
            name: name.to_string(),
            vtype: REG_SZ.0,
            data,
        },
    )
}

/// A plain number, for Residue's line in Installed apps.
pub(crate) fn write_number(path: &str, name: &str, value: u32) -> Result<(), OpError> {
    let k = create_plain(Hive::LocalMachine, path, view_flag(RegView::Native64))?;
    set(
        &k,
        &ValueSnapshot {
            name: name.to_string(),
            vtype: REG_DWORD.0,
            data: value.to_le_bytes().to_vec(),
        },
    )
}

/// Every part of a value that can hold more than one text, with zeros between them.
pub(crate) fn read_all_text(path: &str, name: &str) -> Result<String, OpError> {
    let v = read_value(Hive::LocalMachine, RegView::Native64, path, name)?;
    Ok(crate::starts::text_of(v.vtype, &v.data).unwrap_or_default())
}

pub(crate) fn read_text(path: &str, name: &str) -> Result<String, OpError> {
    let v = read_value(Hive::LocalMachine, RegView::Native64, path, name)?;
    let w: Vec<u16> = v
        .data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| u16::from_le_bytes(*b))
        .collect();
    Ok(from_wide(&w))
}

#[cfg(test)]
mod tests {
    use super::*;

    const UP: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
    const HIVE: Hive = Hive::LocalMachine;
    const VIEW: RegView = RegView::Native64;

    /// Two keys of this test: one to work on, and one that must stay as it is.
    struct Two(String, String);

    impl Two {
        fn new(name: &str) -> Option<Self> {
            std::env::var_os("RESIDUE_PLANT_TESTS")?;
            let at = |n: &str| format!(r"{UP}\ResidueTest-{name}-{n}-{}", std::process::id());
            let two = Two(at("own"), at("other"));
            for path in [&two.0, &two.1] {
                restore_key(HIVE, VIEW, path, &some_key(), false).unwrap();
            }
            Some(two)
        }

        fn other_is_whole(&self) {
            let now = snapshot(HIVE, VIEW, &self.1).unwrap();
            assert!(now.same_content(&some_key()), "{now:#?}");
        }
    }

    impl Drop for Two {
        fn drop(&mut self) {
            for path in [&self.0, &self.1] {
                if let Ok(k) = open(HIVE, VIEW, path, KEY_READ | delete_right()) {
                    let _ = delete(k);
                }
            }
        }
    }

    fn some_key() -> KeySnapshot {
        let mode = ValueSnapshot {
            name: "Mode".into(),
            vtype: REG_SZ.0,
            data: vec![0x41, 0, 0, 0],
        };
        KeySnapshot {
            values: vec![mode.clone()],
            keys: vec![KeySnapshot {
                name: "Part".into(),
                values: vec![mode],
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    /// Puts a link at `path` that leads to `to`, as another program could.
    fn link(path: &str, to: &str) {
        let w = wide(path);
        let mut k = HKEY::default();
        // SAFETY: a zero-terminated path and a live out pointer.
        check(unsafe {
            RegCreateKeyExW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(w.as_ptr()),
                None,
                PCWSTR::null(),
                REG_OPTION_CREATE_LINK | REG_OPTION_VOLATILE,
                KEY_WRITE | KEY_CREATE_LINK | KEY_WOW64_64KEY,
                None,
                &mut k,
                None,
            )
        })
        .unwrap();
        let k = Key(k);
        let to = format!(r"\Registry\Machine\{to}");
        let data: Vec<u8> = to.encode_utf16().flat_map(u16::to_le_bytes).collect();
        // SAFETY: a zero-terminated name, and the data with its own length.
        check(unsafe {
            RegSetValueExW(
                k.0,
                windows::core::w!("SymbolicLinkValue"),
                None,
                REG_LINK,
                Some(&data),
            )
        })
        .unwrap();
        // The test itself has to work: the way through it leads there.
        let there = format!(r"{path}\Part");
        assert!(open_at(root(HIVE), &there, KEY_READ | view_flag(VIEW)).is_ok());
    }

    #[test]
    fn a_key_that_turns_into_a_link_leads_nowhere() {
        let Some(two) = Two::new("turn") else { return };
        let saved = snapshot(HIVE, VIEW, &two.0).unwrap();
        // After the last look, right before it goes.
        let k = open(HIVE, VIEW, &two.0, KEY_READ | delete_right()).unwrap();
        delete(open(HIVE, VIEW, &two.0, KEY_READ | delete_right()).unwrap()).unwrap();
        link(&two.0, &two.1);
        assert!(delete_saved(k, &saved).is_err());
        two.other_is_whole();
        // It was one all along.
        let refused = |r| assert!(matches!(r, Err(OpError::Refused(_))), "{r:?}");
        refused(remove_key(HIVE, VIEW, &two.0, &saved));
        refused(restore_key(HIVE, VIEW, &two.0, &saved, false));
        refused(restore_key(HIVE, VIEW, &two.0, &saved, true));
        // Or it became one after the look that found nothing there.
        let made = create(HIVE, &two.0, view_flag(VIEW), &KeySnapshot::default());
        refused(made.map(|_| ()));
        two.other_is_whole();
    }

    /// Something writes to the key right after it was compared with its copy.
    #[test]
    fn what_came_after_the_copy_stays() {
        let Some(two) = Two::new("late") else { return };
        let saved = snapshot(HIVE, VIEW, &two.0).unwrap();
        let late = format!(r"{}\Late", two.0);
        let goes = || {
            let k = open(HIVE, VIEW, &two.0, KEY_READ | delete_right()).unwrap();
            delete_saved(k, &saved)
        };
        drop(create(HIVE, &late, view_flag(VIEW), &KeySnapshot::default()).unwrap());
        assert_eq!(goes(), Err(changed()));
        assert_eq!(key_exists(HIVE, VIEW, &late), Ok(true));
        delete(open(HIVE, VIEW, &late, KEY_READ | delete_right()).unwrap()).unwrap();
        let shown = two.0.clone();
        write_text(&shown, "Late", "1").unwrap();
        assert_eq!(goes(), Err(changed()));
        assert_eq!(read_text(&shown, "Late").unwrap(), "1");
        let there = read_value(HIVE, VIEW, &shown, "Late").unwrap();
        remove_value(HIVE, VIEW, &shown, "Late", &there).unwrap();
        assert_eq!(goes(), Ok(()));
        two.other_is_whole();
    }

    #[test]
    fn a_link_in_a_key_goes_alone() {
        let Some(two) = Two::new("inside") else {
            return;
        };
        link(&format!(r"{}\Way", two.0), &two.1);
        let k = open(HIVE, VIEW, &two.0, KEY_READ | delete_right()).unwrap();
        delete(k).unwrap();
        assert_eq!(key_exists(HIVE, VIEW, &two.0), Ok(false));
        two.other_is_whole();
    }

    #[test]
    fn nobody_else_may_change_a_key_until_it_is_whole() {
        let Some(two) = Two::new("closed") else {
            return;
        };
        let like = KeySnapshot {
            sddl: Some(String::new()),
            ..Default::default()
        };
        let path = format!(r"{}\New", two.0);
        let (k, new) = create(HIVE, &path, view_flag(VIEW), &like).unwrap();
        assert!(new);
        let sddl = key_sddl(&k).unwrap();
        let (_, list) = sddl.split_once("D:").unwrap();
        assert!(list.starts_with("P"), "{sddl}");
        for entry in list.split('(').skip(1) {
            let who = entry.trim_end_matches(')').rsplit(';').next().unwrap();
            assert!(["OW", "SY", "BA"].contains(&who), "{sddl}");
        }
        let again = create(HIVE, &path, view_flag(VIEW), &like).unwrap();
        assert!(!again.1);
    }

    #[test]
    fn a_part_of_the_network_is_read() {
        let name: Vec<u16> = "PackedCatalogItem".encode_utf16().collect();
        let data = b"%ProgramData%\\Orbit\\lsp.dll\0\xcc\xcc";
        let file = in_catalog(&name, REG_BINARY.0, data);
        assert_eq!(file.as_deref(), Some(r"%ProgramData%\Orbit\lsp.dll"));
        assert_eq!(in_catalog(&name, REG_SZ.0, data), None);
        assert_eq!(in_catalog(&[65], REG_BINARY.0, data), None);
    }

    #[test]
    fn a_key_that_someone_else_made_is_not_filled() {
        let saved = KeySnapshot {
            sddl: Some("O:SYG:SYD:AI(A;CIID;KA;;;SY)(A;CIID;KR;;;BU)".into()),
            keys: vec![KeySnapshot {
                name: "Parts".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let now = |sddl: &str| KeySnapshot {
            sddl: Some(sddl.into()),
            ..Default::default()
        };
        let ours = |sddl: &str| is_ours(HIVE, &now(sddl), &saved);
        assert!(ours(saved.sddl.as_ref().unwrap()));
        assert!(ours(&format!("O:BAG:BA{NOBODY_ELSE}")));
        let ann = "S-1-5-21-1-2-3-1001";
        assert!(!ours(&format!("O:{ann}G:{ann}{NOBODY_ELSE}")));
        assert!(!ours(&format!("O:BAG:BAD:(A;;KA;;;{ann})")));
        let mut half = now(saved.sddl.as_ref().unwrap());
        half.keys = vec![KeySnapshot {
            name: "Parts".into(),
            ..now(&format!("O:{ann}G:{ann}{NOBODY_ELSE}"))
        }];
        assert!(!is_ours(HIVE, &half, &saved));
        // A newer setup closed it better than it was.
        let better = "O:SYG:SYD:PAI(A;CI;KA;;;SY)(A;CI;KA;;;BA)";
        assert!(!ours(better));
        let hers = Hive::CurrentUser;
        assert!(!is_ours(hers, &now(better), &saved));
        let half = now(&format!("O:{ann}G:{ann}{NOBODY_ELSE}"));
        assert!(is_ours(hers, &half, &saved));
    }

    #[test]
    fn a_key_behind_a_link_is_left_alone() {
        let Some(two) = Two::new("behind") else {
            return;
        };
        delete(open(HIVE, VIEW, &two.0, KEY_READ | delete_right()).unwrap()).unwrap();
        link(&two.0, &two.1);
        let part = format!(r"{}\Part", two.0);
        let new = format!(r"{}\New", two.0);
        let refused =
            |r: Result<(), OpError>| assert!(matches!(r, Err(OpError::Refused(_))), "{r:?}");
        refused(snapshot(HIVE, VIEW, &part).map(|_| ()));
        refused(remove_key(HIVE, VIEW, &part, &some_key().keys[0]));
        refused(restore_key(HIVE, VIEW, &new, &some_key(), false));
        refused(restore_value(HIVE, VIEW, &new, &some_key().values[0]));
        two.other_is_whole();
    }

    #[test]
    fn where_a_key_really_is() {
        for (real, path) in [
            (r"\REGISTRY\MACHINE\SOFTWARE\Zephyr", r"Software\Zephyr"),
            (
                r"\REGISTRY\MACHINE\SOFTWARE\WOW6432Node\Zephyr",
                r"SOFTWARE\Zephyr",
            ),
            (
                r"\REGISTRY\MACHINE\SYSTEM\ControlSet001\Services\z",
                r"SYSTEM\CurrentControlSet\Services\z",
            ),
        ] {
            assert!(is_same_place(real, path), "{real}");
        }
        for (real, path) in [
            (
                r"\REGISTRY\MACHINE\SOFTWARE\Orbit\App",
                r"SOFTWARE\Zephyr\App",
            ),
            (
                r"\REGISTRY\USER\S-1-5-21-1\Software\Zephyr",
                r"SOFTWARE\Zephyr",
            ),
            (
                r"\REGISTRY\MACHINE\SOFTWARE\ControlSet001",
                r"SOFTWARE\CurrentControlSet",
            ),
            ("", ""),
        ] {
            assert!(!is_same_place(real, path), "{real}");
        }
    }
}
