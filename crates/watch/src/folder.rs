//! The service's own folder, the only place that it writes to: one file for each
//! installation, one with the apps that nobody has opened yet, and one about itself.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use residue_core::channel::Channel;
use residue_core::keep;
use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::note::{valid_id, Health, Note, Unopened, KEPT_DAYS, MAX_NOTE};

/// More files than this are nobody's installations.
const MOST_FILES: usize = 1000;

/// More installations than anyone leaves for Residue to pick up, and the room that they may
/// take on the disk. The oldest go first.
const MOST_NOTES: usize = 200;
const MOST_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct Folder(PathBuf);

impl Folder {
    /// Inside `program_data`, Windows' folder for the data that all people share.
    pub fn inside(program_data: &Path) -> Self {
        let name = Channel::current().data_dir_name();
        Folder(program_data.join(name).join("recorder"))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(format!("{name}.json"))
    }

    fn read<T: DeserializeOwned>(&self, name: &str) -> Option<T> {
        serde_json::from_slice(&bytes(&self.file(name))?).ok()
    }

    fn write(&self, name: &str, what: &impl Serialize) -> io::Result<()> {
        keep::replace(&self.file(name), &serde_json::to_vec(what)?)
    }

    /// The installations it has written down, the oldest first.
    pub fn notes(&self) -> Vec<Note> {
        self.ids().iter().filter_map(|id| self.note(id)).collect()
    }

    pub fn note(&self, id: &str) -> Option<Note> {
        let n = Note::parse(&bytes(&self.file(id))?)?;
        (n.id == id).then_some(n)
    }

    /// The names of its notes, the oldest first: they begin with the time.
    pub fn ids(&self) -> Vec<String> {
        let files = fs::read_dir(&self.0).into_iter().flatten().flatten();
        let mut out: Vec<String> = files
            .filter_map(|f| {
                let name = f.file_name().into_string().ok()?;
                let id = name.strip_suffix(".json")?;
                valid_id(id).then(|| id.to_string())
            })
            .take(MOST_FILES)
            .collect();
        out.sort();
        out
    }

    /// One that is bigger than Residue would read isn't written: nobody misses it later.
    pub fn write_note(&self, n: &Note) -> io::Result<()> {
        let text = serde_json::to_vec(n)?;
        if text.len() as u64 > MAX_NOTE {
            return self.drop_note(&n.id);
        }
        self.make_room(&n.id, text.len() as u64, MOST_BYTES);
        keep::replace(&self.file(&n.id), &text)
    }

    /// Deletes the oldest notes when there are too many of them. `id` is about to be
    /// written.
    fn make_room(&self, id: &str, size: u64, most: u64) {
        let mut all = self.ids();
        all.retain(|x| x != id);
        let size_of = |id: &String| fs::metadata(self.file(id)).map_or(0, |m| m.len());
        let mut bytes = size + all.iter().map(size_of).sum::<u64>();
        let mut left = all.len() + 1;
        for old in &all {
            if left <= MOST_NOTES && bytes <= most {
                break;
            }
            bytes -= size_of(old).min(bytes);
            left -= 1;
            let _ = self.drop_note(old);
        }
    }

    pub fn drop_note(&self, id: &str) -> io::Result<()> {
        if !valid_id(id) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        self.drop_file(id)
    }

    /// With the program's own rights, not those that `keep` changes a person's files
    /// with: only administrators and the service may delete anything here.
    fn drop_file(&self, name: &str) -> io::Result<()> {
        let file = self.file(name);
        let _ = fs::remove_file(file.with_extension("json.tmp"));
        match fs::remove_file(file) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    pub fn unopened(&self) -> Vec<Unopened> {
        self.read("unopened").unwrap_or_default()
    }

    pub fn write_unopened(&self, apps: &[Unopened]) -> io::Result<()> {
        self.write("unopened", &apps)
    }

    pub fn health(&self) -> Option<Health> {
        self.read("health")
    }

    /// For Residue, which runs as administrator and so never writes in here: a link that
    /// something else put in the file's place would lead it anywhere.
    pub fn drop_health(&self) -> io::Result<()> {
        self.drop_file("health")
    }

    pub fn write_health(&self, health: &Health) -> io::Result<()> {
        self.write("health", health)
    }

    /// Deletes what nobody has picked up for three months: `now` in milliseconds since
    /// 1970. Also a file that was only half written.
    pub fn tidy(&self, now: u64) {
        let oldest = now.saturating_sub(u64::from(KEPT_DAYS) * 24 * 3600 * 1000);
        for id in self.ids() {
            // The id begins with the time that the installation started.
            let started = u64::from_str_radix(&id[..12], 16).unwrap_or(0);
            if started < oldest {
                let _ = self.drop_note(&id);
            }
        }
    }
}

/// A file's content, unless it is bigger than any of ours.
fn bytes(path: &Path) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let file = File::open(path).ok()?;
    file.take(MAX_NOTE + 1).read_to_end(&mut out).ok()?;
    (out.len() as u64 <= MAX_NOTE).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_its_own_files_count_and_old_ones_go() {
        let base = std::env::temp_dir().join(format!("residue-watch-{}", std::process::id()));
        let f = Folder::inside(&base);
        fs::create_dir_all(f.path()).unwrap();
        let day = 24 * 3600 * 1000;
        let id = |t: u64| format!("{t:012x}0001");
        for name in [&id(1000 * day), &id(1095 * day), "health", "..", "x"] {
            fs::write(f.path().join(format!("{name}.json")), b"{}").unwrap();
        }
        assert_eq!(f.ids().len(), 2);
        assert!(f.notes().is_empty(), "nothing in them makes sense");
        f.tidy(1100 * day);
        assert_eq!(f.ids(), [id(1095 * day)]);
        assert!(f.drop_note("health").is_err() && f.drop_note(r"..\x").is_err());
        f.drop_note(&id(1095 * day)).unwrap();
        f.drop_note(&id(1095 * day)).unwrap();
        assert!(f.path().join("health.json").exists());
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn the_oldest_notes_go_when_there_are_too_many() {
        let base = std::env::temp_dir().join(format!("residue-room-{}", std::process::id()));
        let f = Folder::inside(&base);
        fs::create_dir_all(f.path()).unwrap();
        let id = |t: usize| format!("{t:012x}0001");
        for t in 1..=MOST_NOTES {
            fs::write(f.path().join(format!("{}.json", id(t))), b"12345").unwrap();
        }
        // One that is there already takes no new place.
        f.make_room(&id(7), 5, MOST_BYTES);
        assert_eq!(f.ids().len(), MOST_NOTES);
        f.make_room(&id(900), 5, MOST_BYTES);
        assert_eq!(f.ids()[0], id(2));
        assert_eq!(f.ids().len(), MOST_NOTES - 1);
        // Three of five bytes each fit into twenty next to the new one.
        f.make_room(&id(901), 5, 20);
        assert_eq!(f.ids(), [id(198), id(199), id(200)]);
        fs::remove_dir_all(&base).unwrap();
    }
}
