//! Store apps of the current user, and the files Windows Installer keeps track
//! of. Read-only.

use residue_core::system::{SourceError, StorePackage};
use windows::core::HSTRING;
use windows::ApplicationModel::{Package, PackageSignatureKind};
use windows::Management::Deployment::PackageManager;
use winreg::enums::*;
use winreg::RegKey;

pub fn packages() -> Result<Vec<StorePackage>, SourceError> {
    let list = || -> windows::core::Result<Vec<StorePackage>> {
        // An empty account id means the current user, which needs no administrator.
        let all = PackageManager::new()?.FindPackagesByUserSecurityId(&HSTRING::new())?;
        Ok(all.into_iter().filter_map(|p| read(&p).ok()).collect())
    };
    list().map_err(|e| SourceError::new(e.message().to_string()))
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

/// The key files of a product's components. Windows Installer has a call for
/// this too, but it goes through every component of every product for each one.
pub fn msi_files(code: &str) -> Vec<String> {
    let mut out = Vec::new();
    let Some(product) = packed(code) else {
        return out;
    };
    let open = |path: &str| {
        RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(path, KEY_READ | KEY_WOW64_64KEY)
    };
    let Ok(users) = open(USER_DATA) else {
        return out;
    };
    for sid in users.enum_keys().flatten() {
        let Ok(components) = open(&format!(r"{USER_DATA}\{sid}\Components")) else {
            continue;
        };
        for c in components.enum_keys().flatten() {
            let Ok(k) = components.open_subkey_with_flags(&c, KEY_READ | KEY_WOW64_64KEY) else {
                continue;
            };
            // A file is C:\..., or C?\... when it is shared; 02:\... is a registry key.
            if let Ok(v) = k.get_value::<String, _>(&product) {
                let f = v.replacen('?', ":", 1);
                if residue_core::paths::is_judgeable(&f) {
                    out.push(f);
                }
            }
        }
    }
    out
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
    fn this_machine_can_be_read() {
        assert!(packages().is_ok());
        assert!(msi_files("{6B1A44E0-6E1D-4D0C-9B6E-6B0C0D0E5AFF}").is_empty());
    }
}
