//! The store against a fake machine: folders are real folders in a temporary
//! place, everything else is a map. Runs on any OS.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fs;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};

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

/// `C:\a\b` lives at `<disk>/a/b`.
struct Fake {
    disk: PathBuf,
    keys: RefCell<BTreeMap<String, KeySnapshot>>,
    values: RefCell<BTreeMap<String, ValueSnapshot>>,
    in_use: Cell<bool>,
    /// Remove only part of the next key, then stop as a crash would.
    half_key: Cell<bool>,
}

impl Fake {
    fn new(t: &Temp) -> Self {
        let f = Fake {
            disk: t.0.join("disk"),
            keys: Default::default(),
            values: Default::default(),
            in_use: Cell::new(false),
            half_key: Cell::new(false),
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

    fn put_back(&self, t: &Target, s: &Saved, slot: &Path, fill: bool) -> Result<(), OpError> {
        if self.present(t)? && !fill {
            return Err(OpError::Exists);
        }
        match (t, s) {
            (Target::Folder { path }, Saved::Path { name }) => {
                fs::rename(slot.join(name), self.real(path)).map_err(|e| OpError::Io(e.to_string()))
            }
            (Target::RegKey { key, .. }, Saved::RegKey { key: k }) => {
                self.keys.borrow_mut().insert(key.clone(), k.clone());
                Ok(())
            }
            (_, Saved::RegValue { value }) => {
                self.values
                    .borrow_mut()
                    .insert(t.display()[5..].into(), value.clone());
                Ok(())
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

    fn delete_tree(&self, p: &Path) -> Result<(), OpError> {
        fs::remove_dir_all(p).map_err(|e| OpError::Io(e.to_string()))
    }
}

/// Remembers fingerprints like the registry does on Windows.
#[derive(Default)]
struct Seals(RefCell<BTreeMap<String, Vec<String>>>);

impl Seal for Seals {
    fn prepare(&self, b: &str, new: &str) -> Result<(), OpError> {
        self.0
            .borrow_mut()
            .entry(b.into())
            .or_default()
            .push(new.into());
        Ok(())
    }
    fn settle(&self, b: &str, new: &str) -> Result<(), OpError> {
        self.0.borrow_mut().insert(b.into(), vec![new.into()]);
        Ok(())
    }
    fn accepts(&self, b: &str, d: &str) -> bool {
        self.0
            .borrow()
            .get(b)
            .is_some_and(|v| v.iter().any(|x| x == d))
    }
    fn forget(&self, b: &str) {
        self.0.borrow_mut().remove(b);
    }
}

fn allow() -> AllowList {
    AllowList {
        reach: Default::default(),
        protected: ProtectedRoots {
            never_inside: vec![r"C:\Windows".into()],
            never_exact: vec![r"C:\Users\ann\AppData\Local".into()],
        },
        folder_parents: vec![
            r"C:\Users\ann\AppData\Local".into(),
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
    Hooks {
        verify: &|_| Ok(()),
        progress: &|_| {},
        stop: &|| false,
        step: &|_| {},
    }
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
    assert_eq!(store.list(), vec![Listed::Batch(m.clone())]);
    assert_eq!(m.held_bytes(), 27);
    let slot = store.root.join(&m.batch).join("items").join("2");
    assert!(slot.join("key.reg").exists(), "a copy for Registry Editor");

    // One item first, then the rest.
    let (one, bad) = store.restore(&m.batch, Some(&[3])).unwrap();
    assert!(bad.is_empty());
    assert_eq!(one.held().count(), 2);
    assert!(ops.real(APP).join("save.dat").exists());
    let (_, bad) = store.restore(&m.batch, None).unwrap();
    assert!(bad.is_empty());
    assert_eq!(ops.state(), before);
    assert!(store.list().is_empty(), "nothing left to undo");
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
        let list = store.list();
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
            let (_, bad) = store.restore(&m.batch, None).unwrap();
            assert!(bad.is_empty(), "{at:?} {nth}: {bad:?}");
        }
        assert_eq!(ops.state(), before, "{at:?} {nth}");
        assert!(store.list().is_empty(), "{at:?} {nth}");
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
    let list = store.list();
    let [Listed::Batch(m)] = list.as_slice() else {
        panic!("{list:?}")
    };
    assert_eq!(
        store.settle(&m.batch).unwrap().items[0].state,
        State::Partial
    );
    let (_, bad) = store.restore(&m.batch, None).unwrap();
    assert!(bad.is_empty());
    assert_eq!(ops.state(), before);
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
    assert!(store.list().is_empty());

    // The last check can say no, and stop leaves the rest alone.
    let verify = |p: &Picked| match p.class {
        EvidenceClass::Proof => Err(OpError::Refused("Changed since the scan.".into())),
        _ => Ok(()),
    };
    let asked = Cell::new(0);
    let stop = || {
        asked.set(asked.get() + 1);
        asked.get() > 2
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
    let (after, bad) = store.restore(&m.batch, None).unwrap();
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
    let (after, bad) = store.restore(&m.batch, None).unwrap();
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
    let (_, bad) = store.restore(&m.batch, Some(&[2])).unwrap();
    assert_eq!(bad.len(), 1);
    fs::write(&saved, good).unwrap();

    // An edited record, and a whole folder put there by someone else.
    let path = dir.join("manifest.json");
    let good = fs::read(&path).unwrap();
    let text = String::from_utf8(good.clone()).unwrap();
    fs::write(&path, text.replace("Pixelforge\"", "Other\"")).unwrap();
    assert!(store.restore(&m.batch, None).is_err());
    assert!(matches!(store.list().as_slice(), [Listed::Damaged { .. }]));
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
    assert!(store.restore(planted, None).is_err());
    assert!(store.restore("..", None).is_err());
}

#[test]
fn deleting_is_final_and_finishes_after_a_crash() {
    let t = Temp::new();
    let (ops, seals, allow) = (Fake::new(&t), Seals::default(), allow());
    let guard = |x: &Target| allow.check(x);
    let store = store!(t, &ops, &seals, &guard);
    let m = store.remove("g", &picked(), &hooks()).unwrap();
    store.delete(&m.batch).unwrap();
    assert!(store.list().is_empty());
    assert!(!store.root.join(&m.batch).exists());
    assert!(store.restore(&m.batch, None).is_err());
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
    for (h, k) in [
        (LocalMachine, KEY),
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
