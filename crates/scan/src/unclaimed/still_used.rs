//! Signs that something else uses a folder whose app is gone. Two apps can share one:
//! Betterbird keeps its mail in Thunderbird's folder.

use std::time::SystemTime;

use residue_core::time::{seconds, seconds_between};
use residue_core::*;

use crate::Scan;

/// An uninstaller, or the app while it closes, can still write for a while.
pub(crate) const GRACE: i64 = 60 * 60;

/// Only a folder that was written to in the last days is worth asking Windows about.
const LATELY: i64 = 2 * 24 * 60 * 60;

/// Why the folder of `app` may be in use, although that app is gone. `seen` is when it
/// was last known to be installed.
pub(crate) fn still_used(
    s: &Scan,
    path: &str,
    facts: Option<&FolderFacts>,
    app: &str,
    seen: Option<&str>,
) -> Option<Evidence> {
    open_now(s, path, facts).or_else(|| {
        let written = facts?.written_at.as_deref()?;
        let later = seconds(written)? - seconds(seen?)?;
        (later > GRACE).then(|| {
            let day = written.get(..10).unwrap_or(written);
            said(format!(
                "Something wrote to it on {day}, after {app} was last seen installed"
            ))
        })
    })
}

/// A program that has a file of the folder open.
pub(crate) fn open_now(s: &Scan, path: &str, facts: Option<&FolderFacts>) -> Option<Evidence> {
    let written = facts?.written_at.as_deref()?;
    if seconds_between(written, SystemTime::now())? > LATELY {
        return None;
    }
    let programs = s.view.open_in(path).join(", ");
    (!programs.is_empty()).then(|| said(format!("{programs} has files in it open")))
}

pub(crate) fn doubt(app: &str) -> String {
    format!("Used by {app}, which is no longer installed. Another app may use it now, so look inside before you move it.")
}

fn said(what: String) -> Evidence {
    Evidence::new(EvidenceKind::RecentlyChanged, what)
}
