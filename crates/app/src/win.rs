//! Windows look and feel: Mica, dark title bar, the system's theme and
//! animation settings, and relaunching as administrator. Read-only apart from
//! the app's own window.

use crate::MainWindow;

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

    #[link(name = "shell32")]
    extern "system" {
        pub fn ShellExecuteW(
            hwnd: isize,
            op: *const u16,
            file: *const u16,
            params: *const u16,
            dir: *const u16,
            show: i32,
        ) -> isize;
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
    pub const SW_SHOWNORMAL: i32 = 1;

    pub fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }
}

#[cfg(windows)]
fn hwnd(app: &MainWindow) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use slint::ComponentHandle;
    let handle = app.window().window_handle();
    match handle.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

/// Windows build number, 0 when unknown.
#[cfg(windows)]
pub fn build() -> u32 {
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
pub fn apply_effects(app: &MainWindow, dark: bool, mica: bool) -> bool {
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
pub fn apply_effects(_app: &MainWindow, _dark: bool, _mica: bool) -> bool {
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

/// Starts this program again as administrator (Windows asks first). Returns
/// whether it started, so this instance can close.
#[cfg(windows)]
pub fn relaunch_as_admin() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let op = ffi::wide("runas");
    let file = ffi::wide(&exe.to_string_lossy());
    // SAFETY: all strings are NUL-terminated and live through the call.
    let r = unsafe {
        ffi::ShellExecuteW(
            0,
            op.as_ptr(),
            file.as_ptr(),
            core::ptr::null(),
            core::ptr::null(),
            ffi::SW_SHOWNORMAL,
        )
    };
    r > 32
}

#[cfg(not(windows))]
pub fn relaunch_as_admin() -> bool {
    false
}

/// Asks where to save, with Windows' own Save As dialog. Starts in `folder`
/// the first time; after that Windows remembers the folder last used. Returns
/// None when the dialog is cancelled.
#[cfg(windows)]
pub fn ask_save_path(
    app: &MainWindow,
    folder: &std::path::Path,
    name: &str,
) -> Option<std::path::PathBuf> {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::*;
    let owner = hwnd(app).map(|h| HWND(h as _));
    // SAFETY: COM calls on this (UI) thread; every string outlives its call.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let dialog: IFileSaveDialog =
            CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let json = HSTRING::from("JSON report (*.json)");
        let pattern = HSTRING::from("*.json");
        let types = [COMDLG_FILTERSPEC {
            pszName: PCWSTR(json.as_ptr()),
            pszSpec: PCWSTR(pattern.as_ptr()),
        }];
        let _ = dialog.SetFileTypes(&types);
        let _ = dialog.SetDefaultExtension(&HSTRING::from("json"));
        let _ = dialog.SetFileName(&HSTRING::from(name));
        let _ = dialog.SetTitle(&HSTRING::from("Export report"));
        if let Ok(opts) = dialog.GetOptions() {
            let _ = dialog.SetOptions(opts | FOS_OVERWRITEPROMPT | FOS_FORCEFILESYSTEM);
        }
        if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(
            &HSTRING::from(folder.as_os_str()),
            None,
        ) {
            let _ = dialog.SetDefaultFolder(&item);
        }
        // Err here is also how a cancel comes back.
        dialog.Show(owner).ok()?;
        let item = dialog.GetResult().ok()?;
        let raw = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = raw.to_string().ok();
        CoTaskMemFree(Some(raw.0 as _));
        path.map(std::path::PathBuf::from)
    }
}

#[cfg(not(windows))]
pub fn ask_save_path(
    _app: &MainWindow,
    folder: &std::path::Path,
    name: &str,
) -> Option<std::path::PathBuf> {
    Some(folder.join(name))
}

/// Asks for a setup program or package, with Windows' own Open dialog, which
/// starts in the folder that was used last. None when it is cancelled.
#[cfg(windows)]
pub fn ask_setup_file(app: &MainWindow) -> Option<std::path::PathBuf> {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::*;
    let owner = hwnd(app).map(|h| HWND(h as _));
    // SAFETY: COM calls on this (UI) thread; every string outlives its call.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let name = HSTRING::from("Setup files (*.exe, *.msi)");
        let pattern = HSTRING::from("*.exe;*.msi");
        let types = [COMDLG_FILTERSPEC {
            pszName: PCWSTR(name.as_ptr()),
            pszSpec: PCWSTR(pattern.as_ptr()),
        }];
        let _ = dialog.SetFileTypes(&types);
        let _ = dialog.SetTitle(&HSTRING::from("Choose the setup file"));
        // A folder of its own memory, apart from where reports are saved.
        let _ = dialog.SetClientGuid(&windows::core::GUID::from_u128(
            0x5b1e_0c3a_6f0d_4d27_9a52_31c7_8e44_a1f6,
        ));
        if let Ok(opts) = dialog.GetOptions() {
            let _ = dialog.SetOptions(opts | FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM);
        }
        dialog.Show(owner).ok()?;
        let item = dialog.GetResult().ok()?;
        let raw = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = raw.to_string().ok();
        CoTaskMemFree(Some(raw.0 as _));
        path.map(std::path::PathBuf::from)
    }
}

#[cfg(not(windows))]
pub fn ask_setup_file(_app: &MainWindow) -> Option<std::path::PathBuf> {
    Some(r"Harbor Sketch Setup.exe".into())
}

/// Opens the folder in File Explorer with the file selected. Goes through the
/// shell, not `explorer /select,...`: a path with a space (such as
/// "Residue Staging") made that argument unreadable and Explorer opened
/// Documents instead.
pub fn show_in_explorer(path: &std::path::Path) {
    #[cfg(windows)]
    {
        use windows::core::HSTRING;
        use windows::Win32::System::Com::*;
        use windows::Win32::UI::Shell::Common::ITEMIDLIST;
        use windows::Win32::UI::Shell::*;
        // SAFETY: the item list comes from the shell and is freed once used.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
            if SHParseDisplayName(&HSTRING::from(path.as_os_str()), None, &mut pidl, 0, None)
                .is_ok()
                && !pidl.is_null()
            {
                let _ = SHOpenFolderAndSelectItems(pidl, None, 0);
                ILFree(Some(pidl));
            }
        }
    }
    #[cfg(not(windows))]
    let _ = path;
}

/// Opens a folder in File Explorer.
pub fn open_folder(path: &std::path::Path) {
    #[cfg(windows)]
    if path.is_dir() {
        let (verb, path) = (ffi::wide("explore"), ffi::wide(&path.to_string_lossy()));
        // SAFETY: both strings are zero-terminated and outlive the call.
        unsafe {
            ffi::ShellExecuteW(
                0,
                verb.as_ptr(),
                path.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                ffi::SW_SHOWNORMAL,
            );
        }
    }
    #[cfg(not(windows))]
    let _ = path;
}

/// Opens one of Residue's own fixed links in the browser.
pub fn open_page(url: &'static str) {
    #[cfg(windows)]
    {
        let (verb, url) = (ffi::wide("open"), ffi::wide(url));
        // SAFETY: both strings are zero-terminated and outlive the call.
        unsafe {
            ffi::ShellExecuteW(
                0,
                verb.as_ptr(),
                url.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                ffi::SW_SHOWNORMAL,
            );
        }
    }
    #[cfg(not(windows))]
    let _ = url;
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
