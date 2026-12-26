//! Throwaway probes: what Windows and Residue do when things go wrong. They print
//! what they see and never land on staging.
#![cfg(windows)]

use std::cell::Cell;
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use residue_core::{EvidenceClass, Hive, RegView, Target};
use residue_quarantine::*;
use residue_winops::{machine::RegistrySeal, WindowsOps};

fn on() -> bool {
    std::env::var("RESIDUE_PLANT_TESTS").is_ok_and(|v| v == "1")
}

fn ps(script: &str) -> String {
    let out = Command::new("pwsh")
        .args(["-NoProfile", "-Command", script])
        .output()
        .unwrap();
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
    .trim()
    .to_string()
}

/// A small NTFS drive in a file.
struct Disk {
    file: PathBuf,
    letter: char,
    number: u32,
}

impl Disk {
    fn new(name: &str, letter: char, mb: u32) -> Self {
        let file = std::env::temp_dir().join(format!("{name}.vhd"));
        let _ = fs::remove_file(&file);
        let f = file.display();
        let script = std::env::temp_dir().join(format!("{name}.txt"));
        fs::write(&script, format!("create vdisk file=\"{f}\" maximum={mb} type=fixed\r\nselect vdisk file=\"{f}\"\r\nattach vdisk\r\ncreate partition primary\r\nformat fs=ntfs quick label=probe\r\nassign letter={letter}\r\n")).unwrap();
        let said = Command::new("diskpart").arg("/s").arg(&script).output().unwrap();
        println!("{}", String::from_utf8_lossy(&said.stdout).lines().last().unwrap_or(""));
        let number = ps(&format!("(Get-DiskImage -ImagePath '{f}').Number"));
        let d = Disk { file, letter, number: number.parse().expect(&number) };
        println!("disk {} as {}: {}", d.number, letter, d.free());
        d
    }
    fn at(&self, p: &str) -> PathBuf {
        PathBuf::from(format!(r"{}:\{p}", self.letter))
    }
    fn free(&self) -> String {
        ps(&format!("(Get-Volume -DriveLetter {}).SizeRemaining", self.letter))
    }
    /// Fills the drive until not even a byte fits.
    fn fill(&self) {
        fs::create_dir_all(self.at("fill")).unwrap();
        let mut n = 0;
        for size in [1 << 20, 1 << 16, 4096, 1024, 1] {
            loop {
                n += 1;
                let p = self.at(&format!(r"fill\{n}"));
                let ok = fs::File::create(&p).and_then(|mut f| f.write_all(&vec![1u8; size]));
                if ok.is_err() {
                    let _ = fs::remove_file(&p);
                    break;
                }
                if n > 60_000 { break; }
            }
        }
        // Freed names leave room in the file table: use that too.
        for i in 0..200 {
            if fs::write(self.at(&format!(r"fill\z{i}")), vec![1u8; 900]).is_err() { break; }
        }
    }
    fn empty(&self) {
        fs::remove_dir_all(self.at("fill")).unwrap();
    }
    fn flush(&self) {
        ps(&format!("Write-VolumeCache -DriveLetter {}", self.letter));
    }
    /// What would be on the drive if the power went out right now, as a new file.
    fn cut(&self, to: &str) -> PathBuf {
        let mut raw = fs::File::open(format!(r"\\.\PhysicalDrive{}", self.number)).unwrap();
        let mut tail = vec![0u8; 512];
        // The footer of a fixed VHD is behind the sectors.
        let size = {
            let mut f = {
                use std::os::windows::fs::OpenOptionsExt;
                fs::OpenOptions::new().read(true).share_mode(7).open(&self.file)
            };
            match &mut f {
                Ok(f) => {
                    let len = f.metadata().unwrap().len();
                    f.seek(SeekFrom::End(-512)).unwrap();
                    f.read_exact(&mut tail).unwrap();
                    len - 512
                }
                Err(e) => { println!("can't read the image: {e}"); fs::metadata(&self.file).unwrap().len() - 512 }
            }
        };
        let mut all = vec![0u8; size as usize];
        let mut at = 0;
        while at < all.len() {
            let end = (at + (1 << 20)).min(all.len());
            match raw.read(&mut all[at..end]) { Ok(0) | Err(_) => break, Ok(n) => at += n }
        }
        let out = std::env::temp_dir().join(to);
        let _ = fs::remove_file(&out);
        let mut f = fs::File::create(&out).unwrap();
        f.write_all(&all).unwrap();
        f.write_all(&tail).unwrap();
        drop(f);
        out
    }
}

