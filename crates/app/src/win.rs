//! Windows look and feel: Mica, dark title bar, the system's theme and
//! animation settings, and its own dialogs. Read-only apart from the app's own window.

use std::path::{Path, PathBuf};

use residue_text::tr;
use slint::ComponentHandle;

#[cfg(windows)]
mod ffi {
    use core::ffi::c_void;

    #[repr(C)]
    pub struct Margins {
        pub left: i32,
        pub right: i32,
        pub top: i32,
        pub bottom: i32,
    }

    #[repr(C)]
    pub struct OsVersionInfoW {
        pub size: u32,
        pub major: u32,
        pub minor: u32,
        pub build: u32,
        pub platform: u32,
        pub csd: [u16; 128],
    }

    #[link(name = "dwmapi")]
    extern "system" {
        pub fn DwmSetWindowAttribute(
            hwnd: isize,
            attr: u32,
            value: *const c_void,
            size: u32,
        ) -> i32;
        pub fn DwmExtendFrameIntoClientArea(hwnd: isize, margins: *const Margins) -> i32;
    }

    #[link(name = "user32")]
    extern "system" {
        pub fn SystemParametersInfoW(action: u32, param: u32, value: *mut c_void, ini: u32) -> i32;
    }

    #[link(name = "ntdll")]
    extern "system" {
        pub fn RtlGetVersion(info: *mut OsVersionInfoW) -> i32;
    }

    #[link(name = "advapi32")]
    extern "system" {
        pub fn RegGetValueW(
            key: isize,
            subkey: *const u16,
            value: *const u16,
            flags: u32,
            kind: *mut u32,
            data: *mut c_void,
            size: *mut u32,
        ) -> i32;
    }

    pub const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
    pub const DWMWA_SYSTEMBACKDROP_TYPE: u32 = 38;
    pub const DWMSBT_MAINWINDOW: u32 = 2; // Mica
    pub const SPI_GETCLIENTAREAANIMATION: u32 = 0x1042;
    pub const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as i32 as isize;
    pub const RRF_RT_REG_DWORD: u32 = 0x10;

    pub fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }
}

#[cfg(windows)]
pub fn hwnd<T: ComponentHandle>(app: &T) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = app.window().window_handle();
    match handle.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

/// Windows build number, 0 when unknown.
#[cfg(windows)]
pub fn build() -> u32 {
    // SAFETY: a plain structure of numbers, for which all zeros is a value.
    let mut v: ffi::OsVersionInfoW = unsafe { core::mem::zeroed() };
    v.size = core::mem::size_of::<ffi::OsVersionInfoW>() as u32;
    // SAFETY: `v` is a correctly sized OSVERSIONINFOW with its size set.
    unsafe {
        ffi::RtlGetVersion(&mut v);
    }
    v.build
}

#[cfg(not(windows))]
pub fn build() -> u32 {
    0
}

/// Mica needs Windows 11 22H2 (build 22621) or later.
pub fn mica_supported() -> bool {
    build() >= 22621
}

/// Applies Mica (when `mica`) and the title bar colour. Returns whether Windows
/// accepted Mica, so the window can fall back to its own fill.
#[cfg(windows)]
pub fn apply_effects<T: ComponentHandle>(app: &T, dark: bool, mica: bool) -> bool {
    use ffi::*;
    let Some(h) = hwnd(app) else { return false };
    let dark = dark as u32;
    // SAFETY: `h` is this app's own window; the values outlive each call.
    unsafe {
        DwmSetWindowAttribute(
            h,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const u32 as _,
            4,
        );
        if !mica {
            return false;
        }
        let m = Margins {
            left: -1,
            right: -1,
            top: -1,
            bottom: -1,
        };
        DwmExtendFrameIntoClientArea(h, &m);
        let backdrop = DWMSBT_MAINWINDOW;
        DwmSetWindowAttribute(
            h,
            DWMWA_SYSTEMBACKDROP_TYPE,
            &backdrop as *const u32 as _,
            4,
        ) == 0
    }
}

#[cfg(not(windows))]
pub fn apply_effects<T: ComponentHandle>(_app: &T, _dark: bool, _mica: bool) -> bool {
    false
}

