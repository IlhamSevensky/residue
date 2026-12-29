//! What is left of a person's files and settings when something goes wrong at the worst
//! moment: a power cut, a full drive, a restore that breaks off. Made-up items on small
//! virtual drives only. These tests change the machine, so they run only where
//! `RESIDUE_PLANT_TESTS=1` is set (CI).
#![cfg(windows)]

use std::cell::{Cell, RefCell};
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use residue_core::{EvidenceClass, Hive, RegView, Target};
use residue_quarantine::{
    Ended, Hooks, Listed, Manifest, NoSeal, OpError, Ops, Picked, Scope, Seal, State, Step, Store,
};
use residue_winops::machine::RegistrySeal;
use residue_winops::{life, WindowsOps};

const REMOVING: [Step; 5] = [
    Step::BatchWritten,
    Step::SavedWritten,
    Step::RecordWritten,
    Step::Taken,
    Step::ItemDone,
];
const RESTORING: [Step; 3] = [Step::RestoreWritten, Step::PutBack, Step::RestoreDone];

fn allowed() -> bool {
    std::env::var("RESIDUE_PLANT_TESTS").is_ok_and(|v| v == "1")
}

/// The folder for temporary files has a short name on some machines, which is refused.
fn local() -> PathBuf {
    PathBuf::from(std::env::var("LOCALAPPDATA").unwrap())
}