impl Drop for Disk {
    fn drop(&mut self) {
        ps(&format!("Dismount-DiskImage -ImagePath '{}'", self.file.display()));
        let _ = fs::remove_file(&self.file);
    }
}

/// Mounts a cut image and runs `f` with its root.
fn look<T>(image: &Path, f: impl FnOnce(&Path) -> T) -> T {
    let p = image.display();
    let said = ps(&format!("$ErrorActionPreference='Continue'; $i = Mount-DiskImage -ImagePath '{p}' -PassThru; Start-Sleep 1; $n=(Get-DiskImage -ImagePath '{p}').Number; Set-Disk -Number $n -IsOffline $false; Set-Disk -Number $n -IsReadOnly $false; Get-Partition -DiskNumber $n | Set-Partition -NewDriveLetter T; Start-Sleep 1; Get-Volume -DriveLetter T | ft -HideTableHeaders"));
    if !Path::new(r"T:\").exists() { println!("mount: {said}"); }
    let r = f(Path::new(r"T:\"));
    ps(&format!("Dismount-DiskImage -ImagePath '{p}'"));
    let _ = fs::remove_file(image);
    r
}

fn hooks<'a>(step: &'a dyn Fn(Step)) -> Hooks<'a> {
    Hooks { verify: &|_| Ok(()), progress: &|_| {}, stop: &|| false, step }
}

fn pick(target: Target) -> Picked {
    Picked { target, app: "Harbor Sketch".into(), class: EvidenceClass::Proof, size_bytes: Some(1), contents: None }
}

fn folder(d: &Disk, name: &str) -> Target {
    let p = d.at(name);
    fs::create_dir_all(p.join("data")).unwrap();
    fs::write(p.join("data").join("drawing.txt"), b"my drawing").unwrap();
    Target::Folder { path: p.to_str().unwrap().into() }
}

fn states(l: &[Listed]) -> String {
    l.iter().map(|x| match x {
        Listed::Batch(m) => format!("record ok, items {:?}", m.items.iter().map(|i| (i.state, i.note.clone())).collect::<Vec<_>>()),
        Listed::Damaged { why, .. } => format!("DAMAGED: {why}"),
    }).collect::<Vec<_>>().join(" | ")
}

fn seal(n: &str) -> RegistrySeal {
    RegistrySeal { key: format!(r"SOFTWARE\ResidueLifecycle\{n}-{}", std::process::id()) }
}

/// A record as long as that of a normal removal: more than fits next to its name.
fn long(target: Target) -> Picked {
    Picked { app: "Harbor Sketch ".repeat(700), ..pick(target) }
}

#[test]
fn a_full_disk() {
    if !on() { return; }
    let d = Disk::new("full", 'R', 40);
    for sealed in [false, true] {
        println!("\n== FULL DISK, {} store", if sealed { "machine" } else { "user" });
        let s = seal("full");
        let seal: &dyn Seal = if sealed { &s } else { &NoSeal };
        let store = Store { root: d.at("quarantine"), scope: if sealed { Scope::Machine } else { Scope::User }, ops: &WindowsOps, seal, guard: &|_| Ok(()) };
        let clean = || { let _ = fs::remove_dir_all(d.at("quarantine")); if d.at("fill").exists() { d.empty(); } };
        let short = |r: Result<Manifest, OpError>| match r { Ok(m) => format!("Ok, item {:?}", m.items[0].state), Err(e) => format!("ERROR {e:?}") };
        let short2 = |r: Result<(Manifest, Vec<(u32, OpError)>), OpError>| match r { Ok((m, p)) => format!("Ok, item {:?}, problems {p:?}", m.items[0].state), Err(e) => format!("ERROR {e:?}") };
        let batch = || fs::read_dir(d.at("quarantine")).unwrap().flatten().find(|e| e.path().is_dir()).unwrap().file_name().to_string_lossy().into_owned();
        // 1. Full from the start.
        let t = folder(&d, "Harbor One");
        d.fill();
        println!("1 full from the start, free {}: remove: {}; item at its place: {}", d.free(), short(store.remove("g", &[long(t)], &hooks(&|_| {}))), d.at("Harbor One").exists());
        println!("  list: {}", states(&store.list()));
        clean();
        // 2. It fills up in the middle, right after the item was moved.
        let t = folder(&d, "Harbor Two");
        println!("2 full after the move: remove: {}; item at its place: {}", short(store.remove("g", &[long(t)], &hooks(&|s| if s == Step::Taken { d.fill() }))), d.at("Harbor Two").exists());
        println!("  list: {}", states(&store.list()));
        let b = batch();
        for i in 1..3 {
            println!("  restore, try {i}: {}", short2(store.restore(&b, None)));
            println!("  list: {}", states(&store.list()));
        }
        d.empty();
        println!("  space again, list: {}", states(&store.list()));
        println!("  the files are in the quarantine folder: {}", d.at("quarantine").join(&b).join(r"items\1\Harbor Two\data\drawing.txt").exists());
        println!("  restore: {}; item at its place: {}", short2(store.restore(&b, None)), d.at("Harbor Two").exists());
        clean();
        // 3. Emptying quarantine to get space back.
        let t = folder(&d, "Harbor Three");
        fs::write(d.at(r"Harbor Three\big.bin"), vec![1u8; 4 << 20]).unwrap();
        let m = store.remove("g", &[long(t)], &hooks(&|_| {})).unwrap();
        d.fill();
        println!("3 delete permanently on a full disk: {:?}, free after: {}", store.delete(&m.batch), d.free());
        println!("  second try: {:?}; list: {}", store.delete(&m.batch), states(&store.list()));
        d.empty();
        println!("  space again: {:?}; list: {}", store.delete(&m.batch), states(&store.list()));
        clean();
    }
}

#[test]
fn another_program_holds_the_record() {
    if !on() { return; }
    use std::os::windows::fs::OpenOptionsExt;
    let base = PathBuf::from(std::env::var("LOCALAPPDATA").unwrap()).join(format!("ResidueLife-{}", std::process::id()));
    for (what, ms) in [("for good", 0u64), ("for 300 ms", 300)] {
        println!("\n== RECORD HELD OPEN {what}");
        let item = base.join("Harbor Held");
        fs::create_dir_all(&item).unwrap();
        fs::write(item.join("a.txt"), b"a").unwrap();
        let store = Store { root: base.join("quarantine"), scope: Scope::User, ops: &WindowsOps, seal: &NoSeal, guard: &|_| Ok(()) };
        let held = Cell::new(None);
        let r = store.remove("g", &[pick(Target::Folder { path: item.to_str().unwrap().into() })], &hooks(&|s| if s == Step::Taken {
            let b = fs::read_dir(base.join("quarantine")).unwrap().flatten().next().unwrap().path();
            let f = fs::OpenOptions::new().read(true).share_mode(1).open(b.join("manifest.json")).unwrap();
            if ms == 0 { held.set(Some(f)); } else { std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(ms)); drop(f); }); }
        }));
        println!("remove says {:?}; item at its place: {}", r.as_ref().map(|m| m.items[0].state), item.exists());
        println!("list: {}", states(&store.list()));
        drop(held.take());
        std::thread::sleep(Duration::from_millis(400));
        for l in store.list() { if let Listed::Batch(m) = l { println!("restore later: {:?}", store.restore(&m.batch, None).map(|(m, p)| (m.items[0].state, p))); } }
        println!("item back: {}", item.exists());
    }
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn a_restore_that_was_cut() {
    if !on() { return; }
    println!("\n== RESTORE OF SETTINGS CUT HALFWAY");
    let path = format!(r"Software\ResidueLifecycle{}", std::process::id());
    let full = format!(r"HKCU\{path}\Harbor");
    ps(&format!("New-Item 'Registry::{full}\\Tools' -Force | Out-Null; New-Item 'Registry::{full}\\Zoom' -Force | Out-Null; Set-ItemProperty 'Registry::{full}' Theme dark; Set-ItemProperty 'Registry::{full}\\Tools' Pen 3; Set-ItemProperty 'Registry::{full}\\Zoom' Level 5").replace("HKCU", "HKEY_CURRENT_USER"));
    let base = std::env::temp_dir().join(format!("ResidueCut-{}", std::process::id()));
    let store = Store { root: base.join("quarantine"), scope: Scope::User, ops: &WindowsOps, seal: &NoSeal, guard: &|_| Ok(()) };
    let t = Target::RegKey { hive: Hive::CurrentUser, view: RegView::Native64, key: format!(r"{path}\Harbor") };
    let m = store.remove("g", &[pick(t)], &hooks(&|_| {})).unwrap();
    println!("removed: {:?}", m.items[0].state);
    // What a restore has written when Residue ends in the middle.
    ps(&format!("New-Item 'Registry::HKEY_CURRENT_USER\\{path}\\Harbor\\Tools' -Force | Out-Null; Set-ItemProperty 'Registry::HKEY_CURRENT_USER\\{path}\\Harbor' Theme dark"));
    for i in 0..2 {
        println!("restore try {i}: {:?}", store.restore(&m.batch, None).map(|(m, p)| (m.items[0].state, p)));
    }
    println!("list: {}", states(&store.list()));
    ps(&format!("Remove-Item 'Registry::HKEY_CURRENT_USER\\{path}' -Recurse -Force"));
    let _ = fs::remove_dir_all(&base);
}

