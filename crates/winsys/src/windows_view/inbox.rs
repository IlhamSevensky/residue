//! Makes one of Windows' own COM objects without going through the registry's merged view.
//!
//! `CoCreateInstance` looks a class up in `HKEY_CLASSES_ROOT`, which puts the person's
//! `HKCU\Software\Classes` over the machine's. In a Residue with an administrator's rights a
//! program of the person could register an in-box class there and have its library loaded. So
//! Residue reads the server only from `HKLM`, which only administrators can write, and asks
//! that library for the class itself. The library has to be one of Windows' own, in its own
//! folder, or Residue won't load it.

use windows::core::{s, Interface, GUID, HRESULT, PCWSTR};
use windows::Win32::Foundation::{E_NOINTERFACE, HMODULE};
use windows::Win32::System::Com::IClassFactory;
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use winreg::enums::*;
use winreg::RegKey;

use super::wide;

/// Makes the object of class `clsid`, as `CoCreateInstance(clsid, CLSCTX_INPROC_SERVER)` would,
/// but only from a library of Windows' own that `HKLM` names. COM has to be on for this thread.
pub fn create<T: Interface>(clsid: &GUID) -> windows::core::Result<T> {
    let dll = server(clsid).ok_or(E_NOINTERFACE)?;
    let w = wide(&dll);
    // SAFETY: a full path under System32 that `server` checked; LOAD_LIBRARY_SEARCH_SYSTEM32
    // keeps the library's own dependencies to System32 too.
    let module = unsafe { LoadLibraryExW(PCWSTR(w.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32)? };
    // The library stays loaded: Windows keeps its own in-box servers for the whole program.
    let factory = get_factory(module, clsid)?;
    // Ask the factory for the plain object, then for the interface: some in-box factories give
    // out only `IUnknown` and leave the rest to a query.
    // SAFETY: a live factory; it writes one live out pointer, which is turned into an object.
    let unknown: windows::core::IUnknown = unsafe {
        let mut out = std::ptr::null_mut();
        ((Interface::vtable(&factory)).CreateInstance)(
            Interface::as_raw(&factory),
            std::ptr::null_mut(),
            &windows::core::IUnknown::IID,
            &mut out,
        )
        .ok()?;
        windows::core::IUnknown::from_raw(out)
    };
    unknown.cast()
}

/// The class factory that the library offers for this class.
fn get_factory(module: HMODULE, clsid: &GUID) -> windows::core::Result<IClassFactory> {
    type GetClassObject =
        unsafe extern "system" fn(*const GUID, *const GUID, *mut *mut core::ffi::c_void) -> HRESULT;
    // SAFETY: a live module; the name is a static zero-terminated byte string.
    let proc = unsafe { GetProcAddress(module, s!("DllGetClassObject")) }.ok_or(E_NOINTERFACE)?;
    // SAFETY: every in-box COM server exports DllGetClassObject with this signature. It writes
    // one live out pointer of the class factory.
    unsafe {
        let get: GetClassObject = std::mem::transmute(proc);
        let mut out = std::ptr::null_mut();
        get(clsid, &IClassFactory::IID, &mut out).ok()?;
        Ok(IClassFactory::from_raw(out))
    }
}

/// A class id as the registry writes it: `{XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX}`.
fn braced(g: &GUID) -> String {
    let d = g.data4;
    format!(
        "{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
        g.data1, g.data2, g.data3, d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]
    )
}

/// The library that `HKLM` gives for a class's in-process server, as a full path that lies
/// inside System32. A bare name is read from System32; a path, once its `%SystemRoot%` and the
/// like are filled in, has to sit directly in System32. Taken only when the threading model
/// lets any thread use it. So a program of the person can neither name a library of its own nor
/// point at one outside Windows' own folder.
fn server(clsid: &GUID) -> Option<String> {
    let key = format!(r"SOFTWARE\Classes\CLSID\{}\InprocServer32", braced(clsid));
    let flags = KEY_READ | KEY_WOW64_64KEY;
    let k = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(&key, flags)
        .ok()?;
    let model: String = k.get_value("ThreadingModel").unwrap_or_default();
    if !["Apartment", "Both", "Free", "Neutral"]
        .iter()
        .any(|m| model.eq_ignore_ascii_case(m))
    {
        return None;
    }
    let dll: String = k.get_value("").ok()?;
    under_system32(dll.trim())
}

/// A library path that sits directly in System32, as a full path, or `None` for anything else.
/// Reads `%SystemRoot%` and `C:\Windows` from Windows, so no made-up value decides the folder.
fn under_system32(dll: &str) -> Option<String> {
    let root = std::env::var("SystemRoot").ok()?;
    let system32 = format!(r"{}\System32", root.trim_end_matches(['\\', '/']));
    // A bare file name is read from System32; anything else is a path to resolve.
    let full = if !dll.contains(['\\', '/', ':', '%']) {
        format!(r"{system32}\{dll}")
    } else {
        fill_in(dll, &root)
    };
    let low = full.to_lowercase();
    // No stepping out of the folder, and the file sits in System32 itself, not a child of it.
    if low.contains("..") || !low.ends_with(".dll") {
        return None;
    }
    let want = format!(r"{}\", system32.to_lowercase());
    let rest = low.strip_prefix(&want)?;
    (!rest.contains(['\\', '/'])).then_some(full)
}

/// Fills in `%SystemRoot%` and `%windir%` (either case) with what Windows reports; leaves any
/// other `%...%` as it is, so an unfilled variable can't slip the path check.
fn fill_in(path: &str, root: &str) -> String {
    let mut out = path.to_string();
    for name in ["%systemroot%", "%windir%"] {
        while let Some(at) = out.to_lowercase().find(name) {
            out.replace_range(at..at + name.len(), root);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{CoInitializeEx, IPersistFile, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};

    #[test]
    fn a_shell_link_comes_from_windows_own_library() {
        // SAFETY: COM for this thread.
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let link: IShellLinkW = create(&ShellLink).expect("ShellLink from the system");
        // It is the real one: it gives out the interfaces that a shortcut reader needs.
        let _file: IPersistFile = link.cast().expect("IPersistFile");
        // A made-up class is refused rather than looked up in the registry.
        let nothing =
            create::<IShellLinkW>(&GUID::from_u128(0x0bad_0bad_0bad_0bad_0bad_0bad_0bad_0bad));
        assert!(nothing.is_err());
    }

    #[test]
    fn only_a_system_library_is_taken() {
        let root = std::env::var("SystemRoot").expect("SystemRoot");
        let sys = format!(r"{}\System32", root.trim_end_matches(['\\', '/']));
        // A bare name, or a path (with or without a variable) that lands in System32, is taken.
        for good in [
            "windows.storage.dll".to_string(),
            format!(r"{sys}\windows.storage.dll"),
            r"%SystemRoot%\System32\windows.storage.dll".to_string(),
        ] {
            let got = under_system32(&good).expect(&good);
            assert!(got.to_lowercase().starts_with(&sys.to_lowercase()), "{got}");
        }
        // Another folder, a child of System32, a left-over variable, or a non-DLL is refused.
        for bad in [
            r"C:\eggs\x.dll".to_string(),
            format!(r"{sys}\sub\x.dll"),
            r"%TEMP%\x.dll".to_string(),
            r"..\x.dll".to_string(),
            "shell32".to_string(),
        ] {
            assert!(under_system32(&bad).is_none(), "{bad}");
        }
    }
}