fn run(cmd: &str, args: &[&str]) -> String {
    let out = Command::new(cmd).args(args).output().unwrap();
    let (a, b) = (
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    format!("{a}{b}").trim().to_string()
}

fn ps(script: &str) -> String {
    run("pwsh", &["-NoProfile", "-Command", script])
}

/// A small NTFS drive in a file.
struct Disk {
    file: PathBuf,
    letter: char,
    number: u32,
}

impl Disk {
    fn new(name: &str, letter: char, mb: u32) -> Self {
        let file = std::env::temp_dir().join(format!("residue-{name}.vhd"));
        let _ = fs::remove_file(&file);
        let f = file.display();
        let script = file.with_extension("txt");
        let steps = format!(
            "create vdisk file=\"{f}\" maximum={mb} type=fixed\r\nselect vdisk file=\"{f}\"\r\n\
             attach vdisk\r\ncreate partition primary\r\nformat fs=ntfs quick label=residue\r\n\
             assign letter={letter}\r\n"
        );
        fs::write(&script, steps).unwrap();
        let said = run("diskpart", &["/s", script.to_str().unwrap()]);
        let number = ps(&format!("(Get-DiskImage -ImagePath '{f}').Number"));
        let number = number
            .parse()
            .unwrap_or_else(|_| panic!("{number}\n{said}"));
        Disk {
            file,
            letter,
            number,
        }
    }

    fn at(&self, p: &str) -> PathBuf {
        PathBuf::from(format!(r"{}:\{p}", self.letter))
    }

    /// Fills the drive until not even a byte fits.
    fn fill(&self) {
        let dir = self.at("fill");
        fs::create_dir_all(&dir).unwrap();
        let mut n = 0;
        for size in [1 << 20, 1 << 16, 4096, 1024, 1] {
            while n < 60_000 {
                n += 1;
                let p = dir.join(n.to_string());
                let full = fs::write(&p, vec![1u8; size]).is_err();
                if full {
                    let _ = fs::remove_file(&p);
                    break;
                }
            }
        }
        // The names that were freed again leave room in the drive's own table.
        for i in 0..200 {
            if fs::write(dir.join(format!("z{i}")), vec![1u8; 900]).is_err() {
                break;
            }
        }
    }

    fn make_room(&self) {
        let _ = fs::remove_dir_all(self.at("fill"));
    }

    fn flush(&self) {
        ps(&format!("Write-VolumeCache -DriveLetter {}", self.letter));
    }

    /// What would be on the drive if the power went out right now, as a new drive.
    fn cut(&self) -> PathBuf {
        use std::os::windows::fs::OpenOptionsExt;
        let mut image = fs::OpenOptions::new()
            .read(true)
            .share_mode(7)
            .open(&self.file)
            .unwrap();
        // The last sector of the file describes the drive; the others are the drive.
        let mut last = vec![0u8; 512];
        let size = image.seek(SeekFrom::End(-512)).unwrap();
        image.read_exact(&mut last).unwrap();
        let mut raw = fs::File::open(format!(r"\\.\PhysicalDrive{}", self.number)).unwrap();
        let mut all = vec![0u8; size as usize];
        let mut at = 0;
        while at < all.len() {
            let end = (at + (1 << 20)).min(all.len());
            match raw.read(&mut all[at..end]) {
                Ok(0) | Err(_) => break,
                Ok(n) => at += n,
            }
        }
        let out = self.file.with_extension("cut.vhd");
        let _ = fs::remove_file(&out);
        let mut f = fs::File::create(&out).unwrap();
        f.write_all(&all).unwrap();
        f.write_all(&last).unwrap();
        out
    }
}

impl Drop for Disk {
    fn drop(&mut self) {
        let f = self.file.display();
        ps(&format!("Dismount-DiskImage -ImagePath '{f}'"));
        let _ = fs::remove_file(&self.file);
    }
}

/// Starts the drive of a cut as `T:` and runs `f` on it.
fn after_the_cut<T>(image: &Path, f: impl FnOnce(&Path) -> T) -> T {
    let p = image.display();
    let said = ps(&format!(
        "Mount-DiskImage -ImagePath '{p}' | Out-Null; Start-Sleep 1; \
         $n = (Get-DiskImage -ImagePath '{p}').Number; Set-Disk -Number $n -IsOffline $false; \
         Set-Disk -Number $n -IsReadOnly $false; \
         Get-Partition -DiskNumber $n | Set-Partition -NewDriveLetter T; Start-Sleep 1"
    ));
    let root = Path::new(r"T:\");
    assert!(root.exists(), "{said}");
    let r = f(root);
    ps(&format!("Dismount-DiskImage -ImagePath '{p}'"));
    let _ = fs::remove_file(image);
    r
}

fn pick(target: Target) -> Picked {
    Picked {
        contents: None,
        part_of: None,
        target,
        // Long enough for a record that doesn't fit next to its name on the drive.
        app: "Harbor Sketch ".repeat(300),
        class: EvidenceClass::Proof,
        size_bytes: Some(1),
    }
}

const DRAWING: &str = r"data\drawing.txt";

fn folder(p: &Path) -> Picked {
    fs::create_dir_all(p.join("data")).unwrap();
    fs::write(p.join(DRAWING), b"my drawing").unwrap();
    pick(Target::Folder {
        path: p.to_str().unwrap().into(),
    })
}

fn is_whole(p: &Path) -> bool {
    fs::read(p.join(DRAWING)).is_ok_and(|b| b == b"my drawing")
}

fn at<'a>(step: &'a dyn Fn(Step)) -> Hooks<'a> {
    Hooks {
        step,
        ..Hooks::none()
    }
}

fn store<'a>(root: PathBuf, seal: &'a dyn Seal) -> Store<'a> {
    Store {
        root,
        scope: Scope::User,
        ops: &WindowsOps,
        seal,
        guard: &|_| Ok(()),
    }
}

fn records(s: &Store) -> Vec<Manifest> {
    s.list()
        .unwrap()
        .into_iter()
        .map(|l| match l {
            Listed::Batch(m) => m,
            Listed::Damaged { why, .. } => panic!("the record can't be used: {why}"),
        })
        .collect()
}

/// Whether a file with this name and content lies somewhere under `dir`.
fn is_kept(dir: &Path, name: &str, says: &str) -> bool {
    fs::read_dir(dir).is_ok_and(|d| {
        d.flatten().any(|e| {
            let p = e.path();
            if p.is_dir() {
                return is_kept(&p, name, says);
            }
            let same = p.file_name().is_some_and(|n| n == name);
            same && fs::read_to_string(&p).is_ok_and(|t| t.contains(says))
        })
    })
}

