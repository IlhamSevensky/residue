//! Store apps of the current user, and the files Windows Installer keeps track
//! of. Read-only.

use crate::Listed;
use residue_core::paths::{expand_env, is_judgeable, is_within};
use residue_core::system::{SourceError, StorePackage};
use windows::core::HSTRING;
use windows::ApplicationModel::{Package, PackageSignatureKind};
use windows::Management::Deployment::PackageManager;
use winreg::enums::*;
use winreg::types::FromRegValue;
use winreg::RegKey;

pub fn packages() -> Result<Vec<StorePackage>, SourceError> {
    let list = || -> windows::core::Result<Vec<StorePackage>> {
        // An empty account id means the current user, which needs no administrator.
        let all = PackageManager::new()?.FindPackagesByUserSecurityId(&HSTRING::new())?;
        // A package whose details can't be read is not dropped: a short list would weaken the
        // "a Store app still has this" protection while the scan still counted the list whole.
        // The whole read fails instead, so the scan treats the Store list as unknown.
        all.into_iter().map(|p| read(&p)).collect()
    };
    crate::own_rights(list).map_err(|e| SourceError::new(e.message().to_string()))
}

fn read(p: &Package) -> windows::core::Result<StorePackage> {
    let id = p.Id()?;
    let v = id.Version()?;
    let plain = id.Name()?.to_string_lossy();
    // Without its resources a package only has a name like ms-resource:AppName.
    let text = |r: windows::core::Result<HSTRING>| {
        r.map(|s| s.to_string_lossy())
            .ok()
            .filter(|s| !s.trim().is_empty() && !s.starts_with("ms-resource"))
    };
    Ok(StorePackage {
        family: id.FamilyName()?.to_string_lossy(),
        full_name: id.FullName()?.to_string_lossy(),
        name: text(p.DisplayName()).unwrap_or(plain),
        publisher: text(p.PublisherDisplayName()).unwrap_or_default(),
        version: format!("{}.{}.{}.{}", v.Major, v.Minor, v.Build, v.Revision),
        installed_on: p.InstalledDate().ok().and_then(|d| day(d.universal_time)),
        is_framework: p.IsFramework().unwrap_or(false) || p.IsResourcePackage().unwrap_or(false),
        external: p
            .EffectiveExternalPath()
            .ok()
            .map(|s| s.to_string_lossy())
            .filter(|s| !s.trim().is_empty()),
        // Unknown is treated as part of Windows, which is never uninstalled.
        is_system: p
            .SignatureKind()
            .map_or(true, |k| k == PackageSignatureKind::System),
    })
}

/// Windows time (100 ns since 1601) as `YYYY-MM-DD`.
fn day(ticks: i64) -> Option<String> {
    let secs = u64::try_from(ticks / 10_000_000 - 11_644_473_600).ok()?;
    let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);
    Some(residue_core::time::rfc3339(t).chars().take(10).collect())
}

const USER_DATA: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Installer\UserData";

/// The products that Windows Installer has for one person only, whoever that is, as far as
/// they can be seen.
pub fn msi_products_of_people() -> Option<Vec<String>> {
    const EVERYONE: &str = "S-1-5-18";
    let flags = KEY_READ | KEY_WOW64_64KEY;
    let users = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(USER_DATA, flags)
        .ok()?;
    let people = users.keys().map(|sid| {
        let Ok(sid) = sid else {
            return Person::Unreadable;
        };
        if sid == EVERYONE {
            return Person::NoProducts;
        }
        match users.open_subkey_with_flags(format!(r"{sid}\Products"), flags) {
            Ok(key) => Person::Products(key.keys().collect()),
            // No `Products` key means this person has no installer products, which is not a
            // failure. Any other error means the list could be short.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Person::NoProducts,
            Err(_) => Person::Unreadable,
        }
    });
    fold_people(people)
}

/// One person's Windows Installer products, as read from their `UserData` subkey.
enum Person {
    /// No `Products` key: this person has no installer products.
    NoProducts,
    /// The key could not be read, so this person's products are unknown.
    Unreadable,
    /// The product keys under this person (each a read that may itself have failed).
    Products(Vec<std::io::Result<String>>),
}

