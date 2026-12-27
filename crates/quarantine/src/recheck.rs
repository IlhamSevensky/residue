//! The last look before a removal. A scan can be minutes or hours old, so what
//! it said is checked again against a scan made now, and against the item itself.

use residue_core::inside::is_part;
use residue_core::paths::normalize;
use residue_core::{FolderFacts, Report, Target};

use crate::manifest::Picked;
use crate::ops::OpError;

/// Why something that was a sure find a moment ago isn't moved.
pub const LESS_SURE: &str = "Residue is less sure now that nothing uses it. Scan again to see why.";

fn no(why: &str) -> Result<(), OpError> {
    Err(OpError::Refused(why.to_string()))
}

/// Whether a fresh scan still says the same about an item, or something stronger.
pub fn still_found(fresh: &Report, p: &Picked) -> Result<(), OpError> {
    let Some(f) = fresh.findings.iter().find(|f| f.target == p.listed()) else {
        return no("The new scan no longer lists it, so an app may use it again.");
    };
    if let Some(why) = &f.protected {
        return Err(OpError::Refused(format!("Protected: {why}.")));
    }
    if let Some(why) = &f.view_only {
        return no(why);
    }
    // Ordered from strongest to weakest.
    if f.class > p.class {
        return no(LESS_SURE);
    }
    // Only a cache folder goes without the rest, and it has to be one still.
    if let (Some(whole), Target::Folder { path }) = (&p.part_of, &p.target) {
        let caches = f.contents.iter().flat_map(|c| &c.inside.cache_folders);
        let same = |a: &str, b: &str| normalize(a) == normalize(b);
        if !is_part(path, whole) || !caches.into_iter().any(|c| same(&c.path, path)) {
            return no("It no longer looks like a cache. Scan again.");
        }
    }
    Ok(())
}

/// Whether a folder can be moved whole and is what the scan saw.
pub fn same_folder(p: &Picked, now: Option<&FolderFacts>) -> Result<(), OpError> {
    if !matches!(p.target, Target::Folder { .. }) {
        return Ok(());
    }
    let Some(now) = now else {
        return Err(OpError::Missing);
    };
    if now.cloud > 0 {
        return no("Some files in it are only in the cloud.");
    }
    if !now.complete {
        return no("Some files in it can't be read.");
    }
    let same = |then: &FolderFacts| match p.part_of {
        // What a scan notes of a cache folder is less than of a whole one.
        Some(_) => {
            now.personal == 0
                && (then.bytes, then.files, &then.changed_at)
                    == (now.bytes, now.files, &now.changed_at)
        }
        None => then == now,
    };
    match &p.contents {
        Some(then) if same(then) => Ok(()),
        _ => no("It changed since the scan. Scan again."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use residue_core::EvidenceClass::*;
    use residue_core::*;

    fn finding(path: &str, class: EvidenceClass) -> Finding {
        let t = Target::Folder { path: path.into() };
        let mut f = Finding::new(t, "Old".into(), class, 1, vec![], String::new());
        f.contents = Some(FolderFacts {
            bytes: 5,
            files: 1,
            changed_at: Some("2025-01-01T00:00:00Z".into()),
            complete: true,
            ..Default::default()
        });
        f
    }

    fn report(findings: Vec<Finding>) -> Report {
        Report {
            schema_version: SCHEMA_VERSION,
            tool_version: String::new(),
            channel: channel::Channel::Staging,
            scanned_at: String::new(),
            machine: MachineInfo {
                os: String::new(),
                elevated: false,
            },
            coverage: vec![],
            findings,
        }
    }

    #[test]
    fn a_removal_needs_the_same_or_stronger_evidence_now() {
        let p = Picked::from(&finding(r"C:\P\Old", Strong));
        let check = |f: Vec<Finding>| still_found(&report(f), &p).is_ok();
        assert!(check(vec![finding(r"C:\P\Old", Strong)]));
        assert!(check(vec![finding(r"C:\P\Old", Proof)]));
        assert!(!check(vec![finding(r"C:\P\Old", Weak)]));
        assert!(!check(vec![finding(r"C:\P\Other", Proof)]));
        let mut f = finding(r"C:\P\Old", Proof);
        f.protected = Some("no".into());
        assert!(!check(vec![f]));
        // Settings for everyone that no longer name the app's folder.
        let mut f = finding(r"C:\P\Old", Proof);
        f.view_only = Some("no".into());
        assert!(!check(vec![f]));
    }

    #[test]
    fn a_cache_goes_alone_only_while_the_scan_lists_it_as_one() {
        let mut f = finding(r"C:\P\Old", Weak);
        let cache = |name: &str| inside::CacheFolder {
            path: format!(r"C:\P\Old\{name}"),
            bytes: 3,
            files: 1,
            changed_at: Some("2025-01-01T00:00:00Z".into()),
        };
        let folders = |f: &mut Finding, all: Vec<inside::CacheFolder>| {
            f.contents.as_mut().unwrap().inside.cache_folders = all;
        };
        folders(&mut f, vec![cache("GPUCache"), cache("Code Cache")]);
        let picked = Picked::caches_of(&f);
        assert_eq!(picked.len(), 2);
        let p = &picked[0];
        assert!(still_found(&report(vec![f.clone()]), p).is_ok());
        // Its folder is protected now, or it isn't seen as a cache any more.
        let mut now = f.clone();
        now.protected = Some("no".into());
        assert!(still_found(&report(vec![now]), p).is_err());
        folders(&mut f, vec![cache("Code Cache")]);
        assert!(still_found(&report(vec![f.clone()]), p).is_err());
        assert!(still_found(&report(vec![]), p).is_err());
        // Another folder can't be passed off as a part.
        let mut other = picked[1].clone();
        other.target = Target::Folder {
            path: r"C:\P\Old".into(),
        };
        assert!(still_found(&report(vec![f]), &other).is_err());

        let mut there = p.contents.clone().unwrap();
        assert!(same_folder(p, Some(&there)).is_ok());
        there.personal = 1;
        assert!(same_folder(p, Some(&there)).is_err());
        there.personal = 0;
        there.bytes += 1;
        assert!(same_folder(p, Some(&there)).is_err());
    }

    #[test]
    fn a_folder_must_be_whole_and_unchanged() {
        let f = finding(r"C:\P\Old", Weak);
        let p = Picked::from(&f);
        let base = f.contents.unwrap();
        assert!(same_folder(&p, Some(&base)).is_ok());
        assert!(same_folder(&p, None).is_err());
        let changes: [fn(&mut FolderFacts); 5] = [
            |c| c.bytes += 1,
            |c| c.files += 1,
            |c| c.changed_at = Some("2026-01-01T00:00:00Z".into()),
            |c| c.cloud = 1,
            |c| c.complete = false,
        ];
        for change in changes {
            let mut now = base.clone();
            change(&mut now);
            assert!(same_folder(&p, Some(&now)).is_err(), "{now:?}");
        }
        // A folder that could not be read in full then is not comparable now.
        let mut never = p.clone();
        never.contents = None;
        assert!(same_folder(&never, Some(&base)).is_err());
    }
}
