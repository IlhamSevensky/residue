//! The store against a fake machine: folders are real folders in a temporary
//! place, everything else is a map. Runs on any OS.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fs;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use residue_core::protect::ProtectedRoots;
use residue_core::{EvidenceClass, Hive, RegView, Target};
use residue_quarantine::*;

const APP: &str = r"C:\Users\ann\AppData\Local\Pixelforge";
const KEY: &str = r"Software\Classes\Pixelforge.Document";
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let p = std::env::temp_dir().join(format!(
            "residue-store-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&p).unwrap();
        Temp(p)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// What is still missing.
#[derive(Clone, Copy)]
enum Half {
    Content,
    Permissions,
}

/// `C:\a\b` lives at `<disk>/a/b`.
struct Fake {
    disk: PathBuf,
    keys: RefCell<BTreeMap<String, KeySnapshot>>,
    values: RefCell<BTreeMap<String, ValueSnapshot>>,
    in_use: Cell<bool>,
    /// Remove only part of the next key, then stop as a crash would.
    half_key: Cell<bool>,
    /// The same when a key comes back.
    half_back: Cell<Option<Half>>,
    /// Bytes the drive still has room for.
    room: Cell<Option<usize>>,
    /// Until when another program holds every record.
    held_until: Cell<Option<Instant>>,
    /// What was made to go to disk, with the record as it was then.
    flushed: RefCell<Vec<(Target, State)>>,
    flush_fails: Cell<bool>,
    /// What every item starts.
    starts: Cell<Starts>,
    /// Something that stays starts a program in every folder.
    /// The same for a second program of each item.
    other: Cell<Starts>,
    needed: Cell<bool>,
    /// Who decides about the name of a folder.
    folder: Cell<Starts>,
    /// Whether an item names any folder that is asked about.
    names: Cell<bool>,
    /// Who can take a folder's name while it is away, when that is something else.
    taken: Cell<Option<Starts>>,
    /// What has the name that others can take, for every program and folder.
    home: Cell<Option<&'static str>>,
    /// Whether putting a folder back makes the one above it again.
    makes: Cell<bool>,
    /// Where a link in every kept folder leads to.
    link: Cell<Option<&'static str>>,
    /// Kept files with this name can't be read.
    closed: Cell<&'static str>,
    root: PathBuf,
}

impl Fake {
    fn new(t: &Temp) -> Self {
        let f = Fake {
            disk: t.0.join("disk"),
            keys: Default::default(),
            values: Default::default(),
            in_use: Cell::new(false),
            half_key: Cell::new(false),
            half_back: Cell::new(None),
            room: Cell::new(None),
            held_until: Cell::new(None),
            flushed: Default::default(),
            flush_fails: Cell::new(false),
            starts: Cell::new(Starts::Safely),
            other: Cell::new(Starts::Safely),
            folder: Cell::new(Starts::Safely),
            needed: Cell::new(false),
            names: Cell::new(false),
            link: Cell::new(None),
            taken: Cell::new(None),
            home: Cell::new(None),
            makes: Cell::new(false),
            closed: Cell::new("-"),
            root: t.0.join("quarantine"),
        };
        let app = f.real(APP);
        fs::create_dir_all(app.join("sub")).unwrap();
        fs::write(app.join("save.dat"), b"progress").unwrap();
        fs::write(app.join("sub").join("a.txt"), b"a").unwrap();
        f.keys.borrow_mut().insert(KEY.into(), key());
        f.values.borrow_mut().insert(
            format!(r"{RUN} : Tray"),
            ValueSnapshot {
                name: "Tray".into(),
                vtype: 1,
                data: vec![65, 0, 0, 0],
            },
        );
        f
    }

    fn real(&self, path: &str) -> PathBuf {
        path[3..]
            .split('\\')
            .fold(self.disk.clone(), |p, s| p.join(s))
    }

    /// Everything on the fake machine, to compare before and after.
    fn state(&self) -> String {
        fn walk(p: &Path, out: &mut Vec<String>) {
            let mut es: Vec<_> = fs::read_dir(p)
                .unwrap()
                .flatten()
                .map(|e| e.path())
                .collect();
            es.sort();
            for e in es {
                if e.is_dir() {
                    out.push(format!("{}/", e.display()));
                    walk(&e, out);
                } else {
                    out.push(format!("{} {:?}", e.display(), fs::read(&e).unwrap()));
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.disk, &mut out);
        format!("{out:?}{:?}{:?}", self.keys, self.values)
    }
}

fn key() -> KeySnapshot {
    let v = |n: &str, t, d: &[u8]| ValueSnapshot {
        name: n.into(),
        vtype: t,
        data: d.to_vec(),
    };
    KeySnapshot {
        class: None,
        name: "Pixelforge.Document".into(),
        sddl: Some("O:BAG:BAD:(A;;KA;;;BA)".into()),
        values: vec![v("", 1, &[1, 2]), v("odd", 11, &[0; 8])],
        keys: vec![KeySnapshot {
            name: "shell".into(),
            values: vec![v("x", 3, &[9])],
            ..Default::default()
        }],
    }
}

impl Ops for Fake {
    fn capture(&self, t: &Target) -> Result<Saved, OpError> {
        match t {
            Target::Folder { path } => {
                fs::symlink_metadata(self.real(path)).map_err(|_| OpError::Missing)?;
                Ok(Saved::Path {
                    name: residue_core::paths::file_name(path).into(),
                })
            }
            Target::RegKey { key, .. } => self
                .keys
                .borrow()
                .get(key)
                .cloned()
                .map(|key| Saved::RegKey { key })
                .ok_or(OpError::Missing),
            _ => self
                .values
                .borrow()
                .get(&t.display()[5..])
                .cloned()
                .map(|value| Saved::RegValue { value })
                .ok_or(OpError::Missing),
        }
    }

    fn take(&self, t: &Target, _: &Saved, slot: &Path) -> Result<(), OpError> {
        match t {
            Target::Folder { path } => {
                if self.in_use.get() {
                    return Err(OpError::InUse(vec!["Reel Player".into()]));
                }
                let name = residue_core::paths::file_name(path);
                fs::rename(self.real(path), slot.join(name)).map_err(|e| OpError::Io(e.to_string()))
            }
            Target::RegKey { key, .. } => {
                if self.half_key.get() {
                    self.keys.borrow_mut().get_mut(key).unwrap().keys.clear();
                    panic!("power cut");
                }
                self.keys.borrow_mut().remove(key);
                Ok(())
            }
            _ => {
                self.values.borrow_mut().remove(&t.display()[5..]);
                Ok(())
            }
        }
    }

    fn put_back(
        &self,
        t: &Target,
        s: &Saved,
        slot: &Path,
        fill: bool,
    ) -> Result<Vec<String>, OpError> {
        if self.present(t)? && !fill {
            return Err(OpError::Exists);
        }
        match (t, s) {
            (Target::Folder { path }, Saved::Path { name }) => {
                fs::rename(slot.join(name), self.real(path))
                    .map_err(|e| OpError::Io(e.to_string()))?;
                if self.home.get().is_none() && self.makes.get() {
                    self.home.set(Some("made"));
                }
                Ok(vec!["made".into()])
            }
            (Target::RegKey { key, .. }, Saved::RegKey { key: k }) => {
                let mut k = k.clone();
                let half = self.half_back.take();
                match half {
                    Some(Half::Content) => k.keys.clear(),
                    Some(Half::Permissions) => k.sddl = Some("D:P(A;;KA;;;BA)".into()),
                    None => {}
                }
                self.keys.borrow_mut().insert(key.clone(), k);
                assert!(half.is_none(), "power cut");
                Ok(Vec::new())
            }
            (_, Saved::RegValue { value }) => {
                self.values
                    .borrow_mut()
                    .insert(t.display()[5..].into(), value.clone());
                Ok(Vec::new())
            }
            _ => unreachable!(),
        }
    }

    fn present(&self, t: &Target) -> Result<bool, OpError> {
        Ok(match t {
            Target::Folder { path } => fs::symlink_metadata(self.real(path)).is_ok(),
            Target::RegKey { key, .. } => self.keys.borrow().contains_key(key),
            _ => self.values.borrow().contains_key(&t.display()[5..]),
        })
    }

    fn starts(&self, _: &Saved, _: Option<&Path>, _: bool) -> Vec<(String, Starts)> {
        let all = [("orbit", self.starts.get()), ("helper", self.other.get())];
        let named = all.map(|(p, s)| (format!(r"C:\{p}.exe"), s));
        let open = |(_, s): &(String, Starts)| *s != Starts::Safely;
        named.into_iter().filter(open).collect()
    }

    fn others_decide(&self, _: &str) -> Starts {
        self.folder.get()
    }

    fn names(&self, _: &Saved, _: Option<&Path>, _: &str) -> Result<bool, OpError> {
        Ok(self.names.get())
    }

    fn others_take(&self, folder: &str) -> Starts {
        self.taken
            .get()
            .unwrap_or_else(|| self.others_decide(folder))
    }

    fn homes(&self, _: &Saved, _: Option<&Path>, _: bool) -> Result<Vec<(String, Home)>, OpError> {
        let home = self.home_of("")?;
        Ok(home.map(|h| ("orbit".into(), h)).into_iter().collect())
    }

    fn home_of(&self, _: &str) -> Result<Option<Home>, OpError> {
        Ok(self.home.get().map(|id| Home {
            path: r"c:\programdata\pixelforge".into(),
            id: id.into(),
        }))
    }

    fn links_in(&self, _: &Path, _: &str) -> Result<Vec<String>, OpError> {
        Ok(self.link.get().map(Into::into).into_iter().collect())
    }

    fn still_needed(&self, folder: &str) -> Result<(), OpError> {
        match self.needed.get() {
            true => Err(OpError::Refused(format!("{folder} is needed."))),
            false => Ok(()),
        }
    }

    fn open_kept(&self, path: &Path, _: bool) -> Result<fs::File, OpError> {
        if path.ends_with(self.closed.get()) {
            return Err(OpError::AccessDenied);
        }
        self.open_chosen(path)
    }

    fn open_chosen(&self, path: &Path) -> Result<fs::File, OpError> {
        let mut how = fs::OpenOptions::new();
        how.read(true);
        // Windows opens a folder only with this.
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::custom_flags(&mut how, 0x0200_0000);
        how.open(path).map_err(|e| OpError::Io(e.to_string()))
    }

    fn new_in(&self, _: &fs::File, path: &Path, is_file: bool) -> Result<fs::File, OpError> {
        let taken = |e: std::io::Error| match e.kind() {
            std::io::ErrorKind::AlreadyExists => OpError::Exists,
            _ => OpError::Io(e.to_string()),
        };
        match is_file {
            true => fs::File::create_new(path).map_err(taken),
            false => {
                fs::create_dir(path).map_err(taken)?;
                self.open_chosen(path)
            }
        }
    }

    fn delete_tree(&self, p: &Path) -> Result<(), OpError> {
        fs::remove_dir_all(p).map_err(|e| OpError::Io(e.to_string()))
    }

    fn flush(&self, t: &Target) -> Result<(), OpError> {
        if self.flush_fails.get() {
            return Err(OpError::Io("Not on disk.".into()));
        }
        // The record as it is on disk now, and the copy it stands for.
        let all = fs::read_dir(&self.root).unwrap().flatten();
        let one = all.map(|e| e.path()).filter(|p| p.is_dir()).find_map(|b| {
            let m = fs::read(b.join("manifest.json")).unwrap();
            let m: Manifest = serde_json::from_slice(&m).unwrap();
            let item = m.items.into_iter().find(|i| i.target == *t)?;
            Some((b, item))
        });
        let (batch, item) = one.unwrap();
        assert!(batch.join(format!("items/{}/saved.json", item.n)).exists());
        self.flushed.borrow_mut().push((t.clone(), item.state));
        Ok(())
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        if let Some(room) = self.room.get() {
            // The spare file is the only thing that ever gives space back here.
            let spare = self.root.join("spare").exists();
            let room = if spare { room } else { room + (1 << 20) };
            if bytes.len() > room {
                return Err(std::io::ErrorKind::StorageFull.into());
            }
        }
        fs::write(path, bytes)
    }

    fn replace(&self, new: &Path, old: &Path) -> std::io::Result<()> {
        if self.held_until.get().is_some_and(|t| Instant::now() < t) {
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
        fs::rename(new, old)
    }
}

/// Remembers fingerprints like the registry does on Windows. While the second one is true
/// they can't be read.
#[derive(Default)]
struct Seals(
    RefCell<BTreeMap<String, Vec<String>>>,
    Cell<bool>,
    RefCell<Vec<(String, String)>>,
);

impl Seal for Seals {
    fn prepare(&self, b: &str, now: Option<&str>, new: &str) -> Result<(), OpError> {
        let both = now.into_iter().chain([new]).map(String::from).collect();
        self.0.borrow_mut().insert(b.into(), both);
        Ok(())
    }
    fn settle(&self, b: &str, new: &str) -> Result<(), OpError> {
        self.0.borrow_mut().insert(b.into(), vec![new.into()]);
        Ok(())
    }
    fn accepts(&self, b: &str, d: &str) -> Result<bool, OpError> {
        if self.1.get() {
            return Err(OpError::AccessDenied);
        }
        let all = self.0.borrow();
        Ok(all.get(b).is_some_and(|v| v.iter().any(|x| x == d)))
    }
    fn forget(&self, b: &str) {
        self.0.borrow_mut().remove(b);
    }
    fn lose(&self, folder: &str, when: &str) -> Result<(), OpError> {
        self.2.borrow_mut().push((folder.into(), when.into()));
        Ok(())
    }
    fn lost(&self) -> Result<Vec<(String, String)>, OpError> {
        Ok(self.2.borrow().clone())
    }
    fn find(&self, folder: &str) {
        self.2.borrow_mut().retain(|(f, _)| f != folder);
    }
}

fn allow() -> AllowList {
    AllowList {
        shared: SharedPlaces {
            common_files: vec![r"C:\Program Files\Common Files".into()],
            temp: r"C:\Users\ann\AppData\Local\Temp".into(),
            profile: r"C:\Users\ann".into(),
            crash_reports: r"C:\Users\ann\AppData\Local\CrashDumps".into(),
        },
        reach: Default::default(),
        protected: ProtectedRoots {
            never_inside: vec![r"C:\Windows".into()],
            never_exact: vec![r"C:\Users\ann\AppData\Local".into()],
        },
        // As the engine has them.
        folder_parents: vec![
            r"C:\Program Files".into(),
            r"C:\Program Files (x86)".into(),
            r"C:\Users\ann\AppData\Local".into(),
            r"C:\Users\ann\AppData\Roaming".into(),
            r"C:\ProgramData".into(),
        ],
        known_nested: [r"C:\ProgramData\Harbor Lane\Notes*".to_string()].into(),
        caches: vec![r"C:\Users\ann\.kiln\cache".into()],
        menu_roots: vec![r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs".into()],
        shortcut_roots: vec![r"C:\Users\ann\Desktop".into()],
    }
}

fn picked() -> Vec<Picked> {
    let p = |target, class| Picked {
        contents: None,
        part_of: None,
        target,
        app: "Pixelforge".into(),
        class,
        size_bytes: Some(9),
    };
    vec![
        p(
            Target::RegValue {
                hive: Hive::CurrentUser,
                view: RegView::Native64,
                key: RUN.into(),
                name: "Tray".into(),
            },
            EvidenceClass::Proof,
        ),
        p(
            Target::RegKey {
                hive: Hive::CurrentUser,
                view: RegView::Native64,
                key: KEY.into(),
            },
            EvidenceClass::Strong,
        ),
        p(Target::Folder { path: APP.into() }, EvidenceClass::Weak),
    ]
}

macro_rules! store {
    ($t:expr, $ops:expr, $seal:expr, $guard:expr) => {
        Store {
            root: $t.0.join("quarantine"),
            scope: Scope::User,
            ops: $ops,
            seal: $seal,
            guard: $guard,
        }
    };
}

fn hooks() -> Hooks<'static> {
    Hooks::none()
}

#[test]
fn round_trip_leaves_the_machine_as_it_was() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let store = store!(t, &ops, &seals, &guard);
    let before = ops.state();
    let m = store.remove("g", &picked(), &hooks()).unwrap();
    assert!(m.items.iter().all(|i| i.state == State::Moved), "{m:?}");
    assert!(ops.keys.borrow().is_empty() && !ops.real(APP).exists());
    assert_eq!(store.list().unwrap(), vec![Listed::Batch(m.clone())]);
    assert_eq!(m.held_bytes(), 27);
    let slot = store.root.join(&m.batch).join("items").join("2");
    assert!(slot.join("key.reg").exists(), "a copy for Registry Editor");

    // One item first, then the rest.
    let (one, bad) = store.restore(&m.batch, Some(&[3]), &hooks()).unwrap();
    assert!(bad.is_empty());
    assert_eq!(one.held().count(), 2);
    assert!(ops.real(APP).join("save.dat").exists());
    let (_, bad) = store.restore(&m.batch, None, &hooks()).unwrap();
    assert!(bad.is_empty());
    assert_eq!(ops.state(), before);
    assert!(store.list().unwrap().is_empty(), "nothing left to undo");
    assert!(!store.root.join(&m.batch).exists());
}

#[test]
fn a_crash_at_any_point_is_told_apart_and_undone() {
    use Step::*;
    for (at, nth) in [BatchWritten, SavedWritten, RecordWritten, Taken, ItemDone]
        .into_iter()
        .flat_map(|s| (1..=3).map(move |n| (s, n)))
    {
        let t = Temp::new();
        let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
        let guard = |x: &Target| allow.check(x);
        let store = store!(t, &ops, &seals, &guard);
        let before = ops.state();
        let seen = Cell::new(0);
        let step = |s: Step| {
            if s == at {
                seen.set(seen.get() + 1);
                if seen.get() == nth {
                    panic!("power cut");
                }
            }
        };
        let crashed = catch_unwind(AssertUnwindSafe(|| {
            store.remove(
                "g",
                &picked(),
                &Hooks {
                    step: &step,
                    ..hooks()
                },
            )
        }))
        .is_err();
        if !crashed {
            continue; // BatchWritten happens once
        }
        let list = store.list().unwrap();
        let [Listed::Batch(m)] = list.as_slice() else {
            panic!("{at:?} {nth}: {list:?}");
        };
        let m = store.settle(&m.batch).unwrap();
        // What the record says must match the machine, item by item.
        for i in &m.items {
            let there = ops.present(&i.target).unwrap();
            assert_eq!(there, i.state == State::Skipped, "{at:?} {nth}: {i:?}");
        }
        if m.held().next().is_some() {
            let (_, bad) = store.restore(&m.batch, None, &hooks()).unwrap();
            assert!(bad.is_empty(), "{at:?} {nth}: {bad:?}");
        }
        assert_eq!(ops.state(), before, "{at:?} {nth}");
        assert!(store.list().unwrap().is_empty(), "{at:?} {nth}");
    }
}

/// An app can leave hundreds of small registry entries.
#[test]
fn many_small_items_share_a_record_and_lose_nothing() {
    use Step::*;
    let key = |n: usize| format!(r"Software\Classes\Pixelforge.{n}");
    let many: Vec<Picked> = (0..70)
        .map(|n| Picked {
            target: Target::RegKey {
                hive: Hive::CurrentUser,
                view: RegView::Native64,
                key: key(n),
            },
            ..picked().remove(1)
        })
        .collect();
    for (at, nth) in [
        (None, 0),
        (Some(SavedWritten), 40),
        (Some(RecordWritten), 33),
        (Some(Taken), 1),
        (Some(Taken), 50),
        (Some(ItemDone), 32),
        (Some(RestoreWritten), 20),
        (Some(PutBack), 60),
    ] {
        let t = Temp::new();
        let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
        let one = ops.keys.borrow()[KEY].clone();
        for n in 0..70 {
            ops.keys.borrow_mut().insert(key(n), one.clone());
        }
        let guard = |x: &Target| allow.check(x);
        let store = store!(t, &ops, &seals, &guard);
        let before = ops.state();
        let (seen, records) = (Cell::new(0), Cell::new(0));
        let step = |s: Step| {
            seen.set(seen.get() + u32::from(Some(s) == at));
            assert!(Some(s) != at || seen.get() != nth, "power cut");
        };
        let cut = Hooks {
            step: &step,
            progress: &|_| records.set(records.get() + 1),
            ..hooks()
        };
        let run = || {
            let m = store.remove("g", &many, &cut).unwrap();
            assert_eq!(m.held().count(), 70);
            store.restore(&m.batch, None, &cut).unwrap()
        };
        let whole = catch_unwind(AssertUnwindSafe(run)).is_ok();
        assert_eq!(whole, at.is_none(), "{at:?} {nth}");
        assert!(records.get() > 30 || !whole, "every item is told");
        if let [Listed::Batch(m)] = store.list().unwrap().as_slice() {
            let m = store.settle(&m.batch).unwrap();
            for i in &m.items {
                let there = ops.present(&i.target).unwrap();
                assert_eq!(there, !i.state.held(), "{at:?} {nth}: {i:?}");
            }
            let (_, bad) = store.restore(&m.batch, None, &hooks()).unwrap();
            assert!(bad.is_empty(), "{at:?} {nth}: {bad:?}");
        }
        assert_eq!(ops.state(), before, "{at:?} {nth}");
        assert!(store.list().unwrap().is_empty(), "{at:?} {nth}");
    }
}

#[test]
fn a_half_removed_key_is_completed() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let store = store!(t, &ops, &seals, &guard);
    let before = ops.state();
    ops.half_key.set(true);
    let only_key = &picked()[1..2];
    assert!(catch_unwind(AssertUnwindSafe(|| store.remove("g", only_key, &hooks()))).is_err());
    let list = store.list().unwrap();
    let [Listed::Batch(m)] = list.as_slice() else {
        panic!("{list:?}")
    };
    assert_eq!(
        store.settle(&m.batch).unwrap().items[0].state,
        State::Partial
    );
    let (_, bad) = store.restore(&m.batch, None, &hooks()).unwrap();
    assert!(bad.is_empty());
    assert_eq!(ops.state(), before);
}

/// Windows didn't say after the crash that some of the key was there.
#[test]
fn a_part_that_nobody_noticed_is_completed_too() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let store = store!(t, &ops, &seals, &guard);
    let before = ops.state();
    let mut part = key();
    part.keys.clear();
    let closed = KeySnapshot {
        sddl: Some("D:P(A;;KA;;;BA)".into()),
        ..key()
    };
    for there in [part, closed] {
        let m = store.remove("g", &picked()[1..2], &hooks()).unwrap();
        assert_eq!(m.items[0].state, State::Moved);
        ops.keys.borrow_mut().insert(KEY.into(), there);
        let (_, bad) = store.restore(&m.batch, None, &hooks()).unwrap();
        assert!(bad.is_empty(), "{bad:?}");
        assert_eq!(ops.state(), before);
    }
    // Another one with this name stays as it is.
    let m = store.remove("g", &picked()[1..2], &hooks()).unwrap();
    let mut other = key();
    other.values[0].data = vec![7];
    ops.keys.borrow_mut().insert(KEY.into(), other.clone());
    let (_, bad) = store.restore(&m.batch, None, &hooks()).unwrap();
    assert_eq!(bad.len(), 1);
    assert_eq!(ops.keys.borrow()[KEY], other);
}

#[test]
fn what_cannot_be_moved_stays_and_says_why() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let store = store!(t, &ops, &seals, &guard);
    ops.in_use.set(true);
    let before = ops.state();
    let m = store.remove("g", &picked()[2..], &hooks()).unwrap();
    assert_eq!(m.items[0].state, State::Skipped);
    assert_eq!(
        m.items[0].note.as_deref(),
        Some("In use by Reel Player. Close the app and try again.")
    );
    assert_eq!(ops.state(), before);
    assert!(store.list().unwrap().is_empty());

    // The last check can say no, and stop leaves the rest alone.
    let verify = |p: &Picked| match p.class {
        EvidenceClass::Proof => Err(OpError::Refused("Changed since the scan.".into())),
        _ => Ok(()),
    };
    let asked = Cell::new(0);
    let stop = || {
        asked.set(asked.get() + 1);
        (asked.get() > 2).then_some(Ended::Asked)
    };
    let m = store
        .remove(
            "g",
            &picked(),
            &Hooks {
                verify: &verify,
                stop: &stop,
                ..hooks()
            },
        )
        .unwrap();
    let states: Vec<State> = m.items.iter().map(|i| i.state).collect();
    assert_eq!(states, [State::Skipped, State::Moved, State::Skipped]);
    assert_eq!(m.items[0].note.as_deref(), Some("Changed since the scan."));
    assert_eq!(m.ended, Some(Ended::Asked));
}

/// Another app made a new folder where the old one was: the old files can be had next to
/// it, by name.
#[test]
fn files_that_cannot_go_back_can_be_copied() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let store = store!(t, &ops, &seals, &guard);
    let m = store.remove("g", &picked(), &hooks()).unwrap();
    fs::create_dir_all(ops.real(APP)).unwrap();
    let (_, bad) = store.restore(&m.batch, Some(&[3]), &hooks()).unwrap();
    assert_eq!(bad, vec![(3, OpError::Exists)]);
    let to = t.0.join("mine");
    fs::create_dir(&to).unwrap();
    let (files, left) = store
        .copy_out(&m.batch, Some(&[2, 3]), &to, &|f| f())
        .unwrap();
    assert!(files > 0 && left.is_empty());
    let name = residue_core::paths::file_name(APP);
    let copy = to.join(format!("Residue {}", m.batch)).join(name);
    assert!(copy.join("save.dat").exists());
    // It is a copy. What is in Quarantine stays there.
    fs::remove_dir(ops.real(APP)).unwrap();
    let (_, bad) = store.restore(&m.batch, None, &hooks()).unwrap();
    assert!(bad.is_empty());
    assert!(ops.real(APP).join("save.dat").exists() && copy.exists());
}

