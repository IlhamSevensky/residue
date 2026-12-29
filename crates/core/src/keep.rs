//! The small files in which Residue remembers things. A power cut in the middle of a
//! write must not lose them, and a file that can't be read now is never replaced by an
//! empty one.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

/// Runs what it gets, once, with the rights that files in the person's own folders are
/// changed with. When it can't, it doesn't run it.
pub type Rights = fn(&mut dyn FnMut());

static RIGHTS: OnceLock<Rights> = OnceLock::new();

/// From here on everything in this module is done with `rights`. For a program that
/// runs as administrator: any program of the person can put a link in these places.
pub fn change_with(rights: Rights) {
    let _ = RIGHTS.set(rights);
}

/// Does something with those files with the rights that [`change_with`] was given.
pub fn changing<T>(mut change: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let Some(rights) = RIGHTS.get() else {
        return change();
    };
    let mut done = None;
    rights(&mut || done = Some(change()));
    done.unwrap_or_else(|| Err(io::ErrorKind::PermissionDenied.into()))
}

/// What became of reading a file.
#[derive(Debug)]
pub enum Kept<T> {
    /// There is none yet.
    Missing,
    Good(T),
    /// Neither the file nor its last good copy makes sense.
    Damaged,
    /// Another program holds it. What it says is not lost, so don't write over it.
    Busy(io::Error),
}

impl<T: Default> Kept<T> {
    /// What it says, or the start of a new one.
    pub fn or_new(self) -> T {
        match self {
            Kept::Good(t) => t,
            _ => T::default(),
        }
    }
}

fn beside(path: &Path, end: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(end);
    path.with_file_name(name)
}

/// Reads a file, trying again for a moment while something else has it open. Also with those
/// rights: a link there can lead to the files of someone else.
pub fn bytes(path: &Path) -> io::Result<Vec<u8>> {
    let read = || changing(|| fs::read(path));
    let mut last = read();
    for _ in 0..10 {
        match &last {
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                std::thread::sleep(Duration::from_millis(50));
                last = read();
            }
            _ => break,
        }
    }
    last
}

/// The names of the files in a folder with this ending.
pub fn list(dir: &Path, ending: &str) -> Vec<String> {
    let all = changing(|| {
        let names = fs::read_dir(dir)?.flatten().map(|e| e.file_name());
        Ok(names.map(|n| n.to_string_lossy().into_owned()).collect())
    });
    let mut all: Vec<String> = all.unwrap_or_default();
    all.retain(|n| n.ends_with(ending));
    all
}

/// Reads the file, or its last good copy when it is damaged or gone.
pub fn read<T>(path: &Path, parse: impl Fn(&[u8]) -> Option<T>) -> Kept<T> {
    let mut missing = true;
    for p in [path.to_path_buf(), beside(path, ".bak")] {
        match bytes(&p) {
            Ok(b) => {
                missing = false;
                if let Some(t) = parse(&b) {
                    return Kept::Good(t);
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Kept::Busy(e),
        }
    }
    if missing {
        Kept::Missing
    } else {
        Kept::Damaged
    }
}

/// Writes the file and keeps the one before it as the last good copy. One that `good`
/// doesn't recognize is put aside instead, and one that can't be read is left alone.
pub fn write(path: &Path, new: &[u8], good: impl Fn(&[u8]) -> bool) -> io::Result<()> {
    changing(|| {
        let old = match bytes(path) {
            Ok(b) => Some(good(&b)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        let temp = complete(path, new)?;
        if let Some(good) = old {
            let aside = beside(path, if good { ".bak" } else { ".damaged" });
            fs::rename(path, aside)?;
        }
        // When the power goes right here, reading falls back to the copy.
        fs::rename(temp, path)
    })
}

/// Writes the file in one step, whatever was in it before.
pub fn replace(path: &Path, new: &[u8]) -> io::Result<()> {
    changing(|| fs::rename(complete(path, new)?, path))
}

/// Deletes the file and what was kept of it.
pub fn forget(path: &Path) -> io::Result<()> {
    changing(|| {
        for end in [".bak", ".damaged", ".tmp"] {
            let _ = fs::remove_file(beside(path, end));
        }
        fs::remove_file(path)
    })
}

/// The new file next to the old one, complete and on disk.
fn complete(path: &Path, new: &[u8]) -> io::Result<PathBuf> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let temp = beside(path, ".tmp");
    // Not into what is there by then: it can be a link to another file.
    let _ = fs::remove_file(&temp);
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    f.write_all(new)?;
    f.sync_all()?;
    Ok(temp)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn number(b: &[u8]) -> Option<u32> {
        std::str::from_utf8(b).ok()?.parse().ok()
    }

    fn is_number(b: &[u8]) -> bool {
        number(b).is_some()
    }

    #[test]
    fn a_damaged_file_costs_only_the_last_change() {
        let dir = std::env::temp_dir().join(format!("residue-keep-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("n.json");
        assert!(matches!(read(&path, number), Kept::Missing));
        write(&path, b"1", is_number).unwrap();
        write(&path, b"2", is_number).unwrap();
        assert!(matches!(read(&path, number), Kept::Good(2)));
        // Cut off in the middle, or gone between the two steps.
        fs::write(&path, b"?").unwrap();
        assert!(matches!(read(&path, number), Kept::Good(1)));
        fs::remove_file(&path).unwrap();
        assert!(matches!(read(&path, number), Kept::Good(1)));
        // The good copy is not replaced by the damaged file.
        fs::write(&path, b"?").unwrap();
        write(&path, b"3", is_number).unwrap();
        assert_eq!(fs::read(dir.join("n.json.damaged")).unwrap(), b"?");
        assert_eq!(fs::read(dir.join("n.json.bak")).unwrap(), b"1");
        assert!(matches!(read(&path, number), Kept::Good(3)));
        fs::write(dir.join("n.json.bak"), b"?").unwrap();
        fs::write(&path, b"?").unwrap();
        assert!(matches!(read(&path, number), Kept::Damaged));
        // Something that can't be read at all: a folder stands in for a held file.
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(matches!(read(&path, number), Kept::Busy(_)));
        assert!(write(&path, b"4", is_number).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }
}
