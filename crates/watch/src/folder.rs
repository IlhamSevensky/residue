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
        serde_json::from_slice(&read(&self.file(name)).ok()??).ok()
    }

    fn write(&self, name: &str, what: &impl Serialize) -> io::Result<()> {
        keep::replace(&self.file(name), &serde_json::to_vec(what)?)
    }

    /// The installations it has written down, the oldest first.
    pub fn notes(&self) -> Vec<Note> {
        self.ids().iter().filter_map(|id| self.note(id)).collect()
    }

    pub fn note(&self, id: &str) -> Option<Note> {
        self.look(id).ok()?
    }

    /// The same, for whoever deletes what isn't a note: an error says that the file can't be
    /// read now, which is not that there is nothing in it.
    pub fn look(&self, id: &str) -> io::Result<Option<Note>> {
        let n = read(&self.file(id))?.and_then(|b| Note::parse(&b));
        Ok(n.filter(|n| n.id == id))
    }

    /// Whose installation a note is about, from its first few words.
    fn person_of(&self, id: &str) -> Option<String> {
        let mut start = Vec::new();
        let file = File::open(self.file(id)).ok()?;
        file.take(1024).read_to_end(&mut start).ok()?;
        let start = String::from_utf8_lossy(&start);
        // After its beginning come its programs, each with a person as well.
        let start = start.split("\"started\"").next()?;
        let (_, rest) = start.split_once("\"person\":\"")?;
        Some(rest.split('"').next()?.to_string())
    }

    /// Whether a note is another account's, without reading all of it.
    pub fn is_for_another(&self, id: &str, me: &str) -> bool {
        let person = self.person_of(id);
        person.is_some_and(|p| !p.is_empty() && !p.eq_ignore_ascii_case(me))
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

    /// One that is bigger than Residue would read loses some of what it saw, and says so.
    pub fn write_note(&self, n: &Note) -> io::Result<()> {
        self.write_up_to(n, MAX_NOTE)
    }

    fn write_up_to(&self, n: &Note, most: u64) -> io::Result<()> {
        let mut text = serde_json::to_vec(n)?;
        if text.len() as u64 > most {
            let mut less = n.clone();
            while text.len() as u64 > most && less.ledger.halve() {
                text = serde_json::to_vec(&less)?;
            }
            if text.len() as u64 > most {
                return self.drop_note(&n.id);
            }
        }
        self.make_room(n, text.len() as u64, MOST_NOTES, MOST_BYTES);
        keep::replace(&self.file(&n.id), &text)
    }

    /// Deletes notes when there are too many of them: the oldest of whoever has the most, so
    /// that nobody can push out what is for someone else. `n` is about to be written.
    fn make_room(&self, n: &Note, size: u64, most: usize, most_bytes: u64) {
        let mut ids = self.ids();
        ids.retain(|x| *x != n.id);
        let size_of = |id: &String| fs::metadata(self.file(id)).map_or(0, |m| m.len());
        let bytes: u64 = size + ids.iter().map(size_of).sum::<u64>();
        if ids.len() < most && bytes <= most_bytes {
            return;
        }
        let known = ids.into_iter().map(|id| {
            let (person, size) = (self.person_of(&id), size_of(&id));
            (id, person, size)
        });
        let mut all: Vec<(String, Option<String>, u64)> = known.collect();
        all.push((n.id.clone(), n.person.clone(), size));
        loop {
            let bytes: u64 = all.iter().map(|x| x.2).sum();
            if all.len() <= most && bytes <= most_bytes {
                return;
            }
            let share = |who: &Option<String>| -> u64 {
                let theirs = all.iter().filter(|x| x.1 == *who);
                theirs
                    .map(|x| if bytes > most_bytes { x.2 } else { 1 })
                    .sum()
            };
            let others = all.iter().enumerate().filter(|(_, x)| x.0 != n.id);
            let next = others.max_by_key(|(i, x)| (share(&x.1), std::cmp::Reverse(*i)));
            let Some((i, _)) = next else { return };
            let _ = self.drop_note(&all.remove(i).0);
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

/// A file's content, or `None` when it is bigger than any of ours.
fn read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let mut out = Vec::new();
    File::open(path)?.take(MAX_NOTE + 1).read_to_end(&mut out)?;
    Ok((out.len() as u64 <= MAX_NOTE).then_some(out))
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
    fn the_oldest_notes_of_whoever_has_the_most_go() {
        let base = std::env::temp_dir().join(format!("residue-room-{}", std::process::id()));
        let f = Folder::inside(&base);
        fs::create_dir_all(f.path()).unwrap();
        let id = |t: usize| format!("{t:012x}0001");
        let note = |t: usize, person: &str| -> Note {
            serde_json::from_value(serde_json::json!({
                "version": 1, "id": id(t), "kind": "setup", "stage": "done", "person": person,
                "started": 1, "finished": 2, "heard_from": 1, "setup": "", "setup_process": 0,
                "ledger": {"procs": [], "live": {}, "paths": {}, "keys": [], "overflow": false},
                "entries": [], "lost": 0, "gaps": [], "booted_at": "",
            }))
            .unwrap()
        };
        let (ann, bob) = ("S-1-5-21-1-2-3-1001", "S-1-5-21-1-2-3-1002");
        f.write_note(&note(1, ann)).unwrap();
        for t in 2..=6 {
            f.write_note(&note(t, bob)).unwrap();
        }
        assert_eq!(f.person_of(&id(1)).as_deref(), Some(ann));
        // One that is there already takes no new place.
        f.make_room(&note(3, bob), 5, 6, u64::MAX);
        assert_eq!(f.ids().len(), 6);
        f.make_room(&note(7, bob), 5, 6, u64::MAX);
        assert_eq!(f.ids(), [id(1), id(3), id(4), id(5), id(6)]);
        // Also when it is about their size.
        let one = fs::metadata(f.file(&id(1))).unwrap().len();
        f.make_room(&note(8, bob), one, 100, 3 * one);
        assert_eq!(f.ids(), [id(1), id(6)]);
        f.make_room(&note(9, ann), one, 100, 2 * one);
        assert_eq!(f.ids(), [id(6)], "its own older one, when nobody has more");
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_note_that_is_too_big_keeps_what_fits() {
        let base = std::env::temp_dir().join(format!("residue-big-{}", std::process::id()));
        let f = Folder::inside(&base);
        fs::create_dir_all(f.path()).unwrap();
        let made = |i: usize| {
            let path = format!(r"C:\Program Files\Orbit\{i:04}.dll");
            (
                path.to_lowercase(),
                serde_json::json!({"path": path, "folder": false, "by": 0, "moved": false}),
            )
        };
        let paths: serde_json::Map<String, serde_json::Value> = (0..500).map(made).collect();
        let n: Note = serde_json::from_value(serde_json::json!({
            "version": 1, "id": "0123456789abcdef", "kind": "setup", "stage": "done",
            "started": 1, "finished": 2, "heard_from": 1, "setup": "", "setup_process": 0,
            "ledger": {"procs": [{"pid": 1, "parent": null, "image": r"C:\setup.exe",
                "before": false, "ended": true}], "live": {},
                "paths": paths, "keys": [], "overflow": false},
            "entries": [], "lost": 0, "gaps": [], "booted_at": "",
        }))
        .unwrap();
        f.write_up_to(&n, 20_000).unwrap();
        let kept = f.note(&n.id).unwrap();
        assert!(kept.ledger.overflow && kept.ledger.count() > 50);
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_note_without_a_person_is_nobody_elses() {
        let base = std::env::temp_dir().join(format!("residue-whose-{}", std::process::id()));
        let f = Folder::inside(&base);
        fs::create_dir_all(f.path()).unwrap();
        // As older versions wrote them, with a person only next to each program.
        let id = "0123456789abcdef";
        let text = r#"{"version": 1, "id": "0123456789abcdef", "started": 1,
            "ledger": {"procs": [{"pid": 1, "person": "S-1-5-18"}]}}"#;
        fs::write(f.file(id), text.replace([' ', '\n'], "")).unwrap();
        assert!(!f.is_for_another(id, "S-1-5-21-1-2-3-1001"));
        fs::remove_dir_all(&base).unwrap();
    }

    /// Whoever picks notes up deletes what isn't one.
    #[test]
    fn a_note_that_cannot_be_read_now_is_not_a_bad_one() {
        let base = std::env::temp_dir().join(format!("residue-look-{}", std::process::id()));
        let f = Folder::inside(&base);
        fs::create_dir_all(f.path()).unwrap();
        fs::write(f.file("0123456789abcdef"), b"{}").unwrap();
        assert_eq!(f.look("0123456789abcdef").unwrap(), None);
        assert!(f.look("0123456789abcde0").is_err());
        fs::remove_dir_all(&base).unwrap();
    }
}
