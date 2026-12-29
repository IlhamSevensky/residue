//! From the kernel's names of files and keys to the ones that people know.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use residue_core::model::Hive;
use residue_core::paths::is_judgeable;
use residue_core::trace::Key;
use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::QueryDosDeviceW;

use super::wide;

/// The time of an event, in milliseconds since 1970.
pub(super) fn since_1970(filetime: i64) -> u64 {
    const BETWEEN: i64 = 11_644_473_600_000;
    (filetime / 10_000 - BETWEEN).max(0) as u64
}

/// Whose settings are listened to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Whose {
    /// One person's, by their SID in small letters, and the PC's.
    One(String),
    /// Everybody's, each with the person's SID.
    Everyone,
}

/// From the kernel's names to the ones people know.
pub(super) struct Names {
    /// Device path in lower case, and its drive (`C:`).
    drives: Vec<(String, String)>,
    /// When the drives were looked up last.
    looked: Instant,
    pub(super) whose: Whose,
}

impl Names {
    pub(super) fn new(whose: Whose) -> Self {
        Names {
            drives: drives(),
            looked: Instant::now(),
            whose,
        }
    }

    /// `None` for what is not on a drive, such as pipes.
    pub(super) fn file(&mut self, name: &str) -> Option<String> {
        const DISK: &str = r"\device\harddiskvolume";
        let known = self.on_drive(name);
        let is_disk = name
            .get(..DISK.len())
            .is_some_and(|h| h.eq_ignore_ascii_case(DISK));
        // A USB drive that was plugged in since. Some volumes never get a letter.
        if known.is_none() && is_disk && self.looked.elapsed() > Duration::from_secs(5) {
            self.drives = drives();
            self.looked = Instant::now();
            return self.on_drive(name);
        }
        // Any program can report one on the network.
        known.filter(|p| is_judgeable(p))
    }

    fn on_drive(&self, name: &str) -> Option<String> {
        if let Some(p) = name.strip_prefix(r"\??\") {
            return Some(p.to_string());
        }
        self.drives.iter().find_map(|(device, drive)| {
            let head = name.get(..device.len())?;
            let rest = &name[device.len()..];
            (head.eq_ignore_ascii_case(device) && rest.starts_with('\\'))
                .then(|| format!("{drive}{rest}"))
        })
    }

    /// The full name of a new key of which only the end is known: programs keep
    /// the top of a hive open, so the end starts with `Software`.
    pub(super) fn guess(&self, end: &str) -> Option<String> {
        let Whose::One(user) = &self.whose else {
            return None;
        };
        let (first, _) = end.split_once('\\')?;
        if !first.eq_ignore_ascii_case("software") {
            return None;
        }
        // One that was made just now. An old one can have the same end.
        const JUST_NOW: u64 = 10 * 60 * 1000;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
        let since = (now.as_millis() as u64).saturating_sub(JUST_NOW);
        let is_new = |hive| key_written(hive, end, user).map(|t| t >= since);
        let (pc, own) = (is_new(Hive::LocalMachine), is_new(Hive::CurrentUser));
        if pc == Some(false) || own == Some(false) {
            return None;
        }
        match (pc.is_some(), own.is_some()) {
            (true, false) => Some(format!(r"\REGISTRY\MACHINE\{end}")),
            (false, true) => Some(format!(r"\REGISTRY\USER\{user}\{end}")),
            // In both or in none: nobody can say.
            _ => None,
        }
    }

    /// Keys of the machine, and of the people whose keys are asked for, with whose they
    /// are.
    pub(super) fn key(&self, name: &str) -> Option<(Key, Option<String>)> {
        let mut parts = name.trim_start_matches('\\').splitn(3, '\\');
        if !parts.next()?.eq_ignore_ascii_case("REGISTRY") {
            return None;
        }
        let root = parts.next()?;
        let rest = parts.next()?;
        if root.eq_ignore_ascii_case("MACHINE") {
            let key = Key {
                hive: Hive::LocalMachine,
                path: rest.to_string(),
            };
            return Some((key, None));
        }
        let (sid, below) = rest.split_once('\\')?;
        let sid = sid.to_lowercase();
        // A person's file types are a hive of their own.
        let (sid, classes) = match sid.strip_suffix("_classes") {
            Some(s) => (s, true),
            None => (sid.as_str(), false),
        };
        let wanted = match &self.whose {
            Whose::One(user) => !user.is_empty() && sid == user,
            Whose::Everyone => residue_core::trace::is_person(sid),
        };
        if !wanted || !root.eq_ignore_ascii_case("USER") {
            return None;
        }
        let path = if classes {
            format!(r"Software\Classes\{below}")
        } else {
            below.to_string()
        };
        let key = Key {
            hive: Hive::CurrentUser,
            path,
        };
        Some((key, Some(sid.to_uppercase())))
    }
}

