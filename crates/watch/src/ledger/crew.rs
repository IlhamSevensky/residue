//! Which of the processes belong to an installation.

use std::collections::{BTreeMap, BTreeSet};

use residue_core::paths::{file_name, is_within};
use residue_core::trace::Key;

use super::{Ledger, Proc};
use crate::sign::Sign;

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

/// The processes that belong with another one, by its place in `procs` or by its program.
#[derive(Default)]
struct Ties {
    started: BTreeMap<usize, Vec<usize>>,
    installed: BTreeMap<usize, Vec<usize>>,
    same_program: BTreeMap<String, Vec<usize>>,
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
        // Another person can have the same app, or the same tool, and use it at the same time.
        let who = ours.iter().find_map(|&i| self.procs[i].person.clone());
        let anothers = |i: usize| match (&self.procs[i].person, &who) {
            (Some(p), Some(who)) => !p.eq_ignore_ascii_case(who),
            _ => false,
        };
        let service = self.windows_installer();
        let mut ties = self.ties(&service);
        let image_of = |&i: &usize| self.procs[i].image.to_ascii_lowercase();
        let first: BTreeSet<String> = ours.iter().map(image_of).collect();
        let mut new: Vec<usize> = ours.iter().copied().collect();
        loop {
            while let Some(i) = new.pop() {
                let image = self.procs[i].image.to_ascii_lowercase();
                // Any program can say that this one started it. Windows itself starts the one that
                // an administrator typed a password for.
                let whose = self.procs[i].person.as_ref();
                let is_said = |c: usize| {
                    let person = self.procs[c].person.as_ref();
                    whose.is_some() && anothers(c) && person != whose
                };
                let started = ties.started.get(&i).into_iter().flatten().filter(|&&c| {
                    let image = &self.procs[c].image;
                    // A setup that starts the desktop again has nothing to do with what the
                    // person starts from it then.
                    let is_desktop = |i: usize| {
                        let p = &self.procs[i];
                        file_name(&p.image).eq_ignore_ascii_case("explorer.exe")
                    };
                    !is_said(c)
                        && !is_desktop(i)
                        && !is_desktop(c)
                        && !trail.other_apps.iter().any(|a| is_within(image, a))
                });
                // An app opened for the first time makes its own folders.
                let installed = ties.installed.get(&i).into_iter().flatten();
                let installed = installed.filter(|&&c| !anothers(c));
                // A setup that starts itself again as administrator. Not one of the tools that it
                // uses: the person can start the same one.
                let same = match first.contains(&image) {
                    true => ties.same_program.remove(&image).unwrap_or_default(),
                    false => Vec::new(),
                };
                let same = same
                    .iter()
                    .filter(|&&c| !self.is_windows(&self.procs[c], trail) && !anothers(c));
                for &c in started.chain(installed).chain(same) {
                    if ours.insert(c) {
                        new.push(c);
                    }
                }
            }
            // Whose work Windows Installer does: ours, unless someone else asked too.
            if !ours.is_empty() && !self.other_msi_client(&ours, &service, trail) {
                new.extend(service.iter().filter(|&&i| ours.insert(i)));
            }
            if new.is_empty() {
                break;
            }
        }
        let shared = service.difference(&ours).copied().collect();
        Crew { ours, shared }
    }

    /// What ties one process to another, looked up once: an installation can have thousands,
    /// and this is asked every second.
    fn ties(&self, service: &BTreeSet<usize>) -> Ties {
        let mut out = Ties::default();
        for (i, p) in self.procs.iter().enumerate() {
            if p.before || service.contains(&i) {
                continue;
            }
            if let Some(q) = p.parent {
                out.started.entry(q).or_default().push(i);
            }
            let image = p.image.to_ascii_lowercase();
            out.same_program.entry(image).or_default().push(i);
            if let Some(m) = self.maker_of(&p.image).filter(|_| !p.image.is_empty()) {
                out.installed.entry(m.by).or_default().push(i);
            }
        }
        out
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

    /// Whether something else may have asked Windows Installer for work at the same time: its own
    /// client, or another setup. Those can also ask without that program.
    fn other_msi_client(
        &self,
        ours: &BTreeSet<usize>,
        service: &BTreeSet<usize>,
        trail: &Trail,
    ) -> bool {
        let is_setup = |p: &Proc| {
            let by = p.parent.map_or("", |q| self.procs[q].image.as_str());
            match crate::sign::of(&p.image, by, &trail.windows_dir) {
                Some(Sign::Name) => true,
                // Helpers of other programs also run there all day. A setup that unpacked one
                // is on the list itself.
                Some(Sign::Place) => !(p.before && crate::sign::in_temp(&p.image)),
                // Many of them wait all day.
                Some(Sign::OwnUpdater) => !p.before,
                Some(Sign::Installer) | None => false,
            }
        };
        let mut others = self.procs.iter().enumerate();
        self.others_install
            || others.any(|(i, p)| {
                let is_other = !service.contains(&i) && !ours.contains(&i);
                // A custom action that Windows Installer runs during an install carries a
                // setup's name but belongs to that install, not to a competing setup the
                // person started, so it doesn't make the installer's work unsure.
                is_other && (is_msiexec(&p.image) || (is_setup(p) && !self.installer_spawned(i)))
            })
    }

    /// Whether Windows Installer started this program, directly or by way of another of its
    /// custom actions. Such a program is part of an install, not a setup of its own.
    fn installer_spawned(&self, i: usize) -> bool {
        let mut at = self.procs[i].parent;
        for _ in 0..64 {
            let Some(p) = at else { break };
            if is_msiexec(&self.procs[p].image) {
                return true;
            }
            at = self.procs[p].parent;
        }
        false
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