/// "Animation effects" in Windows settings.
#[cfg(windows)]
pub fn animations_enabled() -> bool {
    let mut on: i32 = 1;
    // SAFETY: SPI_GETCLIENTAREAANIMATION writes one BOOL into `on`.
    let ok = unsafe {
        ffi::SystemParametersInfoW(
            ffi::SPI_GETCLIENTAREAANIMATION,
            0,
            &mut on as *mut i32 as _,
            0,
        )
    };
    ok == 0 || on != 0
}

#[cfg(not(windows))]
pub fn animations_enabled() -> bool {
    true
}

/// Whether apps should use the dark theme, as set in Windows.
#[cfg(windows)]
pub fn apps_use_dark() -> Option<bool> {
    use ffi::*;
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let name = wide("AppsUseLightTheme");
    let mut data: u32 = 1;
    let mut size: u32 = 4;
    // SAFETY: the strings are NUL-terminated and `data` holds one DWORD.
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            core::ptr::null_mut(),
            &mut data as *mut u32 as _,
            &mut size,
        )
    };
    (r == 0).then_some(data == 0)
}

#[cfg(not(windows))]
pub fn apps_use_dark() -> Option<bool> {
    std::env::var_os("RESIDUE_PREVIEW_LIGHT").map(|_| false)
}

/// One of Windows' own dialogs for a file or folder, and what it is for. Sent as text to
/// the Residue that shows it.
#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct Ask {
    title: String,
    /// Asks where to save, not what to open.
    save: bool,
    folders: bool,
    /// Shows only files like the second, such as `*.json`.
    only: Option<(String, String)>,
    /// Suggests a file name, and an extension for a name without one.
    named: Option<(String, String)>,
    /// Remembers the folder that was used last apart from other dialogs.
    remembered: bool,
    /// Starts in this folder: always, or only until another one was used.
    folder: Option<(PathBuf, bool)>,
}

impl Ask {
    /// Where to save. Starts in `folder` the first time; after that Windows remembers the
    /// folder last used.
    pub fn report(folder: &Path, name: &str) -> Self {
        Ask {
            title: tr!("Export report"),
            save: true,
            only: Some((tr!("JSON report (*.json)"), "*.json".into())),
            named: Some((name.into(), "json".into())),
            folder: Some((folder.into(), false)),
            ..Default::default()
        }
    }

    /// For a setup program or package. Starts in the folder that was used last.
    pub fn setup_file() -> Self {
        Ask {
            title: tr!("Choose the setup file"),
            only: Some((tr!("Setup files (*.exe, *.msi)"), "*.exe;*.msi".into())),
            remembered: true,
            ..Default::default()
        }
    }

    /// For a folder, starting near `from`.
    pub fn folder(title: &str, from: &Path) -> Self {
        let near = from.ancestors().find(|p| p.is_dir());
        Ask {
            title: title.into(),
            folders: true,
            folder: near.map(|p| (p.into(), true)),
            ..Default::default()
        }
    }

    /// `Ok(None)` when it is cancelled.
    #[cfg(windows)]
    pub fn show<T: ComponentHandle>(&self, app: &T) -> Result<Option<PathBuf>, String> {
        let owner = hwnd(app);
        let question = serde_json::to_string(self).unwrap_or_default();
        match crate::own::ask(&question, owner) {
            Ok(None) => Ok(dialog::show(self, owner)),
            Ok(Some(answer)) => Ok(serde_json::from_str(&answer).unwrap_or_default()),
            Err(e) => Err(crate::ui::said(&e)),
        }
    }

    #[cfg(not(windows))]
    pub fn show<T: ComponentHandle>(&self, _app: &T) -> Result<Option<PathBuf>, String> {
        Ok(Some(match (&self.folder, &self.named) {
            (Some((folder, _)), Some((name, _))) => folder.join(name),
            _ if self.folders => std::env::var("RESIDUE_PREVIEW_FOLDER")
                .unwrap_or(r"D:\Apps".into())
                .into(),
            _ => r"Harbor Sketch Setup.exe".into(),
        }))
    }
}

/// Shows a dialog for another Residue: its question and the answer as text.
#[cfg(windows)]
pub fn show_for_another(question: &str) -> String {
    let ask = serde_json::from_str::<Ask>(question).ok();
    let path = ask.and_then(|a| dialog::show(&a, None));
    serde_json::to_string(&path).unwrap_or_default()
}

