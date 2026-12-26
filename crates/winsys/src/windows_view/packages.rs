//! What setups and Windows Installer say they still need from the Package Cache.

use std::io;

use residue_core::model::Hive;
use winreg::enums::*;
use winreg::RegKey;

use super::registry::{places, root};
use super::UNINSTALL_KEY;

/// Every code and folder that setups and Windows Installer keep, for everyone and
/// for each user it has records of. Stops at the first thing that can't be read.
pub(super) fn references() -> io::Result<Vec<String>> {
    let open = |hive: Hive, key: &str| -> io::Result<Option<RegKey>> {
        match root(hive).open_subkey_with_flags(key, KEY_READ | KEY_WOW64_64KEY) {
            Ok(k) => Ok(Some(k)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    };
    let sub = |k: &RegKey, name: &str| -> io::Result<Option<RegKey>> {
        match k.open_subkey_with_flags(name, KEY_READ | KEY_WOW64_64KEY) {
            Ok(k) => Ok(Some(k)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    };
    let mut out = Vec::new();
    let text = |k: &RegKey, name: &str| match k.get_value::<String, _>(name) {
        Ok(v) => Ok(v),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e),
    };
    // Setups made with WiX: each thing they share, and who depends on it.
    for (hive, key) in [
        (
            Hive::LocalMachine,
            r"SOFTWARE\Classes\Installer\Dependencies",
        ),
        (
            Hive::LocalMachine,
            r"SOFTWARE\WOW6432Node\Classes\Installer\Dependencies",
        ),
        (
            Hive::CurrentUser,
            r"Software\Classes\Installer\Dependencies",
        ),
    ] {
        let Some(all) = open(hive, key)? else {
            continue;
        };
        for name in all.enum_keys() {
            let name = name?;
            if let Some(k) = sub(&all, &name)? {
                out.push(text(&k, "")?);
                if let Some(d) = sub(&k, "Dependents")? {
                    for by in d.enum_keys() {
                        out.push(by?);
                    }
                }
            }
            out.push(name);
        }
    }
    // Windows Installer: products and patches of everyone and of each user, and the
    // folders they were installed from.
    let codes = |out: &mut Vec<String>, all: &RegKey, source: bool| -> io::Result<()> {
        for packed in all.enum_keys() {
            let packed = packed?;
            out.extend(crate::unpack_code(&packed));
            if source {
                if let Some(k) = sub(all, &format!(r"{packed}\SourceList"))? {
                    out.push(text(&k, "LastUsedSource")?);
                }
            }
        }
        Ok(())
    };
    for (hive, key) in [
        (Hive::LocalMachine, r"SOFTWARE\Classes\Installer"),
        (Hive::CurrentUser, r"Software\Microsoft\Installer"),
    ] {
        for part in ["Products", "Patches"] {
            if let Some(all) = open(hive, &format!(r"{key}\{part}"))? {
                codes(&mut out, &all, true)?;
            }
        }
    }
    let users = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Installer\UserData";
    if let Some(all) = open(Hive::LocalMachine, users)? {
        for sid in all.enum_keys() {
            let sid = sid?;
            for part in ["Products", "Patches"] {
                let Some(list) = sub(&all, &format!(r"{sid}\{part}"))? else {
                    continue;
                };
                codes(&mut out, &list, false)?;
                for packed in list.enum_keys() {
                    let packed = packed?;
                    if let Some(k) = sub(&list, &format!(r"{packed}\InstallProperties"))? {
                        out.push(text(&k, "InstallSource")?);
                        out.push(text(&k, "UninstallString")?);
                    }
                }
            }
        }
    }
    // What setups of this kind write into Installed apps besides the usual values.
    for (hive, _, flag) in places() {
        let base = match root(hive).open_subkey_with_flags(UNINSTALL_KEY, KEY_READ | flag) {
            Ok(k) => k,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        for name in base.enum_keys() {
            let k = base.open_subkey_with_flags(name?, KEY_READ | flag)?;
            for value in [
                "BundleCachePath",
                "BundleProviderKey",
                "ModifyPath",
                "InstallSource",
            ] {
                out.push(text(&k, value)?);
            }
        }
    }
    out.retain(|s| !s.is_empty());
    Ok(out)
}