/// Every drive letter, by the name of its device in small letters.
fn drives() -> Vec<(String, String)> {
    let mut drives = Vec::new();
    for letter in 'A'..='Z' {
        let drive = format!("{letter}:");
        let w = wide(&drive);
        let mut buf = [0u16; 1024];
        // SAFETY: a zero-terminated name and a live buffer.
        let n = unsafe { QueryDosDeviceW(PCWSTR(w.as_ptr()), Some(&mut buf)) } as usize;
        if n > 0 {
            let end = buf.iter().position(|c| *c == 0).unwrap_or(n);
            drives.push((String::from_utf16_lossy(&buf[..end]).to_lowercase(), drive));
        }
    }
    drives
}

/// When a key was last written to, in milliseconds since 1970. `None` when it isn't
/// there or can't be read. `user` is the SID of the person that `HKCU` means.
pub fn key_written(hive: Hive, path: &str, user: &str) -> Option<u64> {
    use winreg::enums::*;
    let (root, path) = match hive {
        Hive::LocalMachine => (HKEY_LOCAL_MACHINE, path.to_string()),
        Hive::CurrentUser if user.is_empty() => return None,
        Hive::CurrentUser => (HKEY_USERS, format!(r"{user}\{path}")),
    };
    let key = winreg::RegKey::predef(root)
        .open_subkey_with_flags(path, KEY_QUERY_VALUE | KEY_WOW64_64KEY)
        .ok()?;
    written(&key)
}

/// The same for an open key.
pub fn written(key: &winreg::RegKey) -> Option<u64> {
    let t = key.query_info().ok()?.last_write_time;
    let ticks = i64::from(t.dwHighDateTime) << 32 | i64::from(t.dwLowDateTime);
    Some(since_1970(ticks))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names() -> Names {
        Names {
            drives: vec![(r"\device\harddiskvolume3".into(), "C:".into())],
            looked: Instant::now(),
            whose: Whose::One("s-1-5-21-1-2-3-1001".into()),
        }
    }

    #[test]
    fn file_names() {
        let mut n = names();
        assert_eq!(
            n.file(r"\Device\HarddiskVolume3\Program Files\App")
                .unwrap(),
            r"C:\Program Files\App"
        );
        assert_eq!(n.file(r"\??\C:\x.exe").unwrap(), r"C:\x.exe");
        assert!(n.file(r"\Device\HarddiskVolume30\x").is_none());
        assert!(n.file(r"\Device\NamedPipe\x").is_none());
    }

    #[test]
    fn key_names() {
        let n = names();
        let show = |s: &str| {
            let (k, _) = n.key(s)?;
            Some(format!(r"{}\{}", k.hive.short(), k.path))
        };
        assert_eq!(
            show(r"\REGISTRY\MACHINE\SOFTWARE\WOW6432Node\V").unwrap(),
            r"HKLM\SOFTWARE\WOW6432Node\V"
        );
        assert_eq!(
            show(r"\REGISTRY\USER\S-1-5-21-1-2-3-1001\Software\V").unwrap(),
            r"HKCU\Software\V"
        );
        assert_eq!(
            show(r"\REGISTRY\USER\S-1-5-21-1-2-3-1001_Classes\V.File").unwrap(),
            r"HKCU\Software\Classes\V.File"
        );
        assert!(show(r"\REGISTRY\USER\S-1-5-21-9-9-9-500\Software\V").is_none());
        assert!(show(r"\REGISTRY\A\{x}\V").is_none());
    }

    #[test]
    fn keys_of_everyone_come_with_their_owner() {
        let n = Names {
            whose: Whose::Everyone,
            ..names()
        };
        let whose = |s: &str| n.key(s).map(|(_, p)| p);
        let ann = Some(Some("S-1-5-21-1-2-3-1001".to_string()));
        assert_eq!(whose(r"\REGISTRY\USER\S-1-5-21-1-2-3-1001\Software\V"), ann);
        assert_eq!(whose(r"\REGISTRY\USER\S-1-5-21-1-2-3-1001_Classes\V"), ann);
        assert_eq!(whose(r"\REGISTRY\MACHINE\SOFTWARE\V"), Some(None));
        assert_eq!(whose(r"\REGISTRY\USER\S-1-5-18\Software\V"), None);
    }

    #[test]
    fn times() {
        assert_eq!(since_1970(116_444_736_000_000_000), 0);
        assert_eq!(since_1970(116_444_736_010_000_000), 1000);
        assert_eq!(since_1970(5), 0);
    }
}
