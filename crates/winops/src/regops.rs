//! Reading, removing and restoring registry keys and values, as raw types and
//! bytes, so even values with odd types come back exactly.

use residue_core::{Hive, RegView};
use residue_quarantine::{KeySnapshot, OpError, ValueSnapshot};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS};
use windows::Win32::Security::{
    DACL_SECURITY_INFORMATION, GROUP_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION,
    PSECURITY_DESCRIPTOR,
};
use windows::Win32::System::Registry::*;

use crate::machine::{sddl_of, Descriptor};
use crate::{check, from_wide, wide};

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
    open_at(root(hive), path, sam | view_flag(view))
}

fn split(path: &str) -> Result<(&str, &str), OpError> {
    match path.rsplit_once('\\') {
        Some((up, leaf)) if !up.is_empty() && !leaf.is_empty() => Ok((up, leaf)),
        _ => Err(OpError::Refused("Not a key an app would own.".into())),
    }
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
        return Err(OpError::Refused(
            "This is a registry link, so it is left alone.".into(),
        ));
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

fn subkeys(k: &Key) -> Result<Vec<String>, OpError> {
    let mut out = Vec::new();
    loop {
        let mut name = [0u16; 256];
        let mut n = name.len() as u32;
        // SAFETY: `n` holds the buffer's size; a key name is at most 255 characters.
        let e = unsafe {
            RegEnumKeyExW(
                k.0,
                out.len() as u32,
                Some(PWSTR(name.as_mut_ptr())),
                &mut n,
                None,
                None,
                None,
                None,
            )
        };
        if e == ERROR_NO_MORE_ITEMS {
            return Ok(out);
        }
        check(e)?;
        let name = String::from_utf16(&name[..n as usize]).map_err(|_| odd_name())?;
        out.push(name);
    }
}

fn odd_name() -> OpError {
    OpError::Refused("It has a name that can't be saved exactly.".into())
}

/// All values, and the key's class when it has one.
fn values(k: &Key, left: &mut usize) -> Result<(Vec<ValueSnapshot>, Option<String>), OpError> {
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
    let mut out = Vec::new();
    let mut name = vec![0u16; max_name as usize + 1];
    let mut data = vec![0u8; max_data as usize];
    loop {
        let (mut n, mut size, mut vtype) = (name.len() as u32, data.len() as u32, 0u32);
        // SAFETY: `n` and `size` hold the sizes of the two buffers.
        let e = unsafe {
            RegEnumValueW(
                k.0,
                out.len() as u32,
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
        // Windows writes strings in whole characters, so this could not come back.
        let is_text = [REG_SZ.0, REG_EXPAND_SZ.0, REG_MULTI_SZ.0].contains(&vtype);
        if is_text && size % 2 != 0 {
            return Err(OpError::Refused(
                "It has a value that can't be saved exactly.".into(),
            ));
        }
        *left = left
            .checked_sub(size as usize + n as usize * 2 + 16)
            .ok_or_else(|| OpError::Refused("The key is too big to save.".into()))?;
        out.push(ValueSnapshot {
            name: String::from_utf16(&name[..n as usize]).map_err(|_| odd_name())?,
            vtype,
            data: data[..size as usize].to_vec(),
        });
    }
    let class = from_wide(&class[..class_len as usize]);
    Ok((out, (!class.is_empty()).then_some(class)))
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
    if !snapshot(hive, view, path)?.same_content(saved) {
        return Err(changed());
    }
    let (up, leaf) = split(path)?;
    let parent = open(hive, view, up, KEY_READ | KEY_WRITE | delete_right())?;
    let w = wide(leaf);
    // SAFETY: `w` is zero-terminated and outlives the call.
    check(unsafe { RegDeleteTreeW(parent.0, PCWSTR(w.as_ptr())) })
}

fn delete_right() -> REG_SAM_FLAGS {
    REG_SAM_FLAGS(windows::Win32::Storage::FileSystem::DELETE.0)
}

pub(crate) fn changed() -> OpError {
    OpError::Refused("It changed since the scan. Scan again.".into())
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
    match snapshot(hive, view, path) {
        Ok(now) if fill && saved.covers(&now) => {}
        Ok(_) => return Err(OpError::Exists),
        Err(OpError::Missing) => {}
        Err(e) => return Err(e),
    }
    write(root(hive), path, view_flag(view), saved)?;
    if snapshot(hive, view, path)?.same_content(saved) {
        Ok(())
    } else {
        Err(OpError::Io("The restored key is not the same.".into()))
    }
}

/// Creates `path` under `base` with the saved content; keeps what is there.
fn write(base: HKEY, path: &str, view: REG_SAM_FLAGS, saved: &KeySnapshot) -> Result<(), OpError> {
    let k = create(base, path, view, saved.class.as_deref())?;
    fill_key(&k, view, saved)
}

fn create(
    base: HKEY,
    path: &str,
    view: REG_SAM_FLAGS,
    class: Option<&str>,
) -> Result<Key, OpError> {
    let w = wide(path);
    let class = class.map(wide);
    let mut k = HKEY::default();
    // SAFETY: all strings are zero-terminated and outlive the call.
    check(unsafe {
        RegCreateKeyExW(
            base,
            PCWSTR(w.as_ptr()),
            None,
            class
                .as_ref()
                .map_or(PCWSTR::null(), |c| PCWSTR(c.as_ptr())),
            REG_OPTION_NON_VOLATILE,
            KEY_READ | KEY_WRITE | view,
            None,
            &mut k,
            None,
        )
    })?;
    Ok(Key(k))
}

fn fill_key(k: &Key, view: REG_SAM_FLAGS, saved: &KeySnapshot) -> Result<(), OpError> {
    for v in &saved.values {
        if get(k, &v.name)?.is_none() {
            set(k, v)?;
        }
    }
    for sub in &saved.keys {
        write(k.0, &sub.name, view, sub)?;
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
    let k = create(root(hive), key, view_flag(view), None)?;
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
        sddl: None,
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
pub(crate) fn write_text(path: &str, name: &str, value: &str) -> Result<(), OpError> {
    let k = create(HKEY_LOCAL_MACHINE, path, view_flag(RegView::Native64), None)?;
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
    let k = create(HKEY_LOCAL_MACHINE, path, view_flag(RegView::Native64), None)?;
    set(
        &k,
        &ValueSnapshot {
            name: name.to_string(),
            vtype: REG_DWORD.0,
            data: value.to_le_bytes().to_vec(),
        },
    )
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