fn save(path: &Path, text: &str) {
    let temp = path.with_extension("tmp");
    let mut f = fs::File::create(&temp).unwrap();
    f.write_all(text.as_bytes()).unwrap();
    f.sync_all().unwrap();
    fs::rename(&temp, path).unwrap();
}

#[test]
fn the_power_goes_out() {
    if !on() { return; }
    println!("\n== POWER CUT");
    let d = Disk::new("power", 'P', 24);
    // Files: is the newest record there, and never an item moved without its record?
    let rec = d.at("manifest.json");
    for round in 0..4 {
        let app = d.at(&format!("Harbor{round}"));
        fs::create_dir_all(&app).unwrap();
        fs::write(app.join("a.txt"), b"hello").unwrap();
        save(&rec, &format!("old {round}"));
        d.flush();
        std::thread::sleep(Duration::from_secs(1));
        save(&rec, &format!("new {round}"));
        if round % 2 == 1 { fs::rename(&app, d.at(&format!("Moved{round}"))).unwrap(); }
        let img = d.cut("cut.vhd");
        let seen = look(&img, |r| format!("record: {:?}, in old place: {}, moved: {}", fs::read_to_string(r.join("manifest.json")), r.join(format!("Harbor{round}")).exists(), r.join(format!("Moved{round}")).exists()));
        println!("round {round} ({}): {seen}", if round % 2 == 1 { "record, then move" } else { "record only" });
    }
}