#[test]
fn restore_never_overwrites() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let store = store!(t, &ops, &seals, &guard);
    let m = store.remove("g", &picked()[2..], &hooks()).unwrap();
    fs::create_dir_all(ops.real(APP)).unwrap();
    fs::write(ops.real(APP).join("new.txt"), b"new").unwrap();
    let (after, bad) = store.restore(&m.batch, None, &hooks()).unwrap();
    assert_eq!(bad, vec![(1, OpError::Exists)]);
    assert_eq!(after.items[0].state, State::Moved);
    assert!(ops.real(APP).join("new.txt").exists());
    assert!(!ops.real(APP).join("save.dat").exists());
}

#[test]
fn an_empty_folder_is_back_when_a_folder_is_there_again() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let store = store!(t, &ops, &seals, &guard);
    fs::remove_dir_all(ops.real(APP)).unwrap();
    fs::create_dir_all(ops.real(APP)).unwrap();
    let m = store.remove("g", &picked()[2..], &hooks()).unwrap();
    // What was in it before came back first.
    fs::create_dir_all(ops.real(APP).join("Inner")).unwrap();
    let (after, bad) = store.restore(&m.batch, None, &hooks()).unwrap();
    assert_eq!(bad, vec![]);
    assert_eq!(after.items[0].state, State::Restored);
    assert!(ops.real(APP).join("Inner").exists());
}