/// At every step of a removal and of a restore, what is on the drive right then holds
/// each item: at its place, or in Quarantine with a record that says so.
#[test]
fn the_power_can_go_out_at_any_moment() {
    if !allowed() {
        return;
    }
    let d = Disk::new("power", 'Q', 32);
    let hive = d.at("settings.dat");
    let hive = hive.to_str().unwrap();
    run("reg", &["load", r"HKLM\ResiduePower", hive]);
    let steps = REMOVING.iter().chain(&RESTORING).map(|s| Some(*s));
    for (n, step) in steps.chain([None]).enumerate() {
        for settings in [true, false] {
            // Two registry entries, because those share a record.
            let names = match settings {
                true => vec![format!("Harbor{n}Key"), format!("Harbor{n}Other")],
                false => vec![format!("Harbor{n}")],
            };
            let picked: Vec<Picked> = names
                .iter()
                .map(|name| {
                    if !settings {
                        return folder(&d.at(name));
                    }
                    let key = format!(r"HKLM\ResiduePower\{name}");
                    run("reg", &["add", &key, "/v", "Theme", "/d", "dark", "/f"]);
                    pick(Target::RegKey {
                        hive: Hive::LocalMachine,
                        view: RegView::Native64,
                        key: format!(r"ResiduePower\{name}"),
                    })
                })
                .collect();
            WindowsOps
                .flush(&Target::RegKey {
                    hive: Hive::LocalMachine,
                    view: RegView::Native64,
                    key: "ResiduePower".into(),
                })
                .unwrap();
            d.flush();

            let image = RefCell::new(None);
            let hook = |s: Step| {
                if Some(s) == step {
                    *image.borrow_mut() = Some(d.cut());
                }
            };
            let store = store(d.at("quarantine"), &NoSeal);
            let m = store.remove("g", &picked, &at(&hook)).unwrap();
            assert!(m.items.iter().all(|i| i.state == State::Moved), "{m:?}");
            let (_, problems) = store.restore(&m.batch, None, &at(&hook)).unwrap();
            assert!(problems.is_empty(), "{problems:?}");
            let image = image.into_inner().unwrap_or_else(|| d.cut());

            let found = after_the_cut(&image, |root| {
                let file = root.join("settings.dat");
                let load = ["load", r"HKLM\ResidueSeen", file.to_str().unwrap()];
                if settings {
                    println!("{}", run("reg", &load));
                }
                let store = self::store(root.join("quarantine"), &NoSeal);
                let records = records(&store);
                let look = |(i, name): (usize, &String)| {
                    let key = format!(r"HKLM\ResidueSeen\{name}");
                    let there = match settings {
                        true => run("reg", &["query", &key]).contains("dark"),
                        false => is_whole(&root.join(name)),
                    };
                    let kept = records.iter().any(|m| {
                        let slot = store.root.join(&m.batch).join("items");
                        let slot = slot.join((i + 1).to_string());
                        m.items[i].state != State::Restored
                            && match settings {
                                true => is_kept(&slot, "saved.json", "Theme"),
                                false => is_kept(&slot, "drawing.txt", "my drawing"),
                            }
                    });
                    (there, kept)
                };
                let found: Vec<(bool, bool)> = names.iter().enumerate().map(look).collect();
                if settings {
                    run("reg", &["unload", r"HKLM\ResidueSeen"]);
                }
                found
            });
            for (name, (there, kept)) in names.iter().zip(found) {
                println!("{name}, cut at {step:?}: at its place {there}, in Quarantine {kept}");
                assert!(there || kept, "{name} is lost after a cut at {step:?}");
                if matches!(step, Some(Step::RestoreDone) | None) {
                    assert!(there, "{name} was restored, and the power cut took it away");
                }
            }
        }
    }
    println!("{}", run("reg", &["unload", r"HKLM\ResiduePower"]));
}

