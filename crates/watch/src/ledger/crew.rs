//! Which of the processes belong to an installation.

use std::collections::BTreeSet;

use residue_core::paths::{file_name, is_within};
use residue_core::trace::Key;

use super::{Ledger, Proc};

/// How to tell the installation's own processes from the rest.
#[derive(Debug, Default, Clone)]
pub struct Trail {
    /// The setup program that the user started, as a place in `procs`.
    pub setup: Option<usize>,
    /// Without a setup program: keys that name the installed app.
    pub entries: Vec<Key>,
    /// Folders of apps that were installed before and are not part of this.
    pub other_apps: Vec<String>,
    pub windows_dir: String,
}

/// The processes an installation consists of.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Crew {
    pub ours: BTreeSet<usize>,
    /// Windows Installer's own processes, when another program used them too, so
    /// it can't be said whose work it was.
    pub shared: BTreeSet<usize>,
}

impl Ledger {
    /// Finds the installation's processes: the setup program, everything it
    /// started, programs it just installed, and Windows Installer working for it.
    pub fn crew(&self, trail: &Trail) -> Crew {
        let mut ours: BTreeSet<usize> = trail.setup.into_iter().collect();
        if ours.is_empty() {
            for k in &trail.entries {
                let Some(m) = self.key_maker(k) else { continue };
                let mut at = Some(m.by);
                while let Some(i) = at {
                    let p = &self.procs[i];
                    // Only what started for this: a launcher or a service that ran
                    // before does other work too.
                    if p.before || self.is_windows(p, trail) {
                        break;
                    }
                    ours.insert(i);
                    at = p.parent;
                }
            }
        }
        let service = self.windows_installer();
        // The programs that ours are, for a setup that starts itself again as administrator.
        let small = |i: usize| self.procs[i].image.to_ascii_lowercase();
        let mut images: BTreeSet<String> = ours.iter().map(|&i| small(i)).collect();
        loop {
            let n = ours.len();
            for (i, p) in self.procs.iter().enumerate() {
                if p.before || ours.contains(&i) || service.contains(&i) {
                    continue;
                }
                let started_by_us = p.parent.is_some_and(|q| ours.contains(&q))
                    && !trail.other_apps.iter().any(|a| is_within(&p.image, a));
                // An app opened for the first time makes its own folders.
                let just_installed = !started_by_us
                    && !p.image.is_empty()
                    && self
                        .maker_of(&p.image)
                        .is_some_and(|m| ours.contains(&m.by));
                let same_program = || images.contains(&small(i)) && !self.is_windows(p, trail);
                if started_by_us || just_installed || same_program() {
                    ours.insert(i);
                    images.insert(small(i));
                }
            }
            // Whose work Windows Installer does: ours, unless someone else asked too.
            if !ours.is_empty() && !self.other_msi_client(&ours, &service) {
                ours.extend(service.iter().copied());
                images.extend(service.iter().map(|&i| small(i)));
            }
            if ours.len() == n {
                break;
            }
        }
        let shared = service.difference(&ours).copied().collect();
        Crew { ours, shared }
    }

    fn is_windows(&self, p: &Proc, trail: &Trail) -> bool {
        p.image.is_empty()
            || (!trail.windows_dir.is_empty() && is_within(&p.image, &trail.windows_dir))
    }

    /// Windows Installer's service and the processes it starts for itself.
    fn windows_installer(&self) -> BTreeSet<usize> {
        let mut out = BTreeSet::new();
        // Parents come first in the list, except among those that ran before.
        for _ in 0..2 {
            for (i, p) in self.procs.iter().enumerate() {
                if !is_msiexec(&p.image) {
                    continue;
                }
                let from_service = p.parent.is_some_and(|q| {
                    out.contains(&q)
                        || file_name(&self.procs[q].image).eq_ignore_ascii_case("services.exe")
                });
                if from_service {
                    out.insert(i);
                }
            }
        }
        out
    }

    fn other_msi_client(&self, ours: &BTreeSet<usize>, service: &BTreeSet<usize>) -> bool {
        self.procs.iter().enumerate().any(|(i, p)| {
            is_msiexec(&p.image)
                && !(p.before && p.ended)
                && !service.contains(&i)
                && !ours.contains(&i)
        })
    }
}

pub(crate) fn is_msiexec_service(p: &Proc, all: &[Proc]) -> bool {
    is_msiexec(&p.image)
        && p.parent.is_some_and(|q| {
            let up = file_name(&all[q].image);
            up.eq_ignore_ascii_case("services.exe") || up.eq_ignore_ascii_case("msiexec.exe")
        })
}

pub fn is_msiexec(image: &str) -> bool {
    file_name(image).eq_ignore_ascii_case("msiexec.exe")
}