#[test]
fn a_planted_or_edited_record_is_refused() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let store = store!(t, &ops, &seals, &guard);
    let m = store.remove("g", &picked(), &hooks()).unwrap();
    let dir = store.root.join(&m.batch);

    // An edited saved copy.
    let saved = dir.join("items").join("2").join("saved.json");
    let good = fs::read_to_string(&saved).unwrap();
    fs::write(&saved, good.replace("shell", "evil")).unwrap();
    let (_, bad) = store.restore(&m.batch, Some(&[2]), &hooks()).unwrap();
    assert_eq!(bad.len(), 1);
    fs::write(&saved, good).unwrap();

    // An edited record, and a whole folder put there by someone else.
    let path = dir.join("manifest.json");
    let good = fs::read(&path).unwrap();
    let text = String::from_utf8(good.clone()).unwrap();
    fs::write(&path, text.replace("Pixelforge\"", "Other\"")).unwrap();
    assert!(store.restore(&m.batch, None, &hooks()).is_err());
    assert!(matches!(
        store.list().unwrap().as_slice(),
        [Listed::Damaged { .. }]
    ));
    assert!(store.delete(&m.batch).is_err(), "never deleted by itself");
    fs::write(&path, good).unwrap();
    let planted = "20260101-000000-beef";
    fs::create_dir_all(store.root.join(planted)).unwrap();
    fs::write(
        store.root.join(planted).join("manifest.json"),
        fs::read_to_string(&path)
            .unwrap()
            .replace(&m.batch, planted),
    )
    .unwrap();
    assert!(store.restore(planted, None, &hooks()).is_err());
    assert!(store.restore("..", None, &hooks()).is_err());
}

#[test]
fn deleting_is_final_and_finishes_after_a_crash() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let store = store!(t, &ops, &seals, &guard);
    let m = store.remove("g", &picked(), &hooks()).unwrap();
    store.delete(&m.batch).unwrap();
    assert!(store.list().unwrap().is_empty());
    assert!(!store.root.join(&m.batch).exists());
    assert!(store.restore(&m.batch, None, &hooks()).is_err());
}

#[test]
fn a_restore_cut_at_any_point_can_be_finished() {
    use Step::*;
    let half = [(None, 0), (None, 2)];
    let steps = [RestoreWritten, PutBack, RestoreDone]
        .into_iter()
        .flat_map(|s| (1..=3).map(move |n| (Some(s), n)));
    for (at, nth) in steps.chain(half) {
        let t = Temp::new();
        let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
        let guard = |x: &Target| allow.check(x);
        let store = store!(t, &ops, &seals, &guard);
        let before = ops.state();
        let m = store.remove("g", &picked(), &hooks()).unwrap();
        ops.half_back.set(match (at, nth) {
            (None, 0) => Some(Half::Content),
            (None, _) => Some(Half::Permissions),
            _ => None,
        });
        let seen = Cell::new(0);
        let step = |s: Step| {
            seen.set(seen.get() + u32::from(Some(s) == at));
            assert!(Some(s) != at || seen.get() != nth, "power cut");
        };
        let cut = Hooks {
            step: &step,
            ..hooks()
        };
        let crashed = catch_unwind(AssertUnwindSafe(|| store.restore(&m.batch, None, &cut)));
        assert!(crashed.is_err(), "{at:?} {nth}");
        // The last two are registry entries, which share a record.
        if at == Some(RestoreDone) && nth > 1 {
            // Everything is back; only the folder is left over.
            assert!(store.list().unwrap().is_empty());
            for b in store.left_over() {
                store.tidy(&b);
            }
            assert!(!store.root.join(&m.batch).exists());
            assert_eq!(ops.state(), before);
            continue;
        }
        let list = store.list().unwrap();
        let [Listed::Batch(m)] = list.as_slice() else {
            panic!("{at:?} {nth}: {list:?}");
        };
        // Also when it ended between two items.
        assert!(m.interrupted(), "{at:?} {nth}: {m:?}");
        let m = store.settle(&m.batch).unwrap();
        for i in &m.items {
            // What isn't back counts as held, also when half of it is there.
            let there = ops.present(&i.target).unwrap();
            assert_eq!(there, i.state != State::Moved, "{at:?} {nth}: {i:?}");
        }
        let left = m.to_restore();
        assert_eq!(left.len(), m.held().count(), "{at:?} {nth}");
        if nth == 1 {
            // Told once: after "Dismiss" it is an ordinary removal again.
            let m = store.dismiss(&m.batch).unwrap();
            assert!(!m.interrupted() && m.held().count() == left.len());
        }
        let (_, bad) = store.restore(&m.batch, Some(&left), &hooks()).unwrap();
        assert!(bad.is_empty(), "{at:?} {nth}: {bad:?}");
        assert_eq!(ops.state(), before, "{at:?} {nth}");
        assert!(store.list().unwrap().is_empty(), "{at:?} {nth}");
    }
}

