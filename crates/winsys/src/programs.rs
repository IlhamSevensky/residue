//! Programs that run now, and programs Windows remembers starting.

use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Threading::*;
use windows::Win32::System::WindowsProgramming::QueryUnbiasedInterruptTime;
use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ};
use winreg::RegKey;

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle is ours and still open.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Every process that runs now: its number, its parent's, and the name of its file.
fn snapshot() -> Vec<(u32, u32, String)> {
    let mut out = Vec::new();
    // SAFETY: plain snapshot calls with a correctly sized entry.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).map(Handle) else {
            return out;
        };
        let mut e = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snap.0, &mut e).is_ok();
        while more {
            let end = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
            let file = String::from_utf16_lossy(&e.szExeFile[..end]);
            out.push((e.th32ProcessID, e.th32ParentProcessID, file));
            more = Process32NextW(snap.0, &mut e).is_ok();
        }
    }
    out
}

/// Full paths of the programs running right now, as far as this user may see them.
pub fn running() -> Vec<String> {
    let all = snapshot().into_iter();
    let mut out: Vec<String> = all.filter_map(|(pid, ..)| image_path(pid)).collect();
    out.sort();
    out.dedup();
    out
}

/// Every process that runs now: its number, its parent's, and its program (only
/// the file name where Windows doesn't give the path).
pub fn processes() -> Vec<(u32, u32, String)> {
    let all = snapshot().into_iter();
    all.map(|(pid, parent, file)| (pid, parent, image_path(pid).unwrap_or(file)))
        .collect()
}

/// For how many seconds Windows has been running. It keeps counting over "Shut down"
/// with fast startup, exactly like the changes that wait for a real restart.
pub fn uptime() -> u64 {
    // SAFETY: only reads a counter.
    unsafe { windows::Win32::System::SystemInformation::GetTickCount64() / 1000 }
}

/// How long Windows has been running without the time that the PC slept, in milliseconds.
pub fn awake() -> u64 {
    let mut ticks = 0;
    // SAFETY: a live out pointer.
    let read = unsafe { QueryUnbiasedInterruptTime(&mut ticks) };
    if read.as_bool() {
        ticks / 10_000
    } else {
        uptime() * 1000
    }
}

/// Windows' version, such as `10.0.26100`.
pub fn windows_version() -> String {
    let key = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
    let read = |name: &str| -> String {
        let k = key.as_ref().ok();
        k.and_then(|k| k.get_value(name).ok()).unwrap_or_default()
    };
    format!("10.0.{}", read("CurrentBuildNumber"))
}

/// When this PC was last started.
pub fn started() -> std::time::SystemTime {
    let now = std::time::SystemTime::now();
    now.checked_sub(std::time::Duration::from_secs(uptime()))
        .unwrap_or(now)
}

/// The same as text, RFC 3339.
pub fn booted_at() -> String {
    residue_core::time::rfc3339(started())
}

/// Whether Windows has started again since `at` and `up` were written down.
pub fn restarted_since(at: &str, up: Option<u64>) -> bool {
    use residue_core::time::{restarted, Boot};
    let now = booted_at();
    let now = Boot {
        at: &now,
        up: Some(uptime()),
    };
    restarted(Boot { at, up }, now)
}

fn image_path(pid: u32) -> Option<String> {
    let mut buf = vec![0u16; 32_768];
    let mut n = buf.len() as u32;
    // SAFETY: `n` holds the buffer's size.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
            .map(Handle)
            .ok()?;
        QueryFullProcessImageNameW(h.0, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n)
            .ok()?;
    }
    Some(String::from_utf16_lossy(&buf[..n as usize]))
}

/// The names Explorer cached for started programs, and the ones the
/// compatibility assistant looked at. Both name their values after the full path.
pub fn remembered() -> Vec<String> {
    const MUI: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache";
    const COMPAT: &str = r"Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Compatibility Assistant\Store";
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let mut out: Vec<String> = [MUI, COMPAT]
        .into_iter()
        .filter_map(|k| hkcu.open_subkey_with_flags(k, KEY_READ).ok())
        .flat_map(|k| {
            k.enum_values()
                .flatten()
                .map(|(n, _)| n)
                .collect::<Vec<_>>()
        })
        .filter_map(|n| program_in(&n))
        .collect();
    out.sort();
    out.dedup();
    out
}

/// `C:\Tools\a.exe.FriendlyAppName` as `C:\Tools\a.exe`.
fn program_in(value: &str) -> Option<String> {
    let end = value.to_ascii_lowercase().rfind(".exe")? + 4;
    let path = value.get(..end)?;
    residue_core::paths::is_judgeable(path).then(|| path.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_test_is_running() {
        let me = std::env::current_exe().unwrap();
        let me = me.to_string_lossy().to_lowercase();
        assert!(running().iter().any(|p| p.to_lowercase() == me));
    }

    #[test]
    fn value_names_hold_paths() {
        assert_eq!(
            program_in(r"D:\Tools\a.EXE.ApplicationCompany").as_deref(),
            Some(r"D:\Tools\a.EXE")
        );
        assert_eq!(program_in("LangID"), None);
        assert_eq!(program_in(r"\\server\x.exe.FriendlyAppName"), None);
    }
}