/// The drive can fill up at any step. Nothing is lost, and once there is room again
/// everything can go back.
#[test]
fn a_drive_that_fills_up_loses_nothing() {
    if !allowed() {
        return;
    }
    let d = Disk::new("full", 'R', 40);
    let seal = RegistrySeal {
        key: format!(r"SOFTWARE\ResidueTest-{}\Seals", std::process::id()),
    };
    for seal in [&NoSeal as &dyn Seal, &seal] {
        for step in REMOVING.iter().chain(&RESTORING) {
            let place = d.at(&format!("Harbor {step:?}"));
            let picked = folder(&place);
            let store = store(d.at("quarantine"), seal);
            let hook = |s: Step| {
                if s == *step {
                    d.fill();
                }
            };
            let removed = store.remove("g", &[picked], &at(&hook));
            println!(
                "full at {step:?}: {:?}",
                removed
                    .as_ref()
                    .map(|m| (m.items[0].state, m.ended.clone()))
            );
            if RESTORING.contains(step) {
                let restored = store.restore(&removed.unwrap().batch, None, &at(&hook));
                println!("  restore: {:?}", restored.map(|(m, p)| (m.ended, p)));
            }
            // What the records say while the drive is still full is true.
            for m in records(&store) {
                let m = store.settled(&m.batch).unwrap();
                assert_ne!(m.items[0].state.held(), is_whole(&place), "{m:?}");
            }
            d.make_room();
            for m in records(&store) {
                let (_, problems) = store.restore(&m.batch, None, &Hooks::none()).unwrap();
                assert!(problems.is_empty(), "{problems:?}");
            }
            assert!(is_whole(&place), "lost when full at {step:?}");
            for b in store.left_over() {
                store.tidy(&b);
            }
            assert!(records(&store).is_empty());
        }

        // From the start: it says why, and changes nothing.
        let place = d.at("Harbor full");
        let picked = folder(&place);
        d.fill();
        let store = store(d.at("quarantine"), seal);
        match store.remove("g", &[picked], &Hooks::none()) {
            // The spare file was enough for this one.
            Ok(m) => assert_eq!(m.ended, Some(Ended::Full), "{m:?}"),
            Err(e) => assert_eq!(e, OpError::Full),
        }
        d.make_room();
        for m in records(&store) {
            store.restore(&m.batch, None, &Hooks::none()).unwrap();
        }
        assert!(is_whole(&place));

        // Emptying Quarantine is how people make room, so it works on a full drive.
        let place = d.at("Harbor big");
        let picked = folder(&place);
        fs::write(place.join("big.bin"), vec![1u8; 4 << 20]).unwrap();
        let m = store.remove("g", &[picked], &Hooks::none()).unwrap();
        d.fill();
        store.delete(&m.batch).unwrap();
        assert!(!store.root.join(&m.batch).exists());
        assert!(records(&store).is_empty());
        d.make_room();
        fs::remove_dir_all(&store.root).unwrap();
    }
    let key = format!(r"HKLM\SOFTWARE\ResidueTest-{}", std::process::id());
    run("reg", &["delete", &key, "/f"]);
}

