//! What setups keep for later: the Package Cache and Windows Installer's own records.

use std::collections::HashSet;

use residue_core::*;

use crate::unclaimed::{holds_no_files, set_contents};
use crate::Scan;

/// The Package Cache for everyone and the one of this user.
pub(crate) fn package_caches(s: &Scan) -> Vec<String> {
    ["ProgramData", "LOCALAPPDATA"]
        .iter()
        .filter_map(|v| s.view.env(v))
        .filter(|v| !v.is_empty())
        .map(|v| format!(r"{v}\Package Cache"))
        .collect()
}

/// `{...}` at the start of a folder's name, lower case: the code of the setup or the
/// product whose files it holds.
fn code_of(name: &str) -> Option<String> {
    let code = name.get(..38)?;
    let inner = code.strip_prefix('{')?.strip_suffix('}')?;
    let hex = inner.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
    let rest = &name[38..];
    let version = rest.is_empty() || rest.starts_with(['v', 'V']);
    (hex && version).then(|| code.to_lowercase())
}

/// `1.2.3` of `{...}v1.2.3`.
fn version_of(name: &str) -> Option<String> {
    let v = name.get(38..)?.strip_prefix(['v', 'V'])?;
    (!v.is_empty()).then(|| v.to_lowercase())
}

/// Folders in the Package Cache that are empty, or whose code nothing on this PC
/// names any more. One that only might be needed is shown as protected; one that is
/// needed isn't shown.
pub(crate) fn package_cache(s: &mut Scan, msi: Option<&HashSet<String>>) {
    let skipped = |s: &mut Scan, reason: String| {
        s.coverage.push(Coverage {
            source: "package_cache".into(),
            status: CoverageStatus::Skipped,
            items: 0,
            reason: Some(reason),
        });
    };
    let mut listed = Vec::new();
    for root in package_caches(s) {
        if s.view.path_state(&root) == residue_core::system::PathState::Missing {
            continue;
        }
        match s.view.list_dirs(&root) {
            Ok(d) => listed.extend(d),
            Err(e) => return skipped(s, format!("{root}: {}", e.reason)),
        }
    }
    // Every place that can name a folder has to be read, or nothing is certain.
    let Some(msi) = msi else {
        return skipped(
            s,
            "The products of Windows Installer could not be read".into(),
        );
    };
    let mut named: Vec<String> = msi.iter().map(|c| c.to_lowercase()).collect();
    let mut versions = HashSet::new();
    match &s.inv.uninstall {
        Ok(r) if r.errors.is_empty() => {
            for e in &r.items {
                versions.insert(e.version.trim().to_lowercase());
                for text in [
                    &e.key_name,
                    &e.uninstall_string,
                    &e.quiet_uninstall_string,
                    &e.install_location,
                    &e.display_icon,
                ] {
                    named.push(text.to_lowercase());
                }
            }
        }
        _ => return skipped(s, "Not all installed apps could be read".into()),
    }
    match s.view.package_refs() {
        Ok(refs) => named.extend(refs.iter().map(|r| r.to_lowercase())),
        Err(e) => return skipped(s, e.reason),
    }
    s.coverage.push(Coverage {
        source: "package_cache".into(),
        status: CoverageStatus::Read,
        items: listed.len(),
        reason: None,
    });
    for d in listed {
        // `.unverified` and the like: a setup's own working folder.
        if d.is_link || d.name.starts_with('.') {
            continue;
        }
        let code = code_of(&d.name);
        let used = code
            .as_ref()
            .is_some_and(|c| named.iter().any(|n| n.contains(c.as_str())));
        if used {
            continue;
        }
        let empty = holds_no_files(s, &d.path, 4);
        let what = file_in(s, &d.path, 2);
        let (evidence, verdict) = if empty {
            (
                Evidence {
                    kind: EvidenceKind::EmptyFolder,
                    detail: "It holds no files".into(),
                },
                "Empty folder that a setup left in the Package Cache.".to_string(),
            )
        } else {
            let file = what
                .as_deref()
                .map(|f| format!(" ({f})"))
                .unwrap_or_default();
            (
                Evidence {
                    kind: EvidenceKind::Unclaimed,
                    detail: "No installed app and no registered product refers to it".into(),
                },
                format!("Setup files{file} kept to repair or uninstall an app that is no longer installed."),
            )
        };
        let mut f = Finding::new(
            Target::Folder {
                path: d.path.clone(),
            },
            "Package Cache".into(),
            EvidenceClass::Strong,
            if empty { 80 } else { 55 },
            vec![evidence],
            verdict,
        );
        set_contents(&mut f, s.facts(&d.path));
        let why = if empty {
            None
        } else if code.is_none() {
            Some("Residue can't tell which app these setup files are for".to_string())
        } else if version_of(&d.name).is_some_and(|v| versions.contains(&v)) {
            // A setup can keep files that Windows Installer doesn't know of, such as a
            // part that a newer version replaced.
            Some(
                "An installed app has the same version, so these may be its setup files"
                    .to_string(),
            )
        } else if d.idle_days.is_none_or(|n| n < 1) {
            Some("It changed today, so a setup may still be using it".to_string())
        } else {
            None
        };
        s.add_with(f, why);
    }
}

