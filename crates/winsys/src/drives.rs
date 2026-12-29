//! How a drive is connected.

use windows::core::HSTRING;
use windows::Win32::Foundation::{CloseHandle, ERROR_MORE_DATA, HANDLE};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Ioctl::*;
use windows::Win32::System::IO::DeviceIoControl;

/// Whether the drive can be gone tomorrow with all that is on it: a disk in a USB case, a
/// card, a file that is opened as a disk, or something that only looks like a disk. Windows
/// calls all of these fixed.
pub(crate) fn unplugs(letter: char) -> bool {
    !is_windows(letter) && comes_and_goes(bus_of(letter), || is_on_disks(letter))
}

/// `on_disks` is for a drive of which Windows doesn't say how it is connected: one that is on
/// several disks, or one that a program of its own makes up.
fn comes_and_goes(bus: Option<(STORAGE_BUS_TYPE, bool)>, on_disks: impl Fn() -> bool) -> bool {
    let away = [
        BusTypeUsb,
        BusType1394,
        BusTypeFileBackedVirtual,
        BusTypeVirtual,
    ];
    match bus {
        Some((bus, removable)) => removable || away.contains(&bus),
        None => !on_disks(),
    }
}

fn is_windows(letter: char) -> bool {
    let windows = crate::places::folder("SystemRoot");
    windows.is_some_and(|w| w.starts_with(letter.to_ascii_uppercase()))
}

/// Whether the disk is one that a person can carry to another PC. `false` when Windows
/// doesn't say, as for several disks that are one drive, and for the drive that Windows is on.
/// A card in a slot says itself that it can be taken out; the memory of a small laptop is
/// connected the same way and can't.
pub fn is_outside(letter: char) -> bool {
    let away = [BusTypeUsb, BusType1394];
    !is_windows(letter)
        && bus_of(letter).is_some_and(|(bus, removable)| removable || away.contains(&bus))
}

/// Asks a drive something, without the right to read or write in it.
fn ask<T>(letter: char, f: impl FnOnce(HANDLE) -> T) -> Option<T> {
    let drive = HSTRING::from(format!(r"\\.\{letter}:"));
    let all = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
    let (none, how) = (HANDLE::default(), FILE_FLAGS_AND_ATTRIBUTES(0));
    // SAFETY: a zero-terminated text, and the handle is closed once.
    unsafe {
        let h = CreateFileW(&drive, 0, all, None, OPEN_EXISTING, how, Some(none)).ok()?;
        let said = f(h);
        let _ = CloseHandle(h);
        Some(said)
    }
}

/// Whether Windows knows disks that the drive is on.
fn is_on_disks(letter: char) -> bool {
    let mut said = VOLUME_DISK_EXTENTS::default();
    let size = size_of::<VOLUME_DISK_EXTENTS>() as u32;
    let how = IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS;
    let answer = ask(letter, |h| {
        let out = Some((&raw mut said).cast());
        // SAFETY: a live handle, and an answer of the size that is passed.
        unsafe { DeviceIoControl(h, how, None, 0, out, size, None, None) }
    });
    match answer {
        Some(Ok(())) => said.NumberOfDiskExtents > 0,
        // There are more than one.
        Some(Err(e)) => e.code() == ERROR_MORE_DATA.to_hresult(),
        None => false,
    }
}

/// How the disk of a drive is connected, and whether its medium can be taken out.
fn bus_of(letter: char) -> Option<(STORAGE_BUS_TYPE, bool)> {
    let mut said = STORAGE_DEVICE_DESCRIPTOR::default();
    let answer = ask(letter, |h| {
        let ask = STORAGE_PROPERTY_QUERY {
            PropertyId: StorageDeviceProperty,
            QueryType: PropertyStandardQuery,
            ..Default::default()
        };
        // SAFETY: a live handle; the question and the answer have the size that is passed.
        unsafe {
            DeviceIoControl(
                h,
                IOCTL_STORAGE_QUERY_PROPERTY,
                Some((&raw const ask).cast()),
                size_of::<STORAGE_PROPERTY_QUERY>() as u32,
                Some((&raw mut said).cast()),
                size_of::<STORAGE_DEVICE_DESCRIPTOR>() as u32,
                None,
                None,
            )
        }
    });
    answer?.ok()?;
    Some((said.BusType, said.RemovableMedia != 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drives_that_can_be_gone_tomorrow() {
        let disks = || true;
        for away in [
            BusTypeUsb,
            BusType1394,
            BusTypeFileBackedVirtual,
            BusTypeVirtual,
        ] {
            assert!(comes_and_goes(Some((away, false)), disks), "{away:?}");
        }
        assert!(comes_and_goes(Some((BusTypeSd, true)), disks));
        for stays in [BusTypeNvme, BusTypeSata, BusTypeMmc, BusTypeSpaces] {
            assert!(!comes_and_goes(Some((stays, false)), disks), "{stays:?}");
        }
        // Several disks as one drive, and one that a program makes up.
        assert!(!comes_and_goes(None, || true));
        assert!(comes_and_goes(None, || false));
        let windows = crate::places::folder("SystemRoot").unwrap();
        let own = windows.chars().next().unwrap();
        assert!(!unplugs(own) && is_on_disks(own));
    }
}