/// Fold each person's products into one list, or `None` if any part could not be read. A short
/// list would make a product that is still installed look unregistered, so a read that is not
/// complete is reported as unknown rather than as complete-but-short.
fn fold_people(people: impl IntoIterator<Item = Person>) -> Option<Vec<String>> {
    let mut out = Vec::new();
    for person in people {
        match person {
            Person::NoProducts => {}
            Person::Unreadable => return None,
            Person::Products(keys) => {
                for key in keys {
                    if let Some(code) = crate::unpack_code(&key.ok()?) {
                        out.push(code);
                    }
                }
            }
        }
    }
    Some(out)
}

/// The key files of a product's components. Windows Installer has a call for
/// this too, but it goes through every component of every product for each one.
pub fn msi_files(code: &str) -> Vec<String> {
    let Some(product) = packed(code) else {
        return Vec::new();
    };
    each_component(&|k, out| {
        let file = k.get_value::<String, _>(&product).ok();
        out.extend(file.and_then(|f| key_file(&f)));
    })
}

/// The key files in these folders, each with the code of its product.
pub fn msi_files_in(folders: &[String]) -> Vec<(String, String)> {
    msi_files_where(&|file| folders.iter().any(|d| is_within(file, d)))
}

/// The key files of every product that `wanted` says yes to, each with the code of its product.
pub fn msi_files_where(wanted: &(dyn Fn(&str) -> bool + Sync)) -> Vec<(String, String)> {
    each_component(&|k, out| {
        for (name, value) in k.values().flatten() {
            let file = String::from_reg_value(&value).ok();
            let Some(file) = file.and_then(|f| key_file(&f)) else {
                continue;
            };
            if wanted(&file) {
                out.extend(crate::unpack_code(&name).map(|code| (code, file)));
            }
        }
    })
}

/// The files that Windows loads into every program that uses the network, for apps that added
/// themselves there. Without one of them nothing on this PC reaches the network.
pub fn network_parts() -> Vec<String> {
    const LIST: &str = r"SYSTEM\CurrentControlSet\Services\WinSock2\Parameters";
    let mut out = Vec::new();
    let list = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(LIST, KEY_READ);
    let Ok(list) = list else {
        return out;
    };
    for (catalog, value) in [
        ("Protocol_Catalog9", "PackedCatalogItem"),
        ("NameSpace_Catalog5", "LibraryPath"),
    ] {
        for entries in ["Catalog_Entries", "Catalog_Entries64"] {
            let Ok(all) = list.open_subkey_with_flags(format!(r"{catalog}\{entries}"), KEY_READ)
            else {
                continue;
            };
            for name in all.keys().flatten() {
                let one = all.open_subkey_with_flags(&name, KEY_READ);
                let Ok(v) = one.and_then(|k| k.get_raw_value(value)) else {
                    continue;
                };
                let path = match v.vtype {
                    // One byte for each letter, and other data after a zero.
                    RegType::REG_BINARY => {
                        let end = v.bytes.iter().position(|b| *b == 0);
                        String::from_utf8_lossy(&v.bytes[..end.unwrap_or(0)]).into_owned()
                    }
                    _ => String::from_reg_value(&v).unwrap_or_default(),
                };
                let path = expand_env(&path, &crate::places::variable_for_all);
                if is_judgeable(&path) && !out.contains(&path) {
                    out.push(path);
                }
            }
        }
    }
    out
}

