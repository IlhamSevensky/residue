//! The maker that a program names in its own file, as Explorer shows it under Details.

use windows::core::{w, PCWSTR};
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};

/// More than any real file says about itself. Anything bigger is left alone.
const MOST: u32 = 1 << 20;

pub(super) fn of_program(path: &str) -> Option<String> {
    let file: Vec<u16> = path.encode_utf16().chain([0]).collect();
    // SAFETY: `file` ends with a zero and outlives the call.
    let size = unsafe { GetFileVersionInfoSizeW(PCWSTR(file.as_ptr()), None) };
    if size == 0 || size > MOST {
        return None;
    }
    // In fours, because that is how the values in it are aligned.
    let mut data = vec![0u32; (size as usize).div_ceil(4)];
    // SAFETY: `data` has room for the `size` bytes that Windows asked for.
    unsafe { GetFileVersionInfoW(PCWSTR(file.as_ptr()), None, size, data.as_mut_ptr().cast()) }
        .ok()?;
    let langs = value(&data, w!(r"\VarFileInfo\Translation"), 2)?;
    let &[lang, page, ..] = langs else {
        return None;
    };
    let name = format!("\\StringFileInfo\\{lang:04x}{page:04x}\\CompanyName\0");
    let name: Vec<u16> = name.encode_utf16().collect();
    let text = String::from_utf16_lossy(value(&data, PCWSTR(name.as_ptr()), 1)?);
    let text = text.trim_end_matches('\0').trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// One value of the version information in `data`. Windows says how long it is in pieces
/// of `unit` bytes for binary values (then `unit` is 2), and in characters for texts (1).
fn value(data: &[u32], name: PCWSTR, unit: usize) -> Option<&[u16]> {
    let mut at = std::ptr::null_mut();
    let mut len = 0u32;
    // SAFETY: `data` is what GetFileVersionInfoW filled, `name` ends with a zero, and both
    // outlive the call.
    let found = unsafe { VerQueryValueW(data.as_ptr().cast(), name, &mut at, &mut len) };
    let units = len as usize / unit;
    let start = (at as usize).checked_sub(data.as_ptr() as usize)?;
    let fits = start.is_multiple_of(2) && start + units * 2 <= std::mem::size_of_val(data);
    if !found.as_bool() || units == 0 || !fits {
        return None;
    }
    // SAFETY: the lines above made sure that all of it is inside `data`, which lives as
    // long as what is returned, and that it is aligned.
    Some(unsafe { std::slice::from_raw_parts(at as *const u16, units) })
}
