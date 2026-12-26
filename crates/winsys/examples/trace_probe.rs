//! Work-branch probe: what the kernel providers report, and what listening costs.
#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    use residue_winsys::trace::{Ask, Trace};
    use std::collections::BTreeMap;
    use std::process::Command;
    use std::time::Instant;

    let args: Vec<String> = std::env::args().skip(1).collect();
    if args[0] == "work" {
        // A made-up big install: many small files in folders, and keys.
        let dir = std::path::PathBuf::from(&args[1]);
        let n: usize = args[2].parse().unwrap();
        let t = Instant::now();
        for i in 0..n {
            let d = dir.join(format!("d{}", i / 50));
            if i % 50 == 0 {
                std::fs::create_dir_all(&d).unwrap();
            }
            std::fs::write(d.join(format!("f{i}.dat")), [7u8; 4096]).unwrap();
        }
        let hkcu = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
        for i in 0..n / 5 {
            let (k, _) = hkcu
                .create_subkey(format!(r"Software\ResidueTestLoad\k{i}"))
                .unwrap();
            k.set_value("v", &"x").unwrap();
        }
        println!("WORK {} ms", t.elapsed().as_millis());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = hkcu.delete_subkey_all(r"Software\ResidueTestLoad");
        return;
    }
    let ask = match args[0].as_str() {
        "noopens" => Ask {
            process: 0x10,
            file: 0x1000 | 0x400 | 0x800,
            registry: 0x1000 | 0x4000,
        },
        "values" => Ask {
            registry: 0x1000 | 0x2000 | 0x4000 | 0x1 | 0x100,
            ..Ask::default()
        },
        _ => Ask::default(),
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let t0 = Instant::now();
    let trace = match Trace::start("Residue probe", &args[1], ask, tx) {
        Ok(t) => t,
        Err(e) => {
            println!("START FAILED {:?} {e}", e.raw_os_error());
            return;
        }
    };
    println!("STARTED in {} ms", t0.elapsed().as_millis());
    let cpu0 = cpu();
    let t = Instant::now();
    if args.len() > 2 {
        let s = Command::new(&args[2]).args(&args[3..]).status();
        println!("CHILD {s:?}");
    }
    let took = t.elapsed();
    trace.flush();
    std::thread::sleep(std::time::Duration::from_millis(1500));
    let lost = trace.finish();
    println!(
        "TOOK {} ms, LOST {lost}, RECORDER CPU {} ms",
        took.as_millis(),
        cpu() - cpu0
    );
    let mut kinds: BTreeMap<&str, u32> = BTreeMap::new();
    for e in rx.try_iter() {
        let s = serde_json::to_string(&e).unwrap();
        let k = match e.change {
            residue_core::trace::Change::Started { .. } => "started",
            residue_core::trace::Change::Ended => "ended",
            residue_core::trace::Change::Created { .. } => "created",
            residue_core::trace::Change::Renamed { .. } => "renamed",
            residue_core::trace::Change::Deleted { .. } => "deleted",
            residue_core::trace::Change::KeyCreated { .. } => "key created",
            residue_core::trace::Change::KeyDeleted { .. } => "key deleted",
        };
        *kinds.entry(k).or_default() += 1;
        let l = s.to_lowercase();
        if (l.contains("residuetest") || l.contains("residue test") || matches!(k, "started"))
            && !l.contains("residuetestload")
            && kinds[k] < 400
        {
            println!("EV {s}");
        }
    }
    println!("KINDS {kinds:?}");
}

/// Processor time this process has used, in ms.
#[cfg(windows)]
fn cpu() -> u64 {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let (mut a, mut b, mut k, mut u) = <(FILETIME, FILETIME, FILETIME, FILETIME)>::default();
    unsafe { GetProcessTimes(GetCurrentProcess(), &mut a, &mut b, &mut k, &mut u).unwrap() };
    let ms = |f: FILETIME| (((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64) / 10_000;
    ms(k) + ms(u)
}
