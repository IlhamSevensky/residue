//! What install recordings add to a scan: a recorded app that is still installed
//! owns what its installer made, and one that is gone left behind what is still
//! there.
//!
//! A recording can be wrong about a thing, so on its own it is never enough for
//! "Safe to remove".

use residue_core::app::{same_target, AppRecord};
use residue_core::names::clean_app_name;
use residue_core::system::{PathState, SystemView};
use residue_core::*;

use crate::apps::{any_installed, entry_id, list, AppList};
use crate::unclaimed::{is_system_dir, left_alone_by_name, Alive, Holder};
use crate::{review, surely_missing, Inventory, Scan, ScanConfig};

/// The start of the id of an app that is not in Installed apps.
pub const UNLISTED: &str = "RECORDED:";

/// Whether each recorded app is still there. `None` when that can't be told,
/// which must never be taken for "gone".
pub fn still_there(
    view: &dyn SystemView,
    config: &ScanConfig,
    recordings: &[AppRecord],
) -> Vec<Option<bool>> {
    if recordings.is_empty() {
        return Vec::new();
    }
    let s = Scan::looking(view, config, Inventory::uninstall_only(view));
    let apps = list(&s);
    recordings.iter().map(|r| there(&s, &apps, r)).collect()
}

fn there(s: &Scan, apps: &AppList, r: &AppRecord) -> Option<bool> {
    if !r.app.id.starts_with(UNLISTED) {
        // The list leaves out second lines of the same app; this app is still
        // there as long as its own line is.
        let mut lines = s.inv.uninstall.iter().flat_map(|r| &r.items);
        if lines.any(|e| entry_id(e).eq_ignore_ascii_case(&r.app.id)) {
            return Some(true);
        }
        return any_installed(s, apps, r);
    }
    // Not in Installed apps, so its programs have to tell.
    let is = |p: &String| s.view.path_state(p) == PathState::Exists;
    if r.programs.iter().any(is) {
        return Some(true);
    }
    let gone = |p: &String| surely_missing(s.view, p);
    (!r.programs.is_empty() && r.programs.iter().all(gone)).then_some(false)
}

impl Scan<'_> {
    /// Looks up the recordings. Everything that asks who uses a folder needs it.
    pub(crate) fn with_recordings(mut self) -> Self {
        let state = still_there(self.view, self.config, &self.config.recordings);
        self.recorded = self.config.recordings.iter().cloned().zip(state).collect();
        self
    }
}

/// Recorded apps that are not surely gone own what is on their record.
pub(crate) fn claim(s: &Scan, a: &mut Alive) {
    for (r, there) in &s.recorded {
        if *there == Some(false) || s.without.is_some_and(|w| w.app.id == r.app.id) {
            continue;
        }
        let app = clean_app_name(&r.app.name);
        a.app(&app);
        let by = Holder::App(app.clone());
        for i in &r.items {
            match &i.target {
                Target::Folder { path } | Target::File { path } => a.path(path, &by),
                Target::RegKey { key, .. } => {
                    let mut parts = key.split('\\').filter(|p| !p.is_empty());
                    let top = parts
                        .next()
                        .is_some_and(|p| p.eq_ignore_ascii_case("software"));
                    let rest: Vec<&str> = parts
                        .filter(|p| !p.eq_ignore_ascii_case("wow6432node"))
                        .collect();
                    let system = ["classes", "microsoft", "policies"];
                    if top
                        && rest
                            .first()
                            .is_some_and(|f| !system.contains(&&*f.to_lowercase()))
                    {
                        rest.iter().for_each(|n| a.recorded(n, &app));
                    }
                }
                _ => {}
            }
        }
    }
}

/// Adds what recorded apps that are gone left behind.
pub(crate) fn detect(s: &mut Scan) {
    let gone: Vec<AppRecord> = s
        .recorded
        .iter()
        .filter(|(_, there)| *there == Some(false))
        .map(|(r, _)| r.clone())
        .collect();
    if !s.recorded.is_empty() {
        s.coverage
            .push(Coverage::read("install_recordings", s.recorded.len()));
    }
    for rec in &gone {
        let look = Scan {
            view: s.view,
            config: s.config,
            inv: s.inv.clone(),
            without: None,
            recorded: s.recorded.clone(),
            history: s.history.clone(),
            findings: Vec::new(),
            coverage: Vec::new(),
            started: Default::default(),
            called: Default::default(),
            running: Default::default(),
            remembered: Default::default(),
        };
        for f in review::left_by(look, rec, false) {
            let alone = |p: &str| {
                let n = paths::file_name(p);
                is_system_dir(n) || left_alone_by_name(n).is_some()
            };
            if matches!(&f.target, Target::Folder { path } if alone(path)) {
                continue;
            }
            if f.protected.is_some() {
                // What the record says of who else may need it holds for what the scan found
                // by itself too.
                let mut all = s.findings.iter_mut();
                let have = all.find(|h| same_target(&h.target, &f.target));
                if let Some(have) = have.filter(|h| h.protected.is_none()) {
                    have.protected = f.protected;
                    *have = have.clone().settle();
                }
                continue;
            }
            merge(&mut s.findings, f);
        }
    }
}

fn merge(all: &mut Vec<Finding>, mut f: Finding) {
    if f.class == EvidenceClass::Proof {
        f.class = EvidenceClass::Strong;
        f.score = 80;
    }
    let Some(have) = all.iter_mut().find(|h| same_target(&h.target, &f.target)) else {
        all.push(f.settle());
        return;
    };
    // What the scan proved by itself stays; the recording only says whose it is. When
    // something else may use it, that counts more than who used it before.
    let doubtful = f.class == EvidenceClass::Weak && have.class == EvidenceClass::Strong;
    if have.class == EvidenceClass::Weak || doubtful {
        have.class = f.class;
        have.score = f.score;
        have.app_guess = f.app_guess;
        have.verdict = f.verdict;
        have.evidence.retain(|e| e.kind != EvidenceKind::Unclaimed);
    }
    have.evidence.extend(f.evidence);
    let settled = have.clone().settle();
    *have = settled;
}