/// The name of a setup file in a folder, to say what the folder is for.
fn file_in(s: &Scan, dir: &str, depth: u8) -> Option<String> {
    let files = s.view.list_files(dir);
    let is = |f: &&String, end: &str| f.to_lowercase().ends_with(end);
    let found = files
        .iter()
        .find(|f| is(f, ".msi"))
        .or_else(|| files.iter().find(|f| is(f, ".exe")));
    if found.is_some() || depth == 0 {
        return found.cloned();
    }
    let dirs = s.view.list_dirs(dir).unwrap_or_default();
    let mut plain = dirs.iter().filter(|d| !d.is_link);
    plain.find_map(|d| file_in(s, &d.path, depth - 1))
}

/// Records of products that Windows Installer itself no longer counts as installed.
/// Shown so that nobody wonders, never offered: only Windows Installer may change them.
pub(crate) fn records(s: &mut Scan, msi: Option<&HashSet<String>>) {
    let read = s.view.msi_records();
    s.coverage.push(match &read {
        Ok(r) => Coverage {
            source: "msi_records".into(),
            status: CoverageStatus::Read,
            items: r.len(),
            reason: None,
        },
        Err(e) => Coverage {
            source: "msi_records".into(),
            status: CoverageStatus::Skipped,
            items: 0,
            reason: Some(e.reason.clone()),
        },
    });
    let (Ok(records), Some(msi)) = (read, msi) else {
        return;
    };
    for r in records {
        if msi.contains(&r.code.to_uppercase()) || r.name.trim().is_empty() {
            continue;
        }
        let mut f = Finding::new(
            Target::RegKey {
                hive: Hive::LocalMachine,
                view: RegView::Native64,
                key: r.key,
            },
            r.name,
            EvidenceClass::Weak,
            10,
            vec![Evidence {
                kind: EvidenceKind::MsiProductNotRegistered,
                detail: format!("Windows Installer no longer lists the product {}", r.code),
            }],
            "What Windows Installer remembers of an app.".into(),
        );
        f.protected =
            Some("Windows Installer keeps this itself, so Residue leaves it alone".into());
        s.findings.push(f.settle());
    }
}

#[cfg(test)]
mod tests {
    use super::code_of;

    #[test]
    fn codes() {
        let id = "{11111111-2222-3333-4444-555555555ABC}";
        let is = |n: &str| code_of(n).is_some();
        assert_eq!(code_of(id).as_deref(), Some(id.to_lowercase().as_str()));
        assert!(is(&format!("{id}v1.2.3")));
        assert!(!is(&format!("{id} - copy")));
        assert!(!is("095E3A19B409456C0A5B4E4C276C7C66413ABCE3"));
        assert!(!is("{short}"));
        assert!(!is("éééééééééééééééééééééééé"));
    }
}