#[test]
fn a_half_restored_key_never_overwrites_something_else() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let store = store!(t, &ops, &seals, &guard);
    let m = store.remove("g", &picked()[1..2], &hooks()).unwrap();
    ops.half_back.set(Some(Half::Content));
    let cut = catch_unwind(AssertUnwindSafe(|| store.restore(&m.batch, None, &hooks())));
    assert!(cut.is_err());
    // An app was installed again in the meantime.
    ops.keys.borrow_mut().get_mut(KEY).unwrap().values[0].data = vec![7];
    let (after, bad) = store.restore(&m.batch, None, &hooks()).unwrap();
    assert_eq!(bad, vec![(1, OpError::Exists)]);
    assert_eq!(after.items[0].state, State::Moved);
    assert_eq!(ops.keys.borrow()[KEY].values[0].data, vec![7]);
}

#[test]
fn a_copy_goes_only_when_the_item_is_on_disk() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let store = store!(t, &ops, &seals, &guard);
    let m = store.remove("g", &picked()[..2], &hooks()).unwrap();
    ops.flush_fails.set(true);
    let (after, bad) = store.restore(&m.batch, None, &hooks()).unwrap();
    assert_eq!(bad.len(), 2);
    assert_eq!(after.held().count(), 2, "{after:?}");
    ops.flush_fails.set(false);
    let (_, bad) = store.restore(&m.batch, None, &hooks()).unwrap();
    assert!(bad.is_empty(), "{bad:?}");
    let flushed = ops.flushed.borrow();
    assert_eq!(flushed.len(), 2);
    assert!(flushed.iter().all(|(_, s)| *s == State::Restoring));
}

#[test]
fn a_full_drive_stops_a_removal_and_locks_nothing() {
    // Room for less and less: every write of the removal is the one that fails once.
    let mut stopped = 0;
    for room in (0..6000).step_by(150) {
        let t = Temp::new();
        let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
        let guard = |x: &Target| allow.check(x);
        let store = store!(t, &ops, &seals, &guard);
        let before = ops.state();
        // The spare file was made while there was room.
        let first = store.remove("g", &picked()[..1], &hooks()).unwrap();
        store.restore(&first.batch, None, &hooks()).unwrap();
        ops.room.set(Some(room));
        let m = match store.remove("g", &picked(), &hooks()) {
            Err(e) => {
                assert_eq!(e, OpError::Full);
                assert_eq!(ops.state(), before, "{room}");
                assert!(store.list().unwrap().is_empty(), "{room}");
                stopped += 1;
                continue;
            }
            Ok(m) => m,
        };
        for i in &m.items {
            let there = ops.present(&i.target).unwrap();
            assert_eq!(there, i.state == State::Skipped, "{room}: {i:?}");
        }
        if m.items.iter().any(|i| i.state == State::Skipped) {
            assert_eq!(m.ended, Some(Ended::Full), "{room}");
            stopped += 1;
        }
        // The drive is still full: everything can come back, or go.
        if m.held().next().is_some() {
            let (_, bad) = store.restore(&m.batch, None, &hooks()).unwrap();
            assert!(bad.is_empty(), "{room}: {bad:?}");
        }
        assert_eq!(ops.state(), before, "{room}");
        assert!(store.list().unwrap().is_empty(), "{room}");
    }
    assert!(stopped > 5, "{stopped}");
}

#[test]
fn quarantine_can_be_emptied_on_a_full_drive() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let store = store!(t, &ops, &seals, &guard);
    let m = store.remove("g", &picked(), &hooks()).unwrap();
    ops.room.set(Some(0));
    store.delete(&m.batch).unwrap();
    assert!(!store.root.join(&m.batch).exists());
    assert!(store.list().unwrap().is_empty());
}

#[test]
fn a_seal_accepts_the_record_that_is_on_disk() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let store = store!(t, &ops, &seals, &guard);
    let m = store.remove("g", &picked(), &hooks()).unwrap();
    // Two writes in a row that fail after the seal was told about them.
    fs::remove_file(store.root.join("spare")).unwrap();
    ops.held_until
        .set(Some(Instant::now() + Duration::from_secs(9)));
    for _ in 0..2 {
        assert!(store.delete(&m.batch).is_err());
    }
    ops.held_until.set(None);
    let (_, bad) = store.restore(&m.batch, None, &hooks()).unwrap();
    assert!(bad.is_empty());
}

#[test]
fn a_record_that_is_held_for_a_moment_or_for_long() {
    let run = |hold: u64| {
        let t = Temp::new();
        let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
        let guard = |x: &Target| allow.check(x);
        let store = store!(t, &ops, &seals, &guard);
        let before = ops.state();
        let taken = Cell::new(0);
        let step = |s: Step| {
            taken.set(taken.get() + u32::from(s == Step::Taken));
            if s == Step::Taken && taken.get() == 2 {
                ops.held_until
                    .set(Some(Instant::now() + Duration::from_millis(hold)));
            }
        };
        let m = store
            .remove(
                "g",
                &picked(),
                &Hooks {
                    step: &step,
                    ..hooks()
                },
            )
            .unwrap();
        // Whatever the record on disk says, the answer is what happened.
        for i in &m.items {
            let there = ops.present(&i.target).unwrap();
            assert_eq!(there, i.state == State::Skipped, "{hold}: {i:?}");
        }
        ops.held_until.set(None);
        let list = store.list().unwrap();
        let [Listed::Batch(kept)] = list.as_slice() else {
            panic!("{list:?}");
        };
        let (_, bad) = store.restore(&kept.batch, None, &hooks()).unwrap();
        assert!(bad.is_empty());
        assert_eq!(ops.state(), before);
        m
    };
    let m = run(300);
    assert!(m.ended.is_none() && m.held().count() == 3, "{m:?}");
    let m = run(9000);
    assert!(matches!(m.ended, Some(Ended::Failed(_))), "{m:?}");
    assert_eq!(m.held().count(), 2);
}

/// Changes the record on disk the way a power cut does: to an older one.
fn rewind(store: &Store, seals: &Seals, m: &Manifest) {
    let bytes = serde_json::to_vec_pretty(m).unwrap();
    fs::write(store.root.join(&m.batch).join("manifest.json"), &bytes).unwrap();
    seals.settle(&m.batch, &digest(&bytes)).unwrap();
}

#[test]
fn files_that_the_record_can_not_explain_are_kept() {
    for state in [State::Pending, State::Skipped] {
        let t = Temp::new();
        let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
        let guard = |x: &Target| allow.check(x);
        let store = store!(t, &ops, &seals, &guard);
        let before = ops.state();
        let mut m = store.remove("g", &picked()[2..], &hooks()).unwrap();
        let sha = m.items[0].saved_sha256.clone();
        m.items[0].state = state;
        if state == State::Pending {
            m.items[0].saved_sha256 = None;
        }
        rewind(&store, &seals, &m);
        for b in store.left_over() {
            store.tidy(&b);
        }
        let list = store.list().unwrap();
        assert!(matches!(list.as_slice(), [Listed::Batch(_)]), "{list:?}");
        let m = store.settle(&m.batch).unwrap();
        assert_eq!(m.items[0].state, State::Moved, "{state:?}");
        assert_eq!(m.items[0].saved_sha256, sha);
        let (_, bad) = store.restore(&m.batch, None, &hooks()).unwrap();
        assert!(bad.is_empty(), "{bad:?}");
        assert_eq!(ops.state(), before);
    }
    // The same for an entry that has no file of its own.
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let store = store!(t, &ops, &seals, &guard);
    let mut m = store.remove("g", &picked()[1..2], &hooks()).unwrap();
    m.items[0].state = State::Pending;
    m.items[0].saved_sha256 = None;
    rewind(&store, &seals, &m);
    assert_eq!(store.settle(&m.batch).unwrap().items[0].state, State::Moved);
}

#[test]
fn records_of_an_older_version_still_work_and_newer_ones_are_left_alone() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let store = store!(t, &ops, &seals, &guard);
    let before = ops.state();
    let mut m = store.remove("g", &picked(), &hooks()).unwrap();
    m.manifest_version = 3;
    rewind(&store, &seals, &m);
    let list = store.list().unwrap();
    assert!(
        matches!(
            list.as_slice(),
            [Listed::Damaged {
                fault: Fault::Newer,
                ..
            }]
        ),
        "{list:?}"
    );
    m.manifest_version = 1;
    rewind(&store, &seals, &m);
    let (_, bad) = store.restore(&m.batch, None, &hooks()).unwrap();
    assert!(bad.is_empty());
    assert_eq!(ops.state(), before);
}

#[test]
fn a_restore_can_stop_between_items_and_go_on_later() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let store = store!(t, &ops, &seals, &guard);
    let before = ops.state();
    let m = store.remove("g", &picked(), &hooks()).unwrap();
    let asked = Cell::new(0);
    let stop = || {
        asked.set(asked.get() + 1);
        (asked.get() > 1).then_some(Ended::Shutdown)
    };
    let hooks = Hooks {
        stop: &stop,
        ..hooks()
    };
    let (m, bad) = store.restore(&m.batch, Some(&[2, 3]), &hooks).unwrap();
    assert!(bad.is_empty());
    assert_eq!(m.ended, Some(Ended::Shutdown));
    // The first item wasn't asked for, so going on doesn't bring it back either.
    assert_eq!((m.held().count(), m.to_restore()), (2, vec![2]));
    assert_eq!(store.list().unwrap(), vec![Listed::Batch(m.clone())]);
    let left = m.to_restore();
    let (m, _) = store
        .restore(&m.batch, Some(&left), &Hooks::none())
        .unwrap();
    assert!(m.ended.is_none() && m.wanted.is_empty());
    let (_, bad) = store.restore(&m.batch, None, &Hooks::none()).unwrap();
    assert!(bad.is_empty());
    assert_eq!(ops.state(), before);
}