#[cfg(windows)]
mod dialog {
    use std::path::PathBuf;

    use windows::core::{GUID, HSTRING, PCWSTR};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::*;

    use super::Ask;

    const SETUPS: GUID = GUID::from_u128(0x5b1e_0c3a_6f0d_4d27_9a52_31c7_8e44_a1f6);

    /// `None` when it is cancelled.
    pub fn show(ask: &Ask, owner: Option<isize>) -> Option<PathBuf> {
        let kind = match ask.save {
            true => &FileSaveDialog,
            false => &FileOpenDialog,
        };
        let options = match (ask.save, ask.folders) {
            (true, _) => FOS_OVERWRITEPROMPT,
            (_, true) => FOS_PICKFOLDERS,
            (_, false) => FOS_FILEMUSTEXIST,
        };
        // SAFETY: COM calls on this (UI) thread; every string and item lives until its call
        // returns, and the dialog copies them. The window is open. Windows allocates the
        // path, which is freed once.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let dialog: IFileDialog = CoCreateInstance(kind, None, CLSCTX_INPROC_SERVER).ok()?;
            let _ = dialog.SetTitle(&HSTRING::from(&ask.title));
            if let Ok(now) = dialog.GetOptions() {
                let _ = dialog.SetOptions(now | options | FOS_FORCEFILESYSTEM);
            }
            if let Some((name, pattern)) = &ask.only {
                let (name, pattern) = (HSTRING::from(name), HSTRING::from(pattern));
                let types = [COMDLG_FILTERSPEC {
                    pszName: PCWSTR(name.as_ptr()),
                    pszSpec: PCWSTR(pattern.as_ptr()),
                }];
                let _ = dialog.SetFileTypes(&types);
            }
            if let Some((name, extension)) = &ask.named {
                let _ = dialog.SetDefaultExtension(&HSTRING::from(extension));
                let _ = dialog.SetFileName(&HSTRING::from(name));
            }
            if ask.remembered {
                let _ = dialog.SetClientGuid(&SETUPS);
            }
            if let Some((folder, always)) = &ask.folder {
                let name = HSTRING::from(folder.as_os_str());
                if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&name, None) {
                    let _ = match always {
                        true => dialog.SetFolder(&item),
                        false => dialog.SetDefaultFolder(&item),
                    };
                }
            }
            // Err here is also how a cancel comes back.
            dialog.Show(owner.map(|h| HWND(h as _))).ok()?;
            let raw = dialog.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH);
            let raw = raw.ok()?;
            let path = raw.to_string().ok();
            CoTaskMemFree(Some(raw.0 as _));
            path.map(PathBuf::from)
        }
    }
}

/// Opens the folder in File Explorer with the file selected.
pub fn show_in_explorer(path: &Path) {
    #[cfg(windows)]
    let _ = crate::own::show_file(path);
    #[cfg(not(windows))]
    let _ = path;
}

/// Opens a folder in File Explorer.
pub fn open_folder(path: &Path) {
    if path.is_dir() {
        let _ = crate::own::open(&path.to_string_lossy());
    }
}

/// Opens one of Residue's own fixed links in the browser.
pub fn open_page(url: &'static str) {
    let _ = crate::own::open(url);
}

/// Year, month, day, hour and minute of a UTC time, on this PC's clock.
pub fn local_time(rfc3339: &str) -> Option<[u16; 5]> {
    let n = |a: usize, b: usize| rfc3339.get(a..b)?.parse::<u16>().ok();
    let utc = [n(0, 4)?, n(5, 7)?, n(8, 10)?, n(11, 13)?, n(14, 16)?];
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::SYSTEMTIME;
        use windows::Win32::System::Time::SystemTimeToTzSpecificLocalTime;
        let [year, month, day, hour, minute] = utc;
        let from = SYSTEMTIME {
            wYear: year,
            wMonth: month,
            wDay: day,
            wHour: hour,
            wMinute: minute,
            ..Default::default()
        };
        let mut to = SYSTEMTIME::default();
        // SAFETY: both structs are live; no zone means this PC's own.
        if unsafe { SystemTimeToTzSpecificLocalTime(None, &from, &mut to) }.is_ok() {
            return Some([to.wYear, to.wMonth, to.wDay, to.wHour, to.wMinute]);
        }
    }
    Some(utc)
}