/// A restore that ends at any step goes on where it was, with Windows' own settings
/// and folders.
#[test]
fn a_restore_that_was_cut_off_goes_on() {
    if !allowed() {
        return;
    }
    let base = local().join(format!("ResidueCut-{}", std::process::id()));
    let path = format!(r"Software\ResidueTestCut-{}", std::process::id());
    let full = format!(r"HKCU\{path}");
    for step in RESTORING {
        let (app, tools) = (format!(r"{full}\Harbor"), format!(r"{full}\Harbor\Tools"));
        run("reg", &["add", &app, "/v", "Theme", "/d", "dark", "/f"]);
        run("reg", &["add", &tools, "/v", "Pen", "/d", "3", "/f"]);
        run("reg", &["add", &full, "/v", "Tray", "/d", "tray", "/f"]);
        let before = run("reg", &["query", &full, "/s"]);
        let place = base.join("Harbor");
        let view = RegView::Native64;
        let picked = [
            folder(&place),
            pick(Target::RegKey {
                hive: Hive::CurrentUser,
                view,
                key: format!(r"{path}\Harbor"),
            }),
            pick(Target::RegValue {
                hive: Hive::CurrentUser,
                view,
                key: path.clone(),
                name: "Tray".into(),
            }),
        ];
        let store = store(base.join("quarantine"), &NoSeal);
        let m = store.remove("g", &picked, &Hooks::none()).unwrap();
        assert!(m.items.iter().all(|i| i.state == State::Moved), "{m:?}");
        for at_item in 1..=3 {
            let count = Cell::new(0);
            let hook = |s: Step| {
                if s == step {
                    count.set(count.get() + 1);
                    assert!(count.get() < at_item, "cut here");
                }
            };
            let cut = catch_unwind(AssertUnwindSafe(|| {
                store.restore(&m.batch, None, &at(&hook))
            }));
            println!("{step:?} {at_item}: cut {}", cut.is_err());
            if cut.is_ok() {
                break;
            }
            assert!(records(&store).iter().all(Manifest::interrupted));
        }
        for m in records(&store) {
            let (_, problems) = store.restore(&m.batch, None, &Hooks::none()).unwrap();
            assert!(problems.is_empty(), "{step:?}: {problems:?}");
        }
        assert!(is_whole(&place), "{step:?}");
        assert_eq!(run("reg", &["query", &full, "/s"]), before, "{step:?}");
        run("reg", &["delete", &full, "/f"]);
        fs::remove_dir_all(&base).unwrap();
    }
}

/// Antivirus and backup programs open files for a moment. Residue waits for that, and
/// says what is true when it takes too long.
#[test]
fn another_program_may_hold_the_record() {
    if !allowed() {
        return;
    }
    use std::os::windows::fs::OpenOptionsExt;
    let base = local().join(format!("ResidueHeld-{}", std::process::id()));
    for ms in [300, 5000] {
        let place = base.join("Harbor Held");
        let picked = folder(&place);
        let store = store(base.join("quarantine"), &NoSeal);
        let hook = |s: Step| {
            if s == Step::Taken {
                let mut dirs = fs::read_dir(&store.root).unwrap().flatten();
                let batch = dirs.find(|e| e.path().is_dir()).unwrap().path();
                let f = fs::OpenOptions::new()
                    .read(true)
                    .share_mode(1)
                    .open(batch.join("manifest.json"))
                    .unwrap();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(ms));
                    drop(f);
                });
            }
        };
        let start = Instant::now();
        let m = store.remove("g", &[picked], &at(&hook)).unwrap();
        println!(
            "held for {ms} ms: {:?} {:?} after {:?}",
            m.items[0].state,
            m.ended,
            start.elapsed()
        );
        assert!(m.items[0].state.held(), "{m:?}");
        assert!(!place.exists());
        assert_eq!(m.ended.is_some(), ms > 2000, "{m:?}");
        std::thread::sleep(Duration::from_millis(ms));
        let (_, problems) = store.restore(&m.batch, None, &Hooks::none()).unwrap();
        assert!(problems.is_empty(), "{problems:?}");
        assert!(is_whole(&place));
    }
    fs::remove_dir_all(&base).unwrap();
}

/// Getting settings to disk costs time, once for each item.
/// A folder can be a link to a drive that comes and goes. Another drive with the same letter
/// says nothing about what is on the first one.
#[test]
fn what_is_behind_a_link_to_such_a_drive_is_not_gone() {
    use residue_core::system::{PathState, SystemView};
    if !allowed() {
        return;
    }
    let disk = Disk::new("link", 'Y', 16);
    fs::create_dir_all(disk.at(r"Games\Orbit")).unwrap();
    let base = local().join(format!("residue-link-{}", std::process::id()));
    fs::create_dir_all(&base).unwrap();
    let link = base.join("Games");
    let to = disk.at("Games");
    run(
        "cmd",
        &[
            "/c",
            "mklink",
            "/J",
            link.to_str().unwrap(),
            to.to_str().unwrap(),
        ],
    );
    let view = residue_winsys::WindowsView::new();
    for gone in [r"Tide\tide.exe", r"Orbit\orbit.exe"] {
        let state = view.path_state(link.join(gone).to_str().unwrap());
        assert_eq!(state, PathState::Unreadable, "{gone}");
    }
    let here = view.path_state(base.join("tide.exe").to_str().unwrap());
    assert_eq!(here, PathState::Missing);
    fs::remove_dir(&link).unwrap();
    fs::remove_dir_all(&base).unwrap();
}