#[test]
fn only_listed_places_are_allowed() {
    let a = allow();
    let folder = |p: &str| a.check(&Target::Folder { path: p.into() });
    assert!(folder(APP).is_ok());
    assert!(folder(r"C:\ProgramData\Quillmark").is_ok());
    for p in [
        r"C:\Users\ann\AppData\Local",
        r"C:\Users\ann\AppData\Local\Pixelforge\sub",
        r"C:\Users\ann\AppData\Local\Microsoft",
        r"C:\Users\ann\AppData\Local\x\..\Microsoft",
        r"C:\Windows\System32",
        r"C:\Users\ann\Documents",
        r"\\server\share\x",
        r"C:\",
    ] {
        assert!(folder(p).is_err(), "{p}");
    }
    let key = |hive, k: &str| {
        a.check(&Target::RegKey {
            hive,
            view: RegView::Native64,
            key: k.into(),
        })
    };
    use Hive::*;
    assert!(key(CurrentUser, KEY).is_ok());
    assert!(key(
        LocalMachine,
        r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\Old"
    )
    .is_ok());
    // File types for everyone, components and menu entries too, but nothing around them.
    let id = "{5B0D8C52-6C1E-4E1B-9B5F-3C7A2F1E9D01}";
    for k in [
        "Pixelforge.Document".to_string(),
        format!(r"CLSID\{id}"),
        r"Directory\shell\Pixelforge".into(),
        r"*\shellex\ContextMenuHandlers\Pixelforge".into(),
    ] {
        assert!(
            key(LocalMachine, &format!(r"SOFTWARE\Classes\{k}")).is_ok(),
            "{k}"
        );
    }
    for k in [
        "exefile",
        "CLSID",
        "Directory",
        r"Directory\shell",
        "mailto",
        "DVD",
        r"CLSID\{0}",
    ] {
        assert!(
            key(LocalMachine, &format!(r"SOFTWARE\Classes\{k}")).is_err(),
            "{k}"
        );
    }
    for (h, k) in [
        (CurrentUser, r"Software\OldVendor"),
        (LocalMachine, r"SOFTWARE\Vendor\Product"),
        (CurrentUser, r"Software\Classes\CLSID"),
        (CurrentUser, r"Software\Classes\.txt"),
        (
            LocalMachine,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
        (LocalMachine, r"SYSTEM\CurrentControlSet\Services\x"),
    ] {
        assert!(key(h, k).is_err(), "{k}");
    }
    // Directly in the Start menu, but not Windows' own or anything deeper.
    let menu = r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs";
    assert!(folder(&format!(r"{menu}\Old Tools")).is_ok());
    for p in [
        menu.to_string(),
        format!(r"{menu}\Startup"),
        format!(r"{menu}\Old Tools\More"),
    ] {
        assert!(folder(&p).is_err(), "{p}");
    }
    // A link type many apps open: never moved, but it may come back.
    let mail = Target::RegKey {
        hive: CurrentUser,
        view: RegView::Native64,
        key: r"Software\Classes\mailto".into(),
    };
    for (reach, ok) in [
        (Reach::Scan, false),
        (Reach::App(vec![mail.clone()]), false),
        (Reach::Restore, true),
    ] {
        let a = AllowList { reach, ..allow() };
        assert_eq!(a.check(&mail).is_ok(), ok);
    }
    let lnk = |p: &str| a.check(&Target::Shortcut { path: p.into() });
    assert!(lnk(r"C:\Users\ann\Desktop\Old.lnk").is_ok());
    assert!(lnk(r"C:\Users\ann\Desktop\notes.txt").is_err());
    let task = |p: &str| a.check(&Target::Task { path: p.into() });
    assert!(task(r"\Contoso\Agent").is_ok());
    assert!(task(r"\Microsoft\Windows\Defrag\ScheduledDefrag").is_err());
}

#[test]
fn what_windows_keeps_about_an_app_goes_only_with_that_app() {
    let key = |key: &str| Target::RegKey {
        hive: Hive::LocalMachine,
        view: RegView::Native64,
        key: key.into(),
    };
    let ok = |reach: Reach, t: &Target| AllowList { reach, ..allow() }.check(t).is_ok();
    let dump = |name: &str| Target::File {
        path: format!(r"C:\Users\ann\AppData\Local\CrashDumps\{name}"),
    };
    for t in [
        key(r"SOFTWARE\Quillmark\Zephyrnote"),
        key(r"SOFTWARE\Microsoft\Tracing\zephyrnote_RASAPI32"),
        key(r"SOFTWARE\Microsoft\Windows\Windows Error Reporting\LocalDumps\zephyrnote.exe"),
        dump("zephyrnote.exe.4312.dmp"),
    ] {
        assert!(ok(Reach::App(vec![t.clone()]), &t), "{t:?}");
        assert!(ok(Reach::Restore, &t), "{t:?}");
        // Not on this record, or no record at all.
        assert!(!ok(Reach::App(vec![key(r"SOFTWARE\Orbit")]), &t), "{t:?}");
        assert!(!ok(Reach::Scan, &t), "{t:?}");
        let scan = AllowList {
            reach: Reach::Scan,
            ..allow()
        };
        let why = scan.check(&t).unwrap_err().to_string();
        assert!(
            why.starts_with("A scan can only show this."),
            "{t:?}: {why}"
        );
    }
    // A record can say anything. These are never one app's.
    for t in [
        key(r"SOFTWARE\Microsoft\Tracing"),
        key(r"SOFTWARE\Microsoft\Windows Defender"),
        key(r"SOFTWARE\Policies\Zephyrnote"),
        key(r"SYSTEM\CurrentControlSet\Services\Zephyrnote"),
        dump("zephyrnote.exe.dmp"),
        dump("notes.4312.dmp"),
        // Another person's.
        Target::File {
            path: r"C:\Users\bo\AppData\Local\CrashDumps\zephyrnote.exe.4312.dmp".into(),
        },
        Target::File {
            path: r"C:\Users\ann\Documents\zephyrnote.exe.4312.dmp".into(),
        },
    ] {
        assert!(!ok(Reach::App(vec![t.clone()]), &t), "{t:?}");
        assert!(!ok(Reach::Restore, &t), "{t:?}");
    }
}

#[test]
fn folders_among_those_of_other_apps_go_only_when_the_record_names_them() {
    let ok = |reach: Reach, p: &str| {
        let a = AllowList { reach, ..allow() };
        a.check(&Target::Folder { path: p.into() }).is_ok()
    };
    let named = |p: &str| Reach::App(vec![Target::Folder { path: p.into() }]);
    for p in [
        r"C:\Users\ann\AppData\Local\Microsoft\OneDrive",
        r"C:\ProgramData\Quillmark\Zephyrnote",
        r"C:\Program Files\Common Files\Zephyrnote",
        r"C:\Program Files\Common Files\Quillmark\Zephyrnote",
        r"C:\Users\ann\AppData\Local\Temp\Zephyrnote",
        r"C:\Users\ann\.zephyrnote",
        r"C:\Users\ann\AppData\Local\Tarnwick\plugins\Zephyrnote",
    ] {
        assert!(ok(named(p), p), "{p}");
        assert!(ok(Reach::Restore, p), "{p}");
        assert!(!ok(Reach::App(vec![]), p), "{p}");
        assert!(!ok(Reach::Scan, p), "{p}");
    }
    for p in [
        r"C:\Program Files\Common Files",
        r"C:\Program Files\Common Files\Microsoft Shared",
        r"C:\Program Files\Common Files\System\Ole DB",
        r"C:\Program Files\Common Files\Services",
        r"C:\Program Files\Common Files\System",
        r"C:\Program Files\WindowsApps\Zephyrnote",
        r"C:\Program Files\Windows Defender\Offline",
        r"C:\ProgramData\Microsoft\Crypto",
        r"C:\ProgramData\Microsoft\\Vault",
        r"C:\Users\ann\AppData\Roaming\Microsoft\Protect",
        r"C:\Program Files\Common Files\Quillmark\Zephyrnote\Deeper",
        r"C:\Users\ann\AppData\Local\Temp",
        r"C:\Users\ann\AppData\Local\Temp\Zephyrnote\Deeper",
        r"C:\Users\ann\Zephyrnote",
        r"C:\Users\ann\Documents\Work\Plans\Zephyrnote\Old",
        r"C:\Users\ann\AppData\Local\Microsoft\Windows\Zephyrnote",
        r"C:\ProgramData\Tarnwick\plugins\Zephyrnote",
        r"C:\Users\ann\.ssh",
        r"C:\Users\ann\.gnupg",
        r"C:\Users\ann\.zephyrnote\Deeper",
        r"C:\Users\bob\.zephyrnote",
    ] {
        assert!(!ok(named(p), p), "{p}");
        assert!(!ok(Reach::Restore, p), "{p}");
    }
}

#[test]
fn places_with_one_exact_shape() {
    let folder = |reach: Reach, p: &str| {
        let a = AllowList { reach, ..allow() };
        a.check(&Target::Folder { path: p.into() }).is_ok()
    };
    let scan = |p: &str| folder(Reach::Scan, p);
    // A known app inside a maker's folder, and nothing else in there.
    assert!(scan(r"C:\ProgramData\Harbor Lane\Notes 2"));
    assert!(!scan(r"C:\ProgramData\Harbor Lane\Mail"));
    assert!(!scan(r"C:\ProgramData\Harbor Lane\Notes\Data"));
    assert!(!scan(r"D:\ProgramData\Harbor Lane\Notes"));
    // The very folder of a developer cache.
    assert!(scan(r"C:\Users\ann\.kiln\cache"));
    assert!(!scan(r"C:\Users\ann\.kiln"));
    assert!(!scan(r"C:\Users\ann\.kiln\cache\a"));
    // One game's folder in a Steam library.
    assert!(scan(r"D:\Games\steamapps\common\Tidefall"));
    assert!(!scan(r"D:\Games\steamapps\common"));
    assert!(!scan(r"D:\Games\steamapps\common\Tidefall\mods"));
    assert!(!scan(r"D:\Games\steamapps\workshop"));
    assert!(!scan(r"D:\Games\common\Tidefall"));
    for p in [
        r"C:\ProgramData\Harbor Lane\Notes 2",
        r"C:\Users\ann\.kiln\cache",
        r"D:\Games\steamapps\common\Tidefall",
    ] {
        assert!(folder(Reach::Restore, p), "{p}");
        assert!(!folder(Reach::App(vec![]), p), "{p}");
    }
    let value = |hive, key: &str, name: &str| {
        let t = Target::RegValue {
            hive,
            view: RegView::Native64,
            key: key.into(),
            name: name.into(),
        };
        allow().check(&t).is_ok()
    };
    use residue_core::protect::FIREWALL_RULES;
    assert!(value(Hive::LocalMachine, FIREWALL_RULES, "{A1}"));
    assert!(!value(Hive::LocalMachine, FIREWALL_RULES, ""));
    assert!(!value(
        Hive::LocalMachine,
        r"SYSTEM\CurrentControlSet\Services\SharedAccess",
        "x"
    ));
    let sound = r"AppEvents\Schemes\Apps\Harbor\Ding\.Current";
    assert!(value(Hive::CurrentUser, sound, ""));
    assert!(!value(Hive::CurrentUser, sound, "x"));
}

#[test]
fn batch_names() {
    assert!(valid_batch("20261226-194205-7f3a"));
    for bad in [
        "..",
        "20261226-194205-7F3A",
        "20261226-194205-7f3a\\",
        "20261226_194205-7f3a",
        "",
    ] {
        assert!(!valid_batch(bad), "{bad}");
    }
}

/// A record that can't be read for a moment looks like a damaged one, and deleting that
/// deletes what could still come back.
#[test]
fn a_record_that_another_program_holds_is_not_a_damaged_one() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let store = store!(t, &ops, &seals, &guard);
    let before = ops.state();
    let m = store.remove("g", &picked(), &hooks()).unwrap();
    let record = store.root.join(&m.batch).join("manifest.json");
    let aside = t.0.join("aside.json");
    // A folder can't be read as a file, whoever asks.
    fs::rename(&record, &aside).unwrap();
    fs::create_dir(&record).unwrap();
    let list = store.list().unwrap();
    assert!(
        matches!(
            list.as_slice(),
            [Listed::Damaged {
                fault: Fault::Unread,
                ..
            }]
        ),
        "{list:?}"
    );
    assert!(store.discard(&m.batch).is_err());
    // By the time that someone presses Delete it is fine again.
    fs::remove_dir(&record).unwrap();
    fs::rename(&aside, &record).unwrap();
    assert!(store.discard(&m.batch).is_err());
    let (_, bad) = store.restore(&m.batch, None, &hooks()).unwrap();
    assert!(bad.is_empty());
    assert_eq!(ops.state(), before);

    let m = store.remove("g", &picked(), &hooks()).unwrap();
    fs::write(store.root.join(&m.batch).join("manifest.json"), "{}").unwrap();
    assert!(store.discard(&m.batch).is_ok());
    assert!(store.list().unwrap().is_empty());
}

