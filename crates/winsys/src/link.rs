//! What a shortcut file says, asked from Windows' own reader.
//!
//! That reader loads other parts of Windows by the names that the person's registrations give
//! them, unless the program has more rights than the person's others and doesn't give them up
//! on the way. So the file is read with the rights that the thread has, and what is in it is
//! looked at with the program's own.

use windows::core::{Interface, PCWSTR, PWSTR};
use windows::Win32::Foundation::{E_FAIL, HGLOBAL};
use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
use windows::Win32::System::Com::{IPersistStream, STREAM_SEEK_SET};
use windows::Win32::UI::Shell::IShellLinkW;
use windows::Win32::UI::Shell::ShellLink;

/// More than any shortcut has.
const LONGEST: u64 = 4 << 20;

/// The file, read with the rights of this thread.
pub fn bytes_of(link: &std::path::Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut out = Vec::new();
    let file = std::fs::File::open(link)?;
    file.take(LONGEST + 1).read_to_end(&mut out)?;
    match out.len() as u64 > LONGEST {
        true => Err(std::io::ErrorKind::FileTooLarge.into()),
        false => Ok(out),
    }
}

/// Asks Windows about a shortcut with this in it. COM has to be on for this thread.
pub fn ask<T>(
    bytes: &[u8],
    f: impl FnOnce(&IShellLinkW) -> windows::core::Result<T>,
) -> windows::core::Result<T> {
    crate::own_rights(|| {
        // SAFETY: calls on objects that live until the end; `bytes` outlives its call, which
        // reads as many as it is told.
        unsafe {
            let link: IShellLinkW = crate::windows_view::inbox::create(&ShellLink)?;
            let all = CreateStreamOnHGlobal(HGLOBAL::default(), true)?;
            let mut written = 0;
            let size = bytes.len() as u32;
            all.Write(bytes.as_ptr().cast(), size, Some(&mut written))
                .ok()?;
            if written != size {
                return Err(E_FAIL.into());
            }
            all.Seek(0, STREAM_SEEK_SET, None)?;
            link.cast::<IPersistStream>()?.Load(&all)?;
            f(&link)
        }
    })
}

/// The product that Windows Installer starts for a shortcut, by its code. Other shortcuts
/// have none.
pub fn product_of(link: &[u8]) -> Option<String> {
    /// The size of the part with it, and what Windows calls that part.
    const HEAD: [u8; 8] = [0x14, 3, 0, 0, 6, 0, 0, 0xa0];
    const HAS_PRODUCT: u8 = 0x10;
    // It comes twice, first with one byte for a letter.
    const SKIPPED: usize = HEAD.len() + 260;
    windows::core::link!("msi.dll" "system" fn MsiDecomposeDescriptorW(descriptor: PCWSTR, product: PWSTR, feature: PWSTR, component: PWSTR, rest: *mut u32) -> u32);
    if link.get(21)? & HAS_PRODUCT == 0 {
        return None;
    }
    let at = link.windows(HEAD.len()).position(|w| w == HEAD)?;
    let text = link.get(at + SKIPPED..at + SKIPPED + 520)?;
    let units = text.as_chunks::<2>().0.iter();
    let mut text: Vec<u16> = units.map(|b| u16::from_le_bytes(*b)).collect();
    text.push(0);
    let mut product = [0u16; 39];
    let mut feature = [0u16; 39];
    let mut component = [0u16; 39];
    // SAFETY: the text ends with a zero, and the buffers have the documented sizes.
    let said = unsafe {
        MsiDecomposeDescriptorW(
            PCWSTR(text.as_ptr()),
            PWSTR(product.as_mut_ptr()),
            PWSTR(feature.as_mut_ptr()),
            PWSTR(component.as_mut_ptr()),
            std::ptr::null_mut(),
        )
    };
    let code = String::from_utf16_lossy(product.split(|c| *c == 0).next()?);
    (said == 0 && !code.is_empty()).then_some(code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::ApplicationInstallationAndServicing::MsiGetShortcutTargetW;
    use windows::Win32::System::Com::{CoInitializeEx, IPersistFile, COINIT_APARTMENTTHREADED};

    /// `code` the way it is in a shortcut.
    fn in_short(code: &str) -> String {
        const LETTERS: &[u8] =
            b"!$%&'()*+,-.0123456789=?@ABCDEFGHIJKLMNOPQRSTUVWXYZ[]^_`abcdefghijklmnopqrstuvwxyz{}~";
        let id = windows::core::GUID::try_from(code.trim_matches(['{', '}'])).unwrap();
        let two = u32::from(id.data3) << 16 | u32::from(id.data2);
        let [a, b] =
            [&id.data4[..4], &id.data4[4..]].map(|b| u32::from_le_bytes(b.try_into().unwrap()));
        let mut out = String::new();
        for mut part in [id.data1, two, a, b] {
            for _ in 0..5 {
                out.push(LETTERS[(part % 85) as usize].into());
                part /= 85;
            }
        }
        out
    }

    #[test]
    fn a_shortcut_says_the_same_from_memory() {
        let dir = std::env::temp_dir().join(format!("residue-link-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let at = dir.join("Zephyr.lnk");
        let name = crate::windows_view::wide(&at.to_string_lossy());
        let target = r"C:\Windows\System32\notepad.exe";
        let code = "{23170F69-40C1-2702-0938-000001000000}";
        // SAFETY: calls on live objects; every text ends with a zero.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let link: IShellLinkW = crate::windows_view::inbox::create(&ShellLink).unwrap();
            link.SetPath(PCWSTR(crate::windows_view::wide(target).as_ptr()))
                .unwrap();
            let file: IPersistFile = link.cast().unwrap();
            file.Save(PCWSTR(name.as_ptr()), true).unwrap();
        }
        let path_in = |link: &IShellLinkW| {
            let mut buf = [0u16; 300];
            // SAFETY: a live object and a buffer of its own size.
            unsafe { link.GetPath(&mut buf, std::ptr::null_mut(), 0) }?;
            Ok(String::from_utf16_lossy(
                buf.split(|c| *c == 0).next().unwrap(),
            ))
        };
        let bytes = bytes_of(&at).unwrap();
        assert_eq!(
            ask(&bytes, path_in).unwrap().to_lowercase(),
            target.to_lowercase()
        );
        assert_eq!(product_of(&bytes), None);
        // The same with a product, as Windows Installer writes it.
        let text = format!("{}Main>{}", in_short(code), in_short(code));
        let mut part = vec![0x14, 3, 0, 0, 6, 0, 0, 0xa0];
        part.extend(text.bytes().chain(std::iter::repeat(0)).take(260));
        let wide: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        part.extend(wide.into_iter().chain(std::iter::repeat(0)).take(520));
        let mut other = bytes[..bytes.len() - 4].to_vec();
        other[21] |= 0x10;
        other.extend(part);
        other.extend([0; 4]);
        std::fs::write(&at, &other).unwrap();
        assert_eq!(product_of(&other).as_deref(), Some(code));
        let mut said = [0u16; 39];
        // SAFETY: the name ends with a zero, and the buffer has the documented size.
        let r = unsafe {
            MsiGetShortcutTargetW(
                PCWSTR(name.as_ptr()),
                Some(PWSTR(said.as_mut_ptr())),
                None,
                None,
            )
        };
        assert_eq!(
            (r, String::from_utf16_lossy(&said[..38])),
            (0, code.to_string())
        );
        assert!(ask(b"no shortcut", path_in).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
