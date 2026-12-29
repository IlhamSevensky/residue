//! Lists what is in a registry key. `winreg` does it with a buffer that is too small for the
//! longest name that Windows allows, and tells Windows that it is larger: a long name, which
//! any program can give to a value, would be written over other memory. It also goes on without
//! end in a key that is deleted meanwhile. `clippy.toml` refuses its two ways to list.

use std::io;

use windows::core::PWSTR;
use windows::Win32::Foundation::{
    ERROR_INVALID_DATA, ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS, WIN32_ERROR,
};
use windows::Win32::System::Registry::{RegEnumKeyExW, RegEnumValueW, HKEY};
use winreg::enums::RegType;
use winreg::{RegKey, RegValue};

/// The longest name of a value that Windows allows has 16,383 characters.
const NAME: usize = 0x4000;
/// More than this in one value is not read.
const MOST: usize = 64 * 1024 * 1024;

pub trait Listed {
    /// The names of the keys directly in this one.
    fn keys(&self) -> Keys<'_>;
    /// Its values with their names.
    fn values(&self) -> Values<'_>;
}

impl Listed for RegKey {
    fn keys(&self) -> Keys<'_> {
        Keys {
            key: self,
            next: 0,
            name: vec![0; 256],
        }
    }

    fn values(&self) -> Values<'_> {
        Values {
            key: self,
            next: 0,
            name: vec![0; 256],
            data: vec![0; 1024],
        }
    }
}

/// After this there is nothing more: Windows gives the same error for every number.
const OVER: u32 = u32::MAX;

fn error(e: WIN32_ERROR) -> io::Error {
    io::Error::from_raw_os_error(e.0 as i32)
}

fn text(name: &[u16]) -> io::Result<String> {
    String::from_utf16(name).map_err(|_| error(ERROR_INVALID_DATA))
}

pub struct Keys<'k> {
    key: &'k RegKey,
    next: u32,
    name: Vec<u16>,
}

impl Iterator for Keys<'_> {
    type Item = io::Result<String>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.next == OVER {
            return None;
        }
        let mut len = self.name.len() as u32;
        // SAFETY: `len` holds the size of the buffer.
        let e = unsafe {
            RegEnumKeyExW(
                HKEY(self.key.raw_handle() as _),
                self.next,
                Some(PWSTR(self.name.as_mut_ptr())),
                &mut len,
                None,
                None,
                None,
                None,
            )
        };
        match e {
            ERROR_SUCCESS => {
                self.next += 1;
                Some(text(&self.name[..len as usize]))
            }
            ERROR_NO_MORE_ITEMS => None,
            e => {
                self.next = OVER;
                Some(Err(error(e)))
            }
        }
    }
}

pub struct Values<'k> {
    key: &'k RegKey,
    next: u32,
    name: Vec<u16>,
    data: Vec<u8>,
}

impl Iterator for Values<'_> {
    type Item = io::Result<(String, RegValue<'static>)>;

    fn next(&mut self) -> Option<Self::Item> {
        while self.next != OVER {
            let (mut len, mut size) = (self.name.len() as u32, self.data.len() as u32);
            let mut kind = 0u32;
            // SAFETY: `len` and `size` hold the sizes of the two buffers.
            let e = unsafe {
                RegEnumValueW(
                    HKEY(self.key.raw_handle() as _),
                    self.next,
                    Some(PWSTR(self.name.as_mut_ptr())),
                    &mut len,
                    None,
                    Some(&mut kind),
                    Some(self.data.as_mut_ptr()),
                    Some(&mut size),
                )
            };
            match e {
                ERROR_SUCCESS => {
                    self.next += 1;
                    let name = text(&self.name[..len as usize]);
                    let bytes = self.data[..size as usize].to_vec();
                    let value = type_of(kind).map(|vtype| RegValue {
                        bytes: bytes.into(),
                        vtype,
                    });
                    return Some(name.and_then(|n| Ok((n, value?))));
                }
                // Windows doesn't say which of the two is too small.
                ERROR_MORE_DATA if self.name.len() < NAME => self.name.resize(NAME, 0),
                ERROR_MORE_DATA if self.data.len() < MOST => {
                    // It can grow again before the next look.
                    let more = (size as usize).max(self.data.len() * 2).min(MOST);
                    self.data.resize(more, 0);
                }
                ERROR_NO_MORE_ITEMS => return None,
                // Only this one can't be read.
                ERROR_MORE_DATA => {
                    self.next += 1;
                    return Some(Err(error(e)));
                }
                e => {
                    self.next = OVER;
                    return Some(Err(error(e)));
                }
            }
        }
        None
    }
}

fn type_of(kind: u32) -> io::Result<RegType> {
    use RegType::*;
    const ALL: [RegType; 12] = [
        REG_NONE,
        REG_SZ,
        REG_EXPAND_SZ,
        REG_BINARY,
        REG_DWORD,
        REG_DWORD_BIG_ENDIAN,
        REG_LINK,
        REG_MULTI_SZ,
        REG_RESOURCE_LIST,
        REG_FULL_RESOURCE_DESCRIPTOR,
        REG_RESOURCE_REQUIREMENTS_LIST,
        REG_QWORD,
    ];
    let found = ALL.get(kind as usize).cloned();
    found.ok_or_else(|| error(ERROR_INVALID_DATA))
}

#[cfg(test)]
mod tests {
    use super::*;
    use winreg::enums::HKEY_CURRENT_USER;

    /// Any program can write such names into the lists that Residue reads as administrator.
    #[test]
    fn the_longest_names_are_read_whole() {
        let path = format!(r"Software\ResidueTest-listed-{}", std::process::id());
        let user = RegKey::predef(HKEY_CURRENT_USER);
        let (key, _) = user.create_subkey(&path).unwrap();
        let mut names: Vec<String> = [1, 255, 2047, 2048, 5000, 16_383]
            .iter()
            .map(|n| "x".repeat(*n))
            .collect();
        for n in &names {
            key.set_value(n, &"orbit").unwrap();
        }
        let long = "y".repeat(100_000);
        key.set_value("long", &long).unwrap();
        names.push("long".into());
        let odd = RegValue {
            bytes: vec![1, 2, 3].into(),
            vtype: RegType::REG_BINARY,
        };
        key.set_raw_value("", &odd).unwrap();
        names.push(String::new());
        let mut found: Vec<(String, RegValue)> = key.values().map(Result::unwrap).collect();
        found.sort_by_key(|(n, _)| n.len());
        names.sort_by_key(String::len);
        assert!(found.iter().map(|(n, _)| n).eq(names.iter()));
        assert_eq!(found[0].1, odd);
        let of_long = found.iter().find(|(n, _)| n == "long").unwrap();
        assert_eq!(of_long.1.to_string().trim_matches('"').len(), long.len());

        for n in ["a", "b"] {
            key.create_subkey(n).unwrap();
        }
        assert_eq!(key.keys().map(Result::unwrap).count(), 2);
        // It goes while it is read.
        let (mut keys, mut values) = (key.keys(), key.values());
        assert!(keys.next().is_some() && values.next().is_some());
        user.delete_subkey_all(&path).unwrap();
        assert!(keys.count() <= 1 && values.count() <= 1);
    }
}