/// A key can be as deep as anyone makes it. What Residue couldn't read again is not moved.
#[test]
fn what_could_not_come_back_is_not_taken() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let store = store!(t, &ops, &seals, &guard);
    let deep = (0..200).fold(key(), |below, n| KeySnapshot {
        name: format!("k{n}"),
        keys: vec![below],
        ..Default::default()
    });
    ops.keys.borrow_mut().insert(KEY.into(), deep);
    let before = ops.state();
    let m = store.remove("g", &picked()[1..2], &hooks()).unwrap();
    assert_eq!(m.items[0].state, State::Skipped);
    assert_eq!(ops.state(), before);
}

/// While an app's folder is in quarantine, anyone can take its name. A service or a task
/// that comes back then would start what they put there.
#[test]
fn what_starts_a_program_comes_back_only_when_that_is_still_the_one() {
    let restored = |then: Starts, now: Starts, scope: Scope| {
        let t = Temp::new();
        let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
        let guard = |x: &Target| allow.check(x);
        let mut store = store!(t, &ops, &seals, &guard);
        store.scope = scope;
        ops.starts.set(then);
        let m = store.remove("g", &picked()[..1], &hooks()).unwrap();
        ops.starts.set(now);
        let (after, bad) = store.restore(&m.batch, None, &hooks()).unwrap();
        assert_eq!(after.items[0].state == State::Restored, bad.is_empty());
        bad.is_empty()
    };
    use Starts::*;
    let everyone = |then, now| restored(then, now, Scope::Machine);
    assert!(everyone(Safely, Safely));
    assert!(!everyone(Safely, NothingYet));
    assert!(!everyone(Safely, SomethingOpen));
    // It was like that before, so it is not worse than it was.
    assert!(everyone(NothingYet, NothingYet));
    assert!(everyone(SomethingOpen, SomethingOpen));
    // The same for what only one person starts.
    assert!(!restored(Safely, SomethingOpen, Scope::User));
}

/// One program that was open to others before says nothing about the next one.
#[test]
fn each_program_of_an_item_counts() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let mut store = store!(t, &ops, &seals, &guard);
    store.scope = Scope::Machine;
    let before = ops.state();
    ops.other.set(Starts::NothingYet);
    let m = store.remove("g", &picked()[..1], &hooks()).unwrap();
    assert_eq!(m.items[0].open_programs, [r"c:\helper.exe"]);
    for now in [Starts::NothingYet, Starts::SomethingOpen, Starts::Unknown] {
        ops.starts.set(now);
        let (_, bad) = store.restore(&m.batch, None, &hooks()).unwrap();
        assert_eq!(bad.len(), 1, "{now:?}");
    }
    ops.starts.set(Starts::Safely);
    ops.other.set(Starts::SomethingOpen);
    let (_, bad) = store.restore(&m.batch, None, &hooks()).unwrap();
    assert!(bad.is_empty());
    assert_eq!(ops.state(), before);
}

/// A program can look for its folder in a way that no setting shows.
#[test]
fn what_starts_waits_for_the_folders_of_its_app() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let mut store = store!(t, &ops, &seals, &guard);
    store.scope = Scope::Machine;
    let before = ops.state();
    let m = store.remove("g", &picked(), &hooks()).unwrap();
    let of = |is: fn(&Target) -> bool| m.items.iter().find(|i| is(&i.target)).unwrap().n;
    let value = of(|t| matches!(t, Target::RegValue { .. }));
    for now in [Starts::NothingYet, Starts::SomethingOpen, Starts::Unknown] {
        ops.folder.set(now);
        let (_, bad) = store.restore(&m.batch, Some(&[value]), &hooks()).unwrap();
        assert_eq!(bad.len(), 1, "{now:?}");
    }
    // With the folder everything comes back.
    ops.folder.set(Starts::Safely);
    let (_, bad) = store.restore(&m.batch, None, &hooks()).unwrap();
    assert!(bad.is_empty(), "{bad:?}");
    assert_eq!(ops.state(), before);
    // Also when others could always change it, but not when they can only by now.
    for (then, now, back) in [
        (Starts::SomethingOpen, Starts::SomethingOpen, true),
        (Starts::Safely, Starts::SomethingOpen, false),
    ] {
        ops.folder.set(then);
        let m = store.remove("g", &picked(), &hooks()).unwrap();
        ops.folder.set(now);
        let (m, bad) = store.restore(&m.batch, None, &hooks()).unwrap();
        assert_eq!(bad.is_empty(), back, "{bad:?}");
        let held: Vec<u32> = m.held().map(|i| i.n).collect();
        assert_eq!(held.contains(&value), !back);
        ops.folder.set(Starts::Safely);
        if !back {
            assert!(store
                .restore(&m.batch, None, &hooks())
                .unwrap()
                .1
                .is_empty());
        }
    }
}

/// A person's own startup entry must not start what another account put into a folder whose
/// name was free.
#[test]
fn an_entry_of_the_person_waits_for_the_folder_for_everyone() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let store = store!(t, &ops, &seals, &guard);
    let m = store.remove("g", &picked()[..1], &hooks()).unwrap();
    ops.starts.set(Starts::SomethingOpen);
    let restore = || store.restore(&m.batch, None, &hooks()).unwrap().1.len();
    assert_eq!(restore(), 1);
    ops.starts.set(Starts::NothingYet);
    assert_eq!(restore(), 1);
    ops.starts.set(Starts::Safely);
    assert_eq!(restore(), 0);
    // What was open to others before is no worse than it was.
    ops.starts.set(Starts::SomethingOpen);
    let m = store.remove("g", &picked()[..1], &hooks()).unwrap();
    assert_eq!(store.restore(&m.batch, None, &hooks()).unwrap().1.len(), 0);
}

/// Someone else's folder with the same name isn't the empty one that was removed.
#[test]
fn an_empty_folder_is_not_back_because_someone_made_one() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let mut store = store!(t, &ops, &seals, &guard);
    store.scope = Scope::Machine;
    let folder = picked()
        .into_iter()
        .find(|p| matches!(p.target, Target::Folder { .. }));
    let folder = folder.unwrap();
    let Target::Folder { path } = &folder.target else {
        unreachable!()
    };
    let real = ops.real(path);
    fs::remove_dir_all(&real).unwrap();
    fs::create_dir_all(&real).unwrap();
    let m = store
        .remove("g", std::slice::from_ref(&folder), &hooks())
        .unwrap();
    fs::create_dir_all(&real).unwrap();
    fs::write(real.join("evil.dll"), b"x").unwrap();
    ops.folder.set(Starts::SomethingOpen);
    let (_, bad) = store.restore(&m.batch, None, &hooks()).unwrap();
    assert_eq!(bad.len(), 1);
    fs::remove_dir_all(&real).unwrap();
    ops.folder.set(Starts::Safely);
    let (_, bad) = store.restore(&m.batch, None, &hooks()).unwrap();
    assert!(bad.is_empty(), "{bad:?}");
}

/// A seal that can't be read for a moment says nothing about the record.
#[test]
fn a_seal_that_cannot_be_read_loses_nothing() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let store = store!(t, &ops, &seals, &guard);
    let before = ops.state();
    let m = store.remove("g", &picked(), &hooks()).unwrap();
    seals.1.set(true);
    let all = store.list().unwrap();
    assert!(
        matches!(
            &all[..],
            [Listed::Damaged {
                fault: Fault::Unread,
                ..
            }]
        ),
        "{all:?}"
    );
    assert!(store.discard(&m.batch).is_err());
    seals.1.set(false);
    store.restore(&m.batch, None, &hooks()).unwrap();
    assert_eq!(ops.state(), before);
}

