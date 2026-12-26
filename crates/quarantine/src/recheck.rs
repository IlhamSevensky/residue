//! The last look before a removal. A scan can be minutes or hours old, so what
//! it said is checked again against a scan made now, and against the item itself.

use residue_core::{FolderFacts, Report, Target};

use crate::manifest::Picked;
use crate::ops::OpError;

fn no(why: &str) -> Result<(), OpError> {
    Err(OpError::Refused(why.to_string()))
}

/// Whether a fresh scan still says the same about an item, or something stronger.
pub fn still_found(fresh: &Report, p: &Picked) -> Result<(), OpError> {
    let Some(f) = fresh.findings.iter().find(|f| f.target == p.target) else {
        return no("Skipped, because an app may use it again. Scan again to see what changed.");
    };
    if let Some(why) = &f.protected {
        return Err(OpError::Refused(format!("Protected: {why}.")));
    }
    // Ordered from strongest to weakest.
    if f.class > p.class {
        return no("Skipped, because the evidence is weaker than before. Scan again.");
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
        return no("Skipped, because some files in it are only in the cloud.");
    }
    if !now.complete {
        return no("Skipped, because some files in it can't be read.");
    }
    match &p.contents {
        Some(then) if then == now => Ok(()),
        _ => no("Skipped, because it changed since the scan. Scan again."),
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
