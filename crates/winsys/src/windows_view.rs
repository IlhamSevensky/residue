//! The Windows readers. Read-only.

use std::io;

use residue_core::model::{Hive, RegView};
use residue_core::system::*;
use windows::core::{PCWSTR, PWSTR};
use winreg::enums::*;
use winreg::RegKey;

const RUN_KEYS: [&str; 2] = [
    r"Software\Microsoft\Windows\CurrentVersion\Run",
    r"Software\Microsoft\Windows\CurrentVersion\RunOnce",
];
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
const SERVICES_KEY: &str = r"SYSTEM\CurrentControlSet\Services";

/// The real machine, read-only.
#[derive(Debug, Default)]
pub struct WindowsView;

impl WindowsView {
    pub fn new() -> Self {
        WindowsView
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The registry places to read, with the view flag. HKCU\Software is shared
/// between views on 64-bit Windows, so it is read once.
fn places() -> [(Hive, RegView, u32); 3] {
    [
        (Hive::LocalMachine, RegView::Native64, KEY_WOW64_64KEY),
        (Hive::LocalMachine, RegView::Wow32, KEY_WOW64_32KEY),
        (Hive::CurrentUser, RegView::Native64, KEY_WOW64_64KEY),
    ]
}

fn root(h: Hive) -> RegKey {
    match h {
        Hive::LocalMachine => RegKey::predef(HKEY_LOCAL_MACHINE),
        Hive::CurrentUser => RegKey::predef(HKEY_CURRENT_USER),
    }
}

/// Key path as it appears in regedit, so a person can find it.
fn shown_path(view: RegView, hive: Hive, path: &str) -> String {
    match (hive, view) {
        (Hive::LocalMachine, RegView::Wow32) => {
            path.replacen("Software\\", "SOFTWARE\\WOW6432Node\\", 1)
        }
        (Hive::LocalMachine, _) => path.replacen("Software\\", "SOFTWARE\\", 1),
        _ => path.to_string(),
    }
}

fn get_string(k: &RegKey, name: &str) -> String {
    k.get_value::<String, _>(name).unwrap_or_default()
}

fn get_u32(k: &RegKey, name: &str) -> u32 {
    k.get_value::<u32, _>(name).unwrap_or(0)
}

fn describe(e: &io::Error) -> String {
    match e.kind() {
        io::ErrorKind::PermissionDenied => "access denied".into(),
        _ => e.to_string(),
    }
}

impl SystemView for WindowsView {
    fn path_state(&self, path: &str) -> PathState {
        match std::fs::symlink_metadata(path) {
            Ok(_) => PathState::Exists,
            Err(e) if e.kind() == io::ErrorKind::NotFound => PathState::Missing,
            Err(_) => PathState::Unreadable,
        }
    }

    fn drive_kind(&self, path: &str) -> DriveKind {
        let Some(letter) = path.chars().next().filter(|c| c.is_ascii_alphabetic()) else {
            return DriveKind::Other;
        };
        let root = wide(&format!("{letter}:\\"));
        // SAFETY: `root` is a valid, NUL-terminated UTF-16 string that outlives the call.
        let t =
            unsafe { windows::Win32::Storage::FileSystem::GetDriveTypeW(PCWSTR(root.as_ptr())) };
        match t {
            3 => DriveKind::Fixed,     // DRIVE_FIXED
            2 => DriveKind::Removable, // DRIVE_REMOVABLE
            4 => DriveKind::Network,   // DRIVE_REMOTE
            1 => DriveKind::Absent,    // DRIVE_NO_ROOT_DIR
            _ => DriveKind::Other,
        }
    }

    fn env(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }

    fn run_values(&self) -> Result<Read<RunValue>, SourceError> {
        let mut out = Read::default();
        for (hive, view, flag) in places() {
            for key in RUN_KEYS {
                let k = match root(hive).open_subkey_with_flags(key, KEY_READ | flag) {
                    Ok(k) => k,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                    Err(e) => {
                        out.errors
                            .push(format!("{}\\{key}: {}", hive.short(), describe(&e)));
                        continue;
                    }
                };
                for v in k.enum_values() {
                    match v {
                        Ok((name, value)) => {
                            let Ok(command) =
                                <String as winreg::types::FromRegValue>::from_reg_value(&value)
                            else {
                                continue;
                            };
                            out.items.push(RunValue {
                                hive,
                                view,
                                key: shown_path(view, hive, key),
                                name,
                                command,
                            });
                        }
                        Err(e) => {
                            out.errors
                                .push(format!("{}\\{key}: {}", hive.short(), describe(&e)))
                        }
                    }
                }
            }
        }
        Ok(out)
    }

    fn uninstall_entries(&self) -> Result<Read<UninstallEntry>, SourceError> {
        let mut out = Read::default();
        let mut opened_any = false;
        for (hive, view, flag) in places() {
            let base = match root(hive).open_subkey_with_flags(UNINSTALL_KEY, KEY_READ | flag) {
                Ok(k) => k,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => {
                    out.errors.push(format!(
                        "{}\\{UNINSTALL_KEY}: {}",
                        hive.short(),
                        describe(&e)
                    ));
                    continue;
                }
            };
            opened_any = true;
            for name in base.enum_keys() {
                let name = match name {
                    Ok(n) => n,
                    Err(e) => {
                        out.errors.push(describe(&e));
                        continue;
                    }
                };
                let k = match base.open_subkey_with_flags(&name, KEY_READ | flag) {
                    Ok(k) => k,
                    Err(e) => {
                        out.errors.push(format!("{name}: {}", describe(&e)));
                        continue;
                    }
                };
                let release_type = get_string(&k, "ReleaseType").to_lowercase();
                out.items.push(UninstallEntry {
                    hive: Some(hive),
                    view: Some(view),
                    key: shown_path(view, hive, &format!(r"{UNINSTALL_KEY}\{name}")),
                    key_name: name.clone(),
                    display_name: get_string(&k, "DisplayName"),
                    publisher: get_string(&k, "Publisher"),
                    install_location: get_string(&k, "InstallLocation"),
                    uninstall_string: get_string(&k, "UninstallString"),
                    quiet_uninstall_string: get_string(&k, "QuietUninstallString"),
                    windows_installer: get_u32(&k, "WindowsInstaller") == 1,
                    system_component: get_u32(&k, "SystemComponent") == 1,
                    is_update: !get_string(&k, "ParentKeyName").is_empty()
                        || release_type.contains("update")
                        || release_type.contains("hotfix"),
                });
            }
        }
        // An empty list must never read as "nothing installed".
        if !opened_any {
            return Err(SourceError::new("no Uninstall key could be opened"));
        }
        Ok(out)
    }

    fn services(&self) -> Result<Read<ServiceEntry>, SourceError> {
        let base = RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey_with_flags(SERVICES_KEY, KEY_READ)
            .map_err(|e| SourceError::new(describe(&e)))?;
        let mut out = Read::default();
        for name in base.enum_keys() {
            let Ok(name) = name else { continue };
            let k = match base.open_subkey_with_flags(&name, KEY_READ) {
                Ok(k) => k,
                Err(e) => {
                    out.errors.push(format!("{name}: {}", describe(&e)));
                    continue;
                }
            };
            let Ok(kind) = k.get_value::<u32, _>("Type") else {
                continue;
            };
            let image_path = get_string(&k, "ImagePath");
            if image_path.is_empty() {
                continue;
            }
            let service_dll = k
                .open_subkey_with_flags("Parameters", KEY_READ)
                .ok()
                .map(|p| get_string(&p, "ServiceDll"))
                .unwrap_or_default();
            out.items.push(ServiceEntry {
                name: name.clone(),
                display_name: get_string(&k, "DisplayName"),
                image_path: image_path.trim_start_matches(r"\??\").to_string(),
                service_dll,
                // SERVICE_KERNEL_DRIVER 1, FILE_SYSTEM_DRIVER 2, ADAPTER 4, RECOGNIZER_DRIVER 8
                is_driver: kind & 0x0F != 0,
            });
        }
        Ok(out)
    }

    fn msi_product_codes(&self) -> Result<Vec<String>, SourceError> {
        use windows::Win32::System::ApplicationInstallationAndServicing::MsiEnumProductsW;
        let mut out = Vec::new();
        let mut index = 0u32;
        loop {
            let mut buf = [0u16; 39];
            // SAFETY: the buffer holds 39 UTF-16 units, the size a product code needs.
            let r = unsafe { MsiEnumProductsW(index, PWSTR(buf.as_mut_ptr())) };
            match r {
                0 => {
                    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                    out.push(String::from_utf16_lossy(&buf[..len]).to_uppercase());
                    index += 1;
                }
                259 => break, // ERROR_NO_MORE_ITEMS
                e => return Err(SourceError::new(format!("Windows Installer error {e}"))),
            }
        }
        Ok(out)
    }

    fn os_description(&self) -> String {
        let k = RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
        let Ok(k) = k else { return "Windows".into() };
        let build: u32 = get_string(&k, "CurrentBuildNumber").parse().unwrap_or(0);
        let display = get_string(&k, "DisplayVersion");
        let name = if build >= 22000 {
            "Windows 11"
        } else {
            "Windows 10"
        };
        if display.is_empty() {
            format!("{name} (build {build})")
        } else {
            format!("{name} {display} (build {build})")
        }
    }

    fn is_elevated(&self) -> bool {
        use windows::Win32::Foundation::{CloseHandle, HANDLE};
        use windows::Win32::Security::{
            GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
        };
        use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
        let mut token = HANDLE::default();
        // SAFETY: standard token query on our own process; the handle is closed below.
        unsafe {
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
                return false;
            }
            let mut elevation = TOKEN_ELEVATION::default();
            let mut len = 0u32;
            let ok = GetTokenInformation(
                token,
                TokenElevation,
                Some(&mut elevation as *mut _ as *mut core::ffi::c_void),
                core::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut len,
            )
            .is_ok();
            let _ = CloseHandle(token);
            ok && elevation.TokenIsElevated != 0
        }
    }
}