/// What `look` finds in the components of every product. A PC can have tens of thousands of
/// them, so a few threads share them.
fn each_component<T: Send>(look: &(dyn Fn(&RegKey, &mut Vec<T>) + Sync)) -> Vec<T> {
    const THREADS: usize = 4;
    let flags = KEY_READ | KEY_WOW64_64KEY;
    let users = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(USER_DATA, flags);
    let Ok(users) = users else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for sid in users.keys().flatten() {
        let open = || users.open_subkey_with_flags(format!(r"{sid}\Components"), flags);
        let Ok(all) = open() else {
            continue;
        };
        let names: Vec<String> = all.keys().flatten().collect();
        let shares = names.chunks(names.len().div_ceil(THREADS).max(1));
        // A key can't be used by two threads at once.
        let shares: Vec<_> = shares.filter_map(|n| Some((open().ok()?, n))).collect();
        std::thread::scope(|s| {
            let work = |(all, names): (RegKey, &[String])| {
                let mut out = Vec::new();
                for c in names {
                    if let Ok(k) = all.open_subkey_with_flags(c, flags) {
                        look(&k, &mut out);
                    }
                }
                out
            };
            let all: Vec<_> = shares
                .into_iter()
                .map(|x| s.spawn(move || work(x)))
                .collect();
            for t in all {
                out.extend(t.join().expect("reading the registry doesn't stop"));
            }
        });
    }
    out
}

/// A file is `C:\...`, or `C?\...` when it is shared; `02:\...` is a registry key.
fn key_file(value: &str) -> Option<String> {
    let file = value.replacen('?', ":", 1);
    is_judgeable(&file).then_some(file)
}

/// `{23170F69-40C1-2702-0938-000001000000}` as `96F071321C0420729083000010000000`,
/// the form Windows Installer uses in its own keys.
fn packed(code: &str) -> Option<String> {
    let hex: Vec<char> = code
        .trim_matches(['{', '}'])
        .chars()
        .filter(|c| *c != '-')
        .collect();
    if hex.len() != 32 || !hex.iter().all(char::is_ascii_hexdigit) {
        return None;
    }
    let mut out = String::new();
    for r in [0..8, 8..12, 12..16] {
        out.extend(hex[r].iter().rev());
    }
    for pair in hex[16..].chunks(2) {
        out.extend(pair.iter().rev());
    }
    // All zeros stands for "never remove this part", not for a product.
    (!out.chars().all(|c| c == '0')).then(|| out.to_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_codes() {
        assert_eq!(
            packed("{23170F69-40C1-2702-0938-000001000000}").as_deref(),
            Some("96F071321C0420729083000010000000")
        );
        assert_eq!(packed("{23170F69}"), None);
        assert_eq!(packed("{00000000-0000-0000-0000-000000000000}"), None);
    }

    #[test]
    fn days() {
        // 2026-12-26 00:00 UTC
        let secs = 1_798_243_200_i64;
        assert_eq!(
            day((secs + 11_644_473_600) * 10_000_000).as_deref(),
            Some("2026-12-26")
        );
        assert_eq!(day(0), None);
    }

    #[test]
    fn a_person_we_cannot_read_leaves_the_product_list_unknown() {
        let packed = "0123456789ABCDEF0123456789ABCDEF";
        let code = crate::unpack_code(packed).unwrap();
        let read = || Person::Products(vec![Ok(packed.to_string())]);
        // When every person reads, the codes come back.
        assert_eq!(
            fold_people([read(), Person::NoProducts]),
            Some(vec![code.clone()])
        );
        // A person whose products could not be read makes the whole list unknown, so a product
        // that is still installed cannot be made to look unregistered.
        assert_eq!(fold_people([read(), Person::Unreadable]), None);
        // A single product key that could not be read is the same.
        let half = Person::Products(vec![
            Ok(packed.to_string()),
            Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied)),
        ]);
        assert_eq!(fold_people([half]), None);
        // No products for anyone is an empty list, not a failure.
        assert_eq!(
            fold_people([Person::NoProducts, Person::NoProducts]),
            Some(vec![])
        );
        // A product key that is not a packed code is skipped, not a failure.
        assert_eq!(
            fold_people([Person::Products(vec![Ok("not-a-code".into())])]),
            Some(vec![])
        );
    }

    #[test]
    fn this_machine_can_be_read() {
        assert!(packages().is_ok());
        // Windows' own are always there.
        assert!(network_parts()
            .iter()
            .any(|p| p.to_lowercase().ends_with(".dll")));
        assert!(msi_files("{6B1A44E0-6E1D-4D0C-9B6E-6B0C0D0E5AFF}").is_empty());
    }
}
