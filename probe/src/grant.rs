//! Shows and changes who may use Windows' own event providers.
//! `probe grant show`, `probe grant add <SID>`, `probe grant session <SID>`

use windows::core::{GUID, HSTRING, PWSTR};
use windows::Win32::Security::Authorization::*;
use windows::Win32::Security::{DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID};
use windows::Win32::System::Diagnostics::Etw::*;

const ALL: [(&str, u128); 5] = [
    ("process", 0x22fb2cd6_0e7b_422b_a0c7_2fad1fd0e716),
    ("file", 0xedd08927_9cc4_4e65_b970_c2560fb5c289),
    ("registry", 0x70eb4f03_c1de_4f73_a051_33d13d5413bd),
    ("default", 0x0811c1af_7a07_4a06_82ed_869455cdf713),
    ("own session", crate::trace::OWN_SESSION),
];

fn show(name: &str, guid: &GUID) {
    let mut buf = vec![0u64; 512];
    let mut size = 4096u32;
    let sd = PSECURITY_DESCRIPTOR(buf.as_mut_ptr().cast());
    // SAFETY: an aligned buffer of the given size; the text is Windows' and only read.
    unsafe {
        let e = EventAccessQuery(guid, Some(sd), &mut size);
        let mut text = PWSTR::null();
        let t = if e == 0 {
            let _ = ConvertSecurityDescriptorToStringSecurityDescriptorW(sd, SDDL_REVISION_1, DACL_SECURITY_INFORMATION, &mut text, None);
            text.to_string().unwrap_or_default()
        } else {
            format!("error {e}")
        };
        println!("{name}: {t}");
    }
}

pub fn run(what: &str, sid: Option<&str>) -> std::io::Result<()> {
    if let Some(sid) = sid {
        let mut p = PSID::default();
        // SAFETY: a zero-terminated text; the SID is used while the program runs.
        unsafe { ConvertStringSidToSidW(&HSTRING::from(sid), &mut p) }.map_err(std::io::Error::other)?;
        for (name, id) in ALL {
            let (yes, rights) = match (what, name) {
                ("add", "process" | "file" | "registry") => (true, 0x80 /* enable */),
                ("add", "own session") => (true, 0x1 | 0x2 | 0x4 | 0x8 | 0x20 | 0x40 | 0x80 | 0x100 | 0x200 | 0x400),
                _ => (false, 0),
            };
            if yes {
                // SAFETY: a live GUID and SID.
                let e = unsafe { EventAccessControl(&GUID::from_u128(id), EventSecurityAddDACL.0 as u32, p, rights, 1) };
                println!("{what} {name}: {e}");
            }
        }
    }
    if what == "undo" {
        // Back to the rights as they were: the first line replaces all, the others add.
        // As measured on both systems; a real undo writes back what setup saved.
        let was: [(usize, [(&str, u32); 3]); 3] = [
            (0, [("SY", 0x120fff), ("LS", 0x80), ("BA", 0x1207ff)]),
            (1, [("SY", 0x120fff), ("LS", 0x80), ("BA", 0x1207ff)]),
            (2, [("SY", 0x880), ("BA", 0x80), ("", 0)]),
        ];
        for (n, lines) in was {
            for (i, (who, rights)) in lines.iter().filter(|l| !l.0.is_empty()).enumerate() {
                let mut p = PSID::default();
                // SAFETY: as above.
                unsafe { ConvertStringSidToSidW(&HSTRING::from(*who), &mut p) }.map_err(std::io::Error::other)?;
                let how = if i == 0 { EventSecuritySetDACL } else { EventSecurityAddDACL };
                // SAFETY: a live GUID and SID.
                let e = unsafe { EventAccessControl(&GUID::from_u128(ALL[n].1), how.0 as u32, p, *rights, 1) };
                println!("undo {} {who}: {e}", ALL[n].0);
            }
        }
        // Our own number had no rights of its own before.
        // SAFETY: a live GUID.
        println!("undo own session: {}", unsafe { EventAccessRemove(&GUID::from_u128(crate::trace::OWN_SESSION)) });
    }
    for (name, id) in ALL {
        show(name, &GUID::from_u128(id));
    }
    Ok(())
}
