//! A scan when Windows has hardly any memory left to give: it stops by itself and says
//! so. It does that when less than 300 MB are left, so a whole scan has to fit in that; a
//! job with a limit checks it.
#![cfg(windows)]

use std::os::windows::io::AsRawHandle;
use std::process::{Command, Stdio};

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::JobObjects::*;

fn scan_with(megabytes: usize, low: bool) -> (Option<i32>, String) {
    let out = std::env::temp_dir().join(format!("residue-memory-{megabytes}.json"));
    let mut scan = Command::new(env!("CARGO_BIN_EXE_residue"));
    if low {
        scan.env("RESIDUE_LOW_MEMORY", "1");
    }
    let child = scan
        .args(["scan", "--out", out.to_str().unwrap()])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // SAFETY: plain calls with live values. The job goes with its last handle, and the
    // limit stays as long as the program is in it.
    unsafe {
        let job = CreateJobObjectW(None, None).unwrap();
        let mut limit = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limit.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_PROCESS_MEMORY;
        limit.ProcessMemoryLimit = megabytes << 20;
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            (&raw const limit).cast(),
            size_of_val(&limit) as u32,
        )
        .unwrap();
        AssignProcessToJobObject(job, HANDLE(child.as_raw_handle())).unwrap();
    }
    let o = child.wait_with_output().unwrap();
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    println!("{megabytes} MB: {:?}\n{said}", o.status.code());
    let made = out.exists();
    let _ = std::fs::remove_file(&out);
    assert_eq!(made, o.status.success());
    (o.status.code(), said)
}

#[test]
fn a_scan_stops_before_the_memory_runs_out() {
    if std::env::var("RESIDUE_PLANT_TESTS").as_deref() != Ok("1") {
        return;
    }
    let (code, said) = scan_with(4096, true);
    assert_ne!(code, Some(0));
    assert!(said.contains("no memory left for the scan"), "{said}");
    assert_eq!(scan_with(250, false).0, Some(0));
}