/// Another program can keep a folder closed for a moment. An item that is taken away then
/// could come back without the check above.
#[test]
fn what_cannot_be_told_now_stays_where_it_is() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let mut store = store!(t, &ops, &seals, &guard);
    store.scope = Scope::Machine;
    let before = ops.state();
    ops.starts.set(Starts::Unknown);
    let m = store.remove("g", &picked()[..1], &hooks()).unwrap();
    assert_eq!(m.items[0].state, State::Skipped);
    assert_eq!(ops.state(), before);
    for then in [Starts::Safely, Starts::NothingYet] {
        ops.starts.set(then);
        let m = store.remove("g", &picked()[..1], &hooks()).unwrap();
        ops.starts.set(Starts::Unknown);
        let (_, bad) = store.restore(&m.batch, None, &hooks()).unwrap();
        // What was open to others before may come back as it was.
        assert_eq!(bad.is_empty(), then == Starts::NothingYet);
        ops.starts.set(Starts::Safely);
        let _ = store.restore(&m.batch, None, &hooks());
        assert_eq!(ops.state(), before);
    }
}

/// Once a folder is gone, anyone can take its name, and what still starts a program in it
/// would start theirs.
#[test]
fn a_folder_that_something_else_needs_stays() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let mut store = store!(t, &ops, &seals, &guard);
    ops.needed.set(true);
    let whole = |m: &Manifest| m.items.iter().filter(|i| i.state == State::Moved).count();
    store.scope = Scope::Machine;
    let m = store.remove("g", &picked(), &hooks()).unwrap();
    assert_eq!((whole(&m), m.items[2].state), (2, State::Skipped));
    assert!(ops.real(APP).join("save.dat").exists());
    // What is the person's own only starts what is theirs.
    store.scope = Scope::User;
    assert_eq!(
        whole(&store.remove("g", &picked()[2..], &hooks()).unwrap()),
        1
    );
}

/// Whoever empties the quarantine or removes Residue has to know that it wasn't looked at.
#[test]
fn a_quarantine_that_cannot_be_looked_at_is_not_an_empty_one() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let store = store!(t, &ops, &seals, &guard);
    assert_eq!(store.list(), Ok(vec![]), "there is none yet");
    fs::write(&store.root, b"in the way").unwrap();
    assert!(store.list().is_err());
    assert!(store.left_over().is_empty());
}

#[test]
fn a_copy_tells_what_it_could_not_read() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let store = store!(t, &ops, &seals, &guard);
    let m = store.remove("g", &picked()[2..], &hooks()).unwrap();
    let to = t.0.join("mine");
    fs::create_dir(&to).unwrap();
    let copied = |closed, items| {
        ops.closed.set(closed);
        let (n, left) = store.copy_out(&m.batch, items, &to, &|f| f()).unwrap();
        (n, left.len())
    };
    assert_eq!(copied("save.dat", Some(&[1][..])), (1, 1));
    assert_eq!(copied("items", None), (0, 1));
    ops.closed.set("-");
    // Everything new is made with the rights that are meant for it.
    let no = |_: &mut dyn FnMut() -> std::io::Result<()>| {
        Err(std::io::ErrorKind::PermissionDenied.into())
    };
    let r = store.copy_out(&m.batch, None, &to, &no);
    assert_eq!(r, Err(OpError::AccessDenied));
}

/// After a power cut, something else can be where the item was. Its copy is all there is of
/// the old one then.
#[test]
fn something_new_in_its_place_is_not_the_item() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let store = store!(t, &ops, &seals, &guard);
    let settled = |new: bool| {
        let step = |s| assert!(s != Step::Taken, "power cut");
        let cut = Hooks {
            step: &step,
            ..hooks()
        };
        let old = ops.values.borrow().clone();
        let run = || store.remove("g", &picked()[..1], &cut);
        assert!(catch_unwind(AssertUnwindSafe(run)).is_err());
        assert!(ops.values.borrow().is_empty());
        *ops.values.borrow_mut() = old;
        if new {
            let mut all = ops.values.borrow_mut();
            all.values_mut().for_each(|v| v.data = vec![66, 0, 0, 0]);
        }
        let list = store.list().unwrap();
        let [Listed::Batch(m)] = list.as_slice() else {
            panic!("{list:?}")
        };
        store.settle(&m.batch).unwrap().items[0].state
    };
    assert_eq!(settled(false), State::Skipped);
    for b in store.left_over() {
        store.tidy(&b);
    }
    assert_eq!(settled(true), State::Moved);
}

/// Any program can write a record in the person's own store, with anything in it.
#[test]
fn what_could_never_be_moved_is_not_looked_for() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let store = store!(t, &ops, &seals, &guard);
    let step = |s| assert!(s != Step::Taken, "power cut");
    let cut = Hooks {
        step: &step,
        ..hooks()
    };
    let run = || store.remove("g", &picked()[..1], &cut);
    assert!(catch_unwind(AssertUnwindSafe(run)).is_err());
    let list = store.list().unwrap();
    let [Listed::Batch(m)] = list.as_slice() else {
        panic!("{list:?}")
    };
    let none = |_: &Target| Err(OpError::Refused("Not in there.".into()));
    let strict = store!(t, &ops, &seals, &none);
    assert_eq!(
        strict.settled(&m.batch).unwrap().items[0].state,
        m.items[0].state
    );
    assert_ne!(
        store.settled(&m.batch).unwrap().items[0].state,
        m.items[0].state
    );
}

#[test]
fn copies_of_names_that_differ_only_in_their_case() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let store = store!(t, &ops, &seals, &guard);
    let other = r"C:\ProgramData\PIXELFORGE";
    fs::create_dir_all(ops.real(other)).unwrap();
    fs::write(ops.real(other).join("other.dat"), b"o").unwrap();
    let mut both = picked()[2..].to_vec();
    both.push(Picked {
        target: Target::Folder { path: other.into() },
        ..both[0].clone()
    });
    let m = store.remove("g", &both, &hooks()).unwrap();
    assert_eq!(m.held().count(), 2);
    let to = t.0.join("mine");
    fs::create_dir(&to).unwrap();
    store.copy_out(&m.batch, None, &to, &|f| f()).unwrap();
    let out = fs::read_dir(to.join(format!("Residue {}", m.batch))).unwrap();
    let names: Vec<String> = out
        .map(|e| e.unwrap().file_name().to_string_lossy().to_lowercase())
        .collect();
    assert_eq!(names.len(), 2);
    assert_ne!(names[0], names[1]);
}

#[test]
fn names_that_show_as_something_else_are_not_allowed() {
    let allow = allow();
    let key = |key: &str| Target::RegKey {
        hive: Hive::CurrentUser,
        view: RegView::Native64,
        key: key.into(),
    };
    let value = |name: &str| Target::RegValue {
        hive: Hive::CurrentUser,
        view: RegView::Native64,
        key: RUN.into(),
        name: name.into(),
    };
    assert!(allow.check(&key(KEY)).is_ok() && allow.check(&value("Tray")).is_ok());
    for odd in ["\0", "\r\n[HKEY_LOCAL_MACHINE", "\u{1b}"] {
        assert!(allow.check(&key(&format!("{KEY}{odd}"))).is_err());
        assert!(allow.check(&value(&format!("Tray{odd}"))).is_err());
    }
}

/// Folder and service can go in two removals. While the folder is away, anyone can take its
/// name, however the service names it.
#[test]
fn what_starts_waits_for_a_folder_of_another_removal() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let mut store = store!(t, &ops, &seals, &guard);
    store.scope = Scope::Machine;
    let before = ops.state();
    let (folder, value): (Vec<_>, Vec<_>) = picked()
        .into_iter()
        .partition(|p| matches!(p.target, Target::Folder { .. }));
    let one = store.remove("a", &folder, &hooks()).unwrap();
    let two = store.remove("b", &value, &hooks()).unwrap();
    ops.folder.set(Starts::NothingYet);
    ops.names.set(true);
    let (_, bad) = store.restore(&two.batch, None, &hooks()).unwrap();
    assert_eq!(bad.len(), value.len(), "{bad:?}");
    let (_, bad) = store.restore(&one.batch, None, &hooks()).unwrap();
    assert!(bad.is_empty(), "{bad:?}");
    let (_, bad) = store.restore(&two.batch, None, &hooks()).unwrap();
    assert!(bad.is_empty(), "{bad:?}");
    assert_eq!(ops.state(), before);
}

/// An item of which the record says that it is still in its place, though it is in Quarantine,
/// and that can't come back now.
#[test]
fn what_the_record_lost_stays_when_everything_else_is_back() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let store = store!(t, &ops, &seals, &guard);
    let mut m = store.remove("g", &picked(), &hooks()).unwrap();
    m.items[2].state = State::Pending;
    m.items[2].saved_sha256 = None;
    rewind(&store, &seals, &m);
    let strict = |x: &Target| match x {
        Target::Folder { .. } => Err(OpError::Refused("no".into())),
        x => allow.check(x),
    };
    let careful = store!(t, &ops, &seals, &strict);
    let _ = careful.restore(&m.batch, None, &hooks()).unwrap();
    let slot = store.root.join(&m.batch).join("items").join("3");
    let kept = slot.join("Pixelforge").join("save.dat");
    assert!(kept.exists() || ops.real(APP).join("save.dat").exists());
}

/// Every account may read the records for everyone, and a program that has one open can keep
/// others from reading it.
#[test]
fn a_record_that_cannot_be_read_now_may_keep_the_folder() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let mut store = store!(t, &ops, &seals, &guard);
    store.scope = Scope::Machine;
    let (folder, value): (Vec<_>, Vec<_>) = picked()
        .into_iter()
        .partition(|p| matches!(p.target, Target::Folder { .. }));
    let one = store.remove("a", &folder, &hooks()).unwrap();
    let two = store.remove("b", &value, &hooks()).unwrap();
    // It is there, and can't be read.
    let record = store.root.join(&one.batch).join("manifest.json");
    let aside = record.with_extension("aside");
    fs::rename(&record, &aside).unwrap();
    fs::create_dir(&record).unwrap();
    assert!(store.free_names(None, "").is_err());
    let (_, bad) = store.restore(&two.batch, None, &hooks()).unwrap();
    assert_eq!(bad.len(), value.len(), "{bad:?}");
    fs::remove_dir(&record).unwrap();
    fs::rename(&aside, &record).unwrap();
    let (_, bad) = store.restore(&two.batch, None, &hooks()).unwrap();
    assert!(bad.is_empty(), "{bad:?}");
}

