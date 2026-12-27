//! Measures what listening all the time costs, and what is seen when it starts late.
//! `probe <what> …`; see `.github/workflows/probe.yml` for how it is used.

#[cfg(windows)]
mod grant;
mod plain;
#[allow(dead_code)]
mod trace;
#[cfg(windows)]
mod service;

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::Path;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use plain::{Change, Event, Hive};
use trace::{Ask, Room, Trace, NAMES_KEPT, ROOM, TAKEN};
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::ProcessStatus::*;
use windows::Win32::System::Threading::*;

/// Now, as the kernel's events count: 100 ns since 1601.
pub fn now() -> i64 {
    let d = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    d.as_nanos() as i64 / 100 + 116_444_736_000_000_000
}

fn ms(t: FILETIME) -> f64 {
    ((t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64) as f64 / 10_000.0
}

/// CPU time of this process in ms, private memory and working set in KB.
pub fn used() -> (f64, usize, usize) {
    let (mut a, mut b, mut k, mut u) = Default::default();
    let mut m = PROCESS_MEMORY_COUNTERS_EX::default();
    // SAFETY: plain calls about this process with buffers of the right size.
    unsafe {
        let me = GetCurrentProcess();
        let _ = GetProcessTimes(me, &mut a, &mut b, &mut k, &mut u);
        let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        let _ = GetProcessMemoryInfo(me, (&raw mut m).cast(), size);
    }
    (ms(k) + ms(u), m.PrivateUsage / 1024, m.WorkingSetSize / 1024)
}

/// The ways to listen that are compared.
pub fn mode(name: &str) -> Option<(Ask, Room)> {
    let small = |min, max, flush_ms| Room { kb: 64, min, max, flush_ms, ring: false };
    let light = Ask { process: 0x10, file: 0, registry: 0 };
    let lean = Ask { process: 0x10, file: 0x1000 | 0x400 | 0x800, registry: 0x1000 };
    Some(match name {
        // Program starts only, handed over once a second.
        "light" => (light, small(8, 16, 1000)),
        // The same, ten times a second.
        "light-fast" => (light, small(8, 16, 100)),
        // As fast as Windows likes to.
        "light-20" => (light, small(8, 16, 20)),
        // One session that can grow: program starts, and more while something is installed.
        "one" | "back" | "real" => (light, small(8, 256, 100)),
        // New, renamed and deleted files and new keys, without what is only opened.
        "lean" => (lean, small(16, 64, 1000)),
        // What a recording listens to today.
        "full" => (Ask::default(), Room::TODAY),
        // The same into a ring in memory that nobody reads.
        "ring" => (Ask::default(), Room { kb: 256, min: 64, max: 64, flush_ms: 0, ring: true }),
        _ => return None,
    })
}

pub fn begin(name: &str, m: &str, user: &str) -> std::io::Result<(Option<Trace>, Receiver<Event>)> {
    let (tx, rx) = channel();
    let Some((ask, room)) = mode(m) else {
        return Ok((None, rx));
    };
    *ROOM.lock().unwrap() = room;
    Ok((Some(Trace::start(name, user, ask, tx)?), rx))
}

pub fn report(m: &str, secs: f64, trace: Option<&Trace>, kept: usize, before: (f64, usize, usize)) -> String {
    let (cpu, private, set) = used();
    let n: Vec<u64> = TAKEN.iter().map(|t| t.load(Relaxed)).collect();
    format!(
        r#"{{"mode":"{m}","seconds":{secs:.1},"cpu_ms":{:.0},"private_kb":{private},"working_kb":{set},"kernel_kb":{},"process_events":{},"file_events":{},"registry_events":{},"kept":{kept},"names":{},"lost":{}}}"#,
        cpu - before.0,
        trace.map_or(0, |t| t.kernel_kb()),
        n[0], n[1], n[2],
        NAMES_KEPT.load(Relaxed),
        trace.map_or(0, |t| t.lost()),
    )
}

pub fn append(file: &str, line: &str) {
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(file) {
        let _ = writeln!(f, "{line}");
    }
}

/// Listens until the time is up or `stop` is there, and writes what it cost.
fn watch(m: &str, user: &str, secs: f64, out: &str, stop: &str) -> std::io::Result<()> {
    let _ = std::fs::remove_file(stop);
    let before = used();
    let (trace, rx) = begin("Residue probe", m, user)?;
    if let (Some(t), "back") = (&trace, m) {
        t.more(true)?;
        std::thread::sleep(Duration::from_millis(700));
        t.more(false)?;
    }
    println!("ready");
    let since = Instant::now();
    let mut kept = 0;
    while since.elapsed().as_secs_f64() < secs && !Path::new(stop).exists() {
        std::thread::sleep(Duration::from_millis(500));
        kept += rx.try_iter().count();
    }
    append(out, &report(m, since.elapsed().as_secs_f64(), trace.as_ref(), kept, before));
    if m == "ring" {
        if let Some(t) = &trace {
            let etl = format!("{out}.etl");
            let _ = std::fs::remove_file(&etl);
            let at = Instant::now();
            let saved = t.save_ring(&etl);
            let took = at.elapsed().as_millis();
            let (tx, rx) = channel();
            let read = trace::read_file(&etl, user, tx);
            let times: Vec<i64> = rx.try_iter().map(|e| e.time).collect();
            let span = times.iter().max().zip(times.iter().min()).map_or(0, |(a, b)| (a - b) / 10_000);
            let size = std::fs::metadata(&etl).map_or(0, |m| m.len());
            append(out, &format!(r#"{{"ring_saved":"{saved:?}","read":"{read:?}","took_ms":{took},"bytes":{size},"changes":{},"span_ms":{span},"read_ms":{}}}"#, times.len(), at.elapsed().as_millis() - took));
            let _ = std::fs::remove_file(&etl);
        }
    }
    Ok(())
}

fn line(e: &Event, zero: i64) -> String {
    let mut s = format!("{}\t{}\t", (e.time - zero) / 10_000, e.pid);
    let k = |k: &plain::Key| format!("{}\\{}", if k.hive == Hive::LocalMachine { "HKLM" } else { "HKCU" }, k.path);
    let _ = match &e.change {
        Change::Started { parent, image } => write!(s, "start\t{image}\t{parent}"),
        Change::Ended => write!(s, "end"),
        Change::Created { path, folder } => write!(s, "{}\t{path}", if *folder { "folder" } else { "file" }),
        Change::Renamed { from, to } => write!(s, "rename\t{to}\t{}", from.as_deref().unwrap_or("?")),
        Change::Deleted { path } => write!(s, "delete\t{path}"),
        Change::KeyCreated { key } => write!(s, "key\t{}", k(key)),
        Change::KeyDeleted { key } => write!(s, "nokey\t{}", k(key)),
    };
    s
}

/// Writes every change with its time, until `stop` is there.
fn timeline(m: &str, user: &str, out: &str, stop: &str) -> std::io::Result<()> {
    let _ = std::fs::remove_file(stop);
    let zero = now();
    let (trace, rx) = begin("Residue probe timeline", m, user)?;
    let mut f = std::io::BufWriter::new(std::fs::File::create(out)?);
    writeln!(f, "0\t0\tzero\t{zero}")?;
    println!("ready");
    while !Path::new(stop).exists() {
        while let Ok(e) = rx.recv_timeout(Duration::from_millis(500)) {
            writeln!(f, "{}", line(&e, zero))?;
        }
    }
    let lost = trace.map_or(0, |t| t.finish());
    for e in rx.try_iter() {
        writeln!(f, "{}", line(&e, zero))?;
    }
    writeln!(f, "{}\t0\tlost\t{lost}", (now() - zero) / 10_000)?;
    f.flush()
}

/// Watches lightly, and starts the full listening when a setup starts.
fn auto(m: &str, user: &str, word: &str, secs: f64, out: &str) -> std::io::Result<()> {
    let (light, rx) = begin("Residue probe light", m, user)?;
    println!("ready");
    let since = Instant::now();
    while since.elapsed().as_secs_f64() < secs {
        let Ok(e) = rx.recv_timeout(Duration::from_millis(200)) else { continue };
        let Change::Started { image, .. } = &e.change else { continue };
        if !image.to_lowercase().rsplit('\\').next().is_some_and(|n| n.contains(word)) {
            continue;
        }
        let seen = now();
        let (full, rx2) = begin("Residue probe full", "full", user)?;
        let ready = now();
        std::thread::sleep(Duration::from_secs(6));
        let lost = full.map_or(0, |t| t.finish());
        let made: Vec<i64> = rx2
            .try_iter()
            .filter(|x| matches!(&x.change, Change::Created { path, .. } if path.contains("late-files")))
            .map(|x| (x.time - e.time) / 10_000)
            .collect();
        append(out, &format!(
            r#"{{"light":"{m}","seen_ms":{},"full_ready_ms":{},"files_seen":{},"first_file_seen_ms":{},"lost":{lost}}}"#,
            (seen - e.time) / 10_000, (ready - e.time) / 10_000, made.len(), made.iter().min().unwrap_or(&-1),
        ));
        break;
    }
    drop(light);
    Ok(())
}

/// A made-up setup that writes at once: 600 files, one every 5 ms.
fn late(dir: &str) -> std::io::Result<()> {
    use winreg::{enums::*, RegKey};
    // Setups open their settings right at the start and make keys much later.
    let user = RegKey::predef(HKEY_CURRENT_USER);
    let pc = RegKey::predef(HKEY_LOCAL_MACHINE);
    let _ = (user.open_subkey("Environment"), pc.open_subkey("SOFTWARE"));
    let d = Path::new(dir).join("late-files");
    std::fs::create_dir_all(&d)?;
    for i in 0..600 {
        std::fs::write(d.join(format!("{i}.txt")), b"x")?;
        std::thread::sleep(Duration::from_millis(4));
    }
    for i in 0..20 {
        user.create_subkey(format!(r"Software\Zephyr late\{i}"))?;
        pc.create_subkey(format!(r"SOFTWARE\Zephyr late\{i}"))?;
    }
    Ok(())
}

/// The same work each time, so that its time shows what listening costs others.
fn work(dir: &str) -> std::io::Result<()> {
    let base = Path::new(dir).join("work");
    let _ = std::fs::remove_dir_all(&base);
    let mut t = Vec::new();
    let mut part = |f: &mut dyn FnMut() -> std::io::Result<()>| -> std::io::Result<()> {
        let at = Instant::now();
        f()?;
        t.push(at.elapsed().as_secs_f64() * 1000.0);
        Ok(())
    };
    let data = vec![7u8; 4096];
    let each = |f: &mut dyn FnMut(&Path) -> std::io::Result<()>| -> std::io::Result<()> {
        for d in 0..50 {
            let dir = base.join(format!("folder {d}"));
            for i in 0..100 {
                f(&dir.join(format!("file {i}.bin")))?;
            }
        }
        Ok(())
    };
    part(&mut || {
        each(&mut |p| {
            std::fs::create_dir_all(p.parent().unwrap())?;
            std::fs::write(p, &data)
        })
    })?;
    part(&mut || {
        for _ in 0..4 {
            each(&mut |p| std::fs::read(p).map(|_| ()))?;
        }
        Ok(())
    })?;
    part(&mut || std::fs::remove_dir_all(&base))?;
    let user = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
    part(&mut || {
        for i in 0..1000 {
            let (k, _) = user.create_subkey(format!(r"Software\Residue probe\key {i}"))?;
            k.set_value("v", &"text")?;
        }
        for _ in 0..40 {
            for i in 0..1000 {
                user.open_subkey(format!(r"Software\Residue probe\key {i}"))?;
            }
        }
        user.delete_subkey_all(r"Software\Residue probe")
    })?;
    part(&mut || {
        for _ in 0..60 {
            std::process::Command::new(r"C:\Windows\System32\cmd.exe").args(["/c", "exit"]).status()?;
        }
        Ok(())
    })?;
    println!("{}", t.iter().map(|x| format!("{x:.1}")).collect::<Vec<_>>().join(","));
    Ok(())
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let s: Vec<&str> = a.iter().map(String::as_str).collect();
    let r = match s.as_slice() {
        ["watch", m, user, secs, out, stop] => watch(m, user, secs.parse().unwrap(), out, stop),
        ["timeline", m, user, out, stop] => timeline(m, user, out, stop),
        ["auto", m, user, word, secs, out] => auto(m, user, word, secs.parse().unwrap(), out),
        ["late", dir] => late(dir),
        ["work", dir] => work(dir),
        ["grant", what] => grant::run(what, None),
        ["grant", what, sid] => grant::run(what, Some(sid)),
        ["service", ..] => service::run(),
        _ => {
            eprintln!("unknown");
            std::process::exit(2)
        }
    };
    if let Err(e) = r {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