/// Everything there is of a hive goes to disk.
fn flush_hive(name: &str) {
    use windows::core::HSTRING;
    use windows::Win32::System::Registry::*;
    // SAFETY: plain calls with live values.
    unsafe {
        let mut k = HKEY::default();
        let a = RegOpenKeyExW(HKEY_LOCAL_MACHINE, &HSTRING::from(name), None, KEY_READ | KEY_WRITE, &mut k);
        let b = RegFlushKey(k);
        println!("flush: {a:?} {b:?}");
        let _ = RegCloseKey(k);
    }
}

#[test]
fn the_power_goes_out_after_a_restore() {
    if !on() { return; }
    println!("\n== POWER CUT AFTER RESTORING SETTINGS");
    let d = Disk::new("hive", 'Q', 24);
    let hive = d.at("settings.dat");
    run("reg", &["load", r"HKLM\ResiduePower", hive.to_str().unwrap()]);
    let store = Store { root: d.at("quarantine"), scope: Scope::Machine, ops: &WindowsOps, seal: &NoSeal, guard: &|_| Ok(()) };
    for (n, (wait, flush)) in [(3u64, false), (20, false), (3, true)].into_iter().enumerate() {
        let name = format!("Harbor{n}");
        run("reg", &["add", &format!(r"HKLM\ResiduePower\{name}"), "/v", "Theme", "/d", "dark", "/f"]);
        let t = Target::RegKey { hive: Hive::LocalMachine, view: RegView::Native64, key: format!(r"ResiduePower\{name}") };
        let m = store.remove("g", &[pick(t)], &hooks(&|_| {})).unwrap();
        flush_hive("ResiduePower");
        d.flush();
        let r = store.restore(&m.batch, None);
        println!("{name}: removed {:?}, restored {:?}", m.items[0].state, r.map(|(m, p)| (m.items[0].state, p)));
        if flush { flush_hive("ResiduePower"); }
        std::thread::sleep(Duration::from_secs(wait));
        // Any other program that saves a file safely brings the drive's own notes along.
        save(&d.at("other.txt"), "x");
        save(&d.at("other.txt"), "y");
        let img = d.cut("cut3.vhd");
        let seen = look(&img, |r| {
            let l = run("reg", &["load", r"HKLM\ResidueSeen", r.join("settings.dat").to_str().unwrap()]);
            let has = run("reg", &["query", &format!(r"HKLM\ResidueSeen\{name}")]).contains("REG_SZ");
            run("reg", &["unload", r"HKLM\ResidueSeen"]);
            let left: Vec<_> = fs::read_dir(r.join("quarantine")).map(|d| d.flatten().map(|e| e.file_name()).collect()).unwrap_or_default();
            format!("{} settings there: {has}; still in Quarantine: {left:?}", l.trim())
        });
        println!("{name}, {wait} s later, flushed {flush}: after the power cut: {seen}");
    }
    println!("unload: {}", run("reg", &["unload", r"HKLM\ResiduePower"]).trim());
}