/// A command of a file type can name the folder in a way that only its text shows.
#[test]
fn a_key_waits_for_the_folder_that_it_names() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let mut store = store!(t, &ops, &seals, &guard);
    store.scope = Scope::Machine;
    let m = store.remove("a", &picked(), &hooks()).unwrap();
    ops.folder.set(Starts::SomethingOpen);
    ops.names.set(true);
    // Someone else took its name.
    fs::create_dir_all(ops.real(APP)).unwrap();
    fs::write(ops.real(APP).join("run.bat"), b"theirs").unwrap();
    let (_, bad) = store.restore(&m.batch, None, &hooks()).unwrap();
    assert_eq!(bad.len(), picked().len(), "{bad:?}");
    assert!(!ops.keys.borrow().contains_key(KEY));
}

/// The folder in ProgramData is in the Quarantine for everyone, and the entry that starts a
/// program in it in the person's own.
#[test]
fn what_the_person_starts_waits_for_a_folder_for_everyone() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let store = store!(t, &ops, &seals, &guard);
    let m = store.remove("g", &picked()[..1], &hooks()).unwrap();
    ops.names.set(true);
    let restore = |beside: Result<Vec<String>, OpError>| {
        let beside = || beside.clone();
        let done = store.restore_beside(&m.batch, None, &beside, &hooks());
        done.unwrap().1.len()
    };
    assert_eq!(restore(Ok(vec![r"C:\ProgramData\Orbit".into()])), 1);
    assert_eq!(restore(Err(OpError::AccessDenied)), 1);
    assert_eq!(restore(Ok(vec![])), 0);
}

/// Then nobody keeps it any more, and its name is as free as before.
#[test]
fn an_entry_waits_for_good_for_a_folder_that_was_deleted() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let mut store = store!(t, &ops, &seals, &guard);
    store.scope = Scope::Machine;
    let (folder, value): (Vec<_>, Vec<_>) = picked()
        .into_iter()
        .partition(|p| matches!(p.target, Target::Folder { .. }));
    let entry = store.remove("a", &value, &hooks()).unwrap();
    ops.taken.set(Some(Starts::NothingYet));
    ops.names.set(true);
    let kept = store.remove("b", &folder, &hooks()).unwrap();
    store.delete(&kept.batch).unwrap();
    let left = |store: &Store| {
        let (_, bad) = store.restore(&entry.batch, None, &hooks()).unwrap();
        bad.len()
    };
    assert_eq!(left(&store), value.len());
    // The person's own entries ask the same.
    assert!(!store.free_names(None, &entry.batch).unwrap().is_empty());
    // A later removal saw the PC without it, or with the folder of an app that is new.
    let later = "99991231-000000-0000";
    assert!(store.free_names(None, later).unwrap().is_empty());
    // Nobody but an administrator can take the name.
    ops.taken.set(Some(Starts::Safely));
    assert_eq!(left(&store), 0);
}

#[test]
fn a_folder_whose_deletion_failed_is_not_gone() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let mut store = store!(t, &ops, &seals, &guard);
    store.scope = Scope::Machine;
    let m = store.remove("a", &picked(), &hooks()).unwrap();
    ops.taken.set(Some(Starts::NothingYet));
    ops.held_until
        .set(Some(Instant::now() + Duration::from_secs(3)));
    assert!(store.delete(&m.batch).is_err());
    ops.held_until.set(None);
    assert!(store.free_names(None, "").is_ok_and(|all| all.len() == 1));
    assert!(seals.lost().unwrap().is_empty());
    assert_eq!(store.load(&m.batch).unwrap().held().count(), picked().len());
}

/// Something that stayed can start a program through a link in a folder that is in Quarantine.
#[test]
fn a_link_in_a_folder_waits_for_the_folder_it_leads_to() {
    const DATA: &str = r"C:\ProgramData\Pixelforge";
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let mut store = store!(t, &ops, &seals, &guard);
    store.scope = Scope::Machine;
    fs::create_dir_all(ops.real(DATA)).unwrap();
    let before = ops.state();
    let of = |path: &str| {
        let mut p = picked().remove(0);
        p.class = EvidenceClass::Proof;
        p.target = Target::Folder { path: path.into() };
        [p]
    };
    let one = store.remove("a", &of(APP), &hooks()).unwrap();
    let two = store.remove("b", &of(DATA), &hooks()).unwrap();
    assert!(one.held().count() == 1 && two.held().count() == 1);
    ops.folder.set(Starts::NothingYet);
    ops.link.set(Some(r"C:\ProgramData\Pixelforge\bin"));
    let (_, bad) = store.restore(&one.batch, None, &hooks()).unwrap();
    assert_eq!(bad.len(), 1);
    // A link to anywhere else is no reason.
    ops.link.set(Some(r"C:\ProgramData\Zephyr"));
    let (_, bad) = store.restore(&one.batch, None, &hooks()).unwrap();
    assert!(bad.is_empty(), "{bad:?}");
    ops.link.set(None);
    let (_, bad) = store.restore(&two.batch, None, &hooks()).unwrap();
    assert!(bad.is_empty(), "{bad:?}");
    assert_eq!(ops.state(), before);
}

/// Any program can move an administrator's folder to a free name and close it. Then nothing
/// tells it from the app's but that it is another one.
#[test]
fn a_closed_folder_in_its_place_is_not_the_apps() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let mut store = store!(t, &ops, &seals, &guard);
    store.scope = Scope::Machine;
    let before = ops.state();
    let count = picked().len();
    ops.home.set(Some("1"));
    let m = store.remove("g", &picked(), &hooks()).unwrap();
    assert_eq!(m.held().count(), count);
    // The folder's name is taken, and what has it looks like an administrator's.
    fs::create_dir(ops.real(APP)).unwrap();
    ops.taken.set(Some(Starts::NothingYet));
    ops.home.set(Some("2"));
    let (_, bad) = store.restore(&m.batch, None, &hooks()).unwrap();
    assert_eq!(bad.len(), count, "{bad:?}");
    // The same when the folder isn't in Quarantine any more, and for a person's own.
    ops.taken.set(None);
    let value = m.items.iter().find(|i| i.target.display().contains("Tray"));
    let value = [value.unwrap().n];
    let (_, bad) = store.restore(&m.batch, Some(&value), &hooks()).unwrap();
    assert_eq!(bad.len(), 1, "{bad:?}");
    fs::remove_dir(ops.real(APP)).unwrap();
    // What was there before is there again.
    ops.home.set(Some("1"));
    let (_, bad) = store.restore(&m.batch, None, &hooks()).unwrap();
    assert!(bad.is_empty(), "{bad:?}");
    assert_eq!(ops.state(), before);
}

/// Between the check and the act anyone can put a closed folder there.
#[test]
fn a_folder_that_arrives_during_a_restore_is_not_the_apps() {
    for is_empty in [true, false] {
        let t = Temp::new();
        let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
        let guard = |x: &Target| allow.check(x);
        let mut store = store!(t, &ops, &seals, &guard);
        store.scope = Scope::Machine;
        if is_empty {
            fs::remove_dir_all(ops.real(APP)).unwrap();
            fs::create_dir(ops.real(APP)).unwrap();
        }
        ops.home.set(Some("1"));
        let m = store.remove("g", &picked(), &hooks()).unwrap();
        ops.taken.set(Some(Starts::NothingYet));
        ops.home.set(None);
        let step = |s: Step| {
            if s == Step::RestoreWritten && ops.home.get().is_none() {
                ops.home.set(Some("theirs"));
                if is_empty {
                    fs::create_dir(ops.real(APP)).unwrap();
                }
            }
        };
        let during = Hooks {
            step: &step,
            ..Hooks::none()
        };
        let (m, bad) = store.restore(&m.batch, None, &during).unwrap();
        assert_eq!(bad.len(), picked().len() - 1, "{bad:?}");
        assert!(m.items.iter().flat_map(|i| &i.homes).all(|h| h.id == "1"));
        // Nobody was in between: all of it comes back, in a folder that was made again.
        let t = Temp::new();
        let ops = Fake::new(&t);
        let mut store = store!(t, &ops, &seals, &guard);
        store.scope = Scope::Machine;
        ops.home.set(Some("1"));
        let m = store.remove("g", &picked(), &hooks()).unwrap();
        ops.taken.set(Some(Starts::NothingYet));
        ops.home.set(None);
        ops.makes.set(true);
        let (_, bad) = store.restore(&m.batch, None, &hooks()).unwrap();
        assert!(bad.is_empty(), "{bad:?}");
    }
}

/// Another account can take the name of a shared folder that is away, and a link in one of the
/// person's own can lead there.
#[test]
fn a_link_waits_for_the_shared_folder_that_it_leads_to() {
    for scope in [Scope::Machine, Scope::User] {
        let t = Temp::new();
        let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
        let guard = |x: &Target| allow.check(x);
        let mut store = store!(t, &ops, &seals, &guard);
        store.scope = scope;
        let m = store.remove("g", &picked(), &hooks()).unwrap();
        ops.link.set(Some(r"C:\ProgramData\Orbit\bin"));
        let is_folder = |i: &&Item| matches!(i.target, Target::Folder { .. });
        let folder = [m.items.iter().find(is_folder).unwrap().n];
        let beside = || Ok(vec![r"C:\ProgramData\Orbit".to_string()]);
        let back = |beside: &dyn Fn() -> Result<Vec<String>, OpError>| {
            let r = store.restore_beside(&m.batch, Some(&folder), beside, &hooks());
            r.unwrap().1.len()
        };
        assert_eq!(back(&beside), 1, "{scope:?}");
        assert_eq!(back(&|| Ok(Vec::new())), 0, "{scope:?}");
    }
}

/// The record didn't get to disk, and then something else took the item away.
#[test]
fn what_went_after_a_crash_is_not_excused() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let mut store = store!(t, &ops, &seals, &guard);
    store.scope = Scope::Machine;
    let mut one = picked();
    one.retain(|p| p.target.display().contains("Tray"));
    let cut = |s: Step| assert!(s != Step::SavedWritten, "power cut");
    let h = Hooks {
        step: &cut,
        ..Hooks::none()
    };
    catch_unwind(AssertUnwindSafe(|| store.remove("g", &one, &h))).unwrap_err();
    ops.values.borrow_mut().clear();
    let Listed::Batch(m) = store.list().unwrap().remove(0) else {
        panic!("the record is lost");
    };
    ops.starts.set(Starts::NothingYet);
    let (_, bad) = store.restore(&m.batch, None, &hooks()).unwrap();
    assert_eq!(bad.len(), 1, "{bad:?}");
}