#[test]
fn settings_go_to_disk_quickly() {
    if !allowed() {
        return;
    }
    for hive in [Hive::CurrentUser, Hive::LocalMachine] {
        let start = Instant::now();
        for _ in 0..10 {
            let key = "Software".to_string();
            let view = RegView::Native64;
            WindowsOps
                .flush(&Target::RegKey { hive, view, key })
                .unwrap();
        }
        let each = start.elapsed() / 10;
        println!("{hive:?}: {each:?} each");
        assert!(each < Duration::from_secs(1));
    }
}

#[test]
fn one_window_for_each_person() {
    if !allowed() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("ResidueLock-{}", std::process::id()));
    let path = dir.join("open.lock");
    let soon = Duration::from_millis(100);
    let (mut first, text) = life::Lock::take(&path, soon).unwrap().unwrap();
    assert_eq!(text, "");
    first.write("still open");
    assert!(life::Lock::take(&path, soon).unwrap().is_none());
    // One that is just closing is waited for.
    let second = std::thread::spawn({
        let path = path.clone();
        move || life::Lock::take(&path, Duration::from_secs(10)).unwrap()
    });
    std::thread::sleep(Duration::from_millis(300));
    drop(first);
    let (mut second, text) = second.join().unwrap().unwrap();
    assert_eq!(text, "still open");
    second.write("");
    drop(second);
    assert_eq!(life::Lock::take(&path, soon).unwrap().unwrap().1, "");
    fs::remove_dir_all(&dir).unwrap();

    assert!(!life::Bell::ring());
    let bell = life::Bell::new().unwrap();
    assert!(life::Bell::ring());
    assert!(bell.wait());

    let mark = life::Mark::take("Residue test").unwrap();
    assert!(life::Mark::take("Residue test").is_none());
    drop(mark);
    assert!(life::Mark::take("Residue test").is_some());
}

/// Windows asks every window before it ends the session, and waits while one says why
/// it needs a moment.
#[test]
fn a_window_hears_the_end_of_the_session() {
    use std::sync::{Arc, Mutex};
    use windows::core::w;
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::*;
    if !allowed() {
        return;
    }
    struct Hears(Arc<Mutex<Vec<&'static str>>>);
    impl life::Ending for Hears {
        fn asked(&self) -> Option<String> {
            self.0.lock().unwrap().push("asked");
            Some("Finishing one item".into())
        }
        fn finish(&self) {
            self.0.lock().unwrap().push("finish");
        }
    }
    let heard = Arc::new(Mutex::new(Vec::new()));
    // SAFETY: a window of this thread, and plain messages to it.
    unsafe {
        let h = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            w!("Residue test"),
            WS_OVERLAPPEDWINDOW,
            0,
            0,
            200,
            200,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        assert!(life::on_session_end(
            h.0 as isize,
            Box::new(Hears(heard.clone()))
        ));
        let tell = |m, yes| SendMessageW(h, m, Some(WPARAM(yes)), Some(LPARAM(0))).0;
        assert_eq!(tell(WM_QUERYENDSESSION, 0), 1);
        // Another program said no: the session goes on.
        tell(WM_ENDSESSION, 0);
        assert_eq!(*heard.lock().unwrap(), ["asked"]);
        tell(WM_QUERYENDSESSION, 0);
        tell(WM_ENDSESSION, 1);
        assert_eq!(*heard.lock().unwrap(), ["asked", "asked", "finish"]);
        DestroyWindow(h).unwrap();
    }
}