fn run(cmd: &str, args: &[&str]) -> String {
    let out = Command::new(cmd).args(args).output().unwrap();
    format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
}

#[test]
#[ignore]
fn hungry_child() {
    println!("child starts");
    std::panic::set_hook(Box::new(|_| eprintln!("panic hook ran")));
    let r = std::panic::catch_unwind(|| {
        let mut keep: Vec<Vec<u8>> = Vec::new();
        for _ in 0..400 { keep.push(vec![7u8; 16 << 20]); }
        keep.len()
    });
    println!("caught: {r:?}");
}

#[test]
fn out_of_memory() {
    if !on() { return; }
    println!("\n== OUT OF MEMORY (limit 200 MB)");
    use windows::Win32::System::JobObjects::*;
    use windows::Win32::Foundation::HANDLE;
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::CommandExt;
    let mut c = Command::new(std::env::current_exe().unwrap());
    c.args(["--ignored", "--exact", "hungry_child", "--nocapture"]).creation_flags(4);
    c.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    // SAFETY: plain calls with live values; the child waits until it is in the job.
    let out = unsafe {
        let job = CreateJobObjectW(None, None).unwrap();
        let mut i = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        i.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_PROCESS_MEMORY;
        i.ProcessMemoryLimit = 200 << 20;
        SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&raw const i).cast(), size_of_val(&i) as u32).unwrap();
        let child = c.spawn().unwrap();
        AssignProcessToJobObject(job, HANDLE(child.as_raw_handle())).unwrap();
        ps(&format!("Add-Type -Name N -Namespace P -MemberDefinition '[DllImport(\"ntdll.dll\")] public static extern int NtResumeProcess(System.IntPtr h);'; $p=Get-Process -Id {}; [P.N]::NtResumeProcess($p.Handle)", child.id()));
        child.wait_with_output().unwrap()
    };
    println!("exit code {:?} = {:#x}", out.status.code(), out.status.code().unwrap_or(0) as u32);
    println!("said: {} / {}", String::from_utf8_lossy(&out.stdout).replace('\n', " "), String::from_utf8_lossy(&out.stderr).replace('\n', " "));
}
