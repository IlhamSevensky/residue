//! What the window needs from the removal engine: the real one on Windows, and a
//! made-up one elsewhere, so the screens can be worked on and tested anywhere.

use std::path::{Path, PathBuf};

use residue_core::app::AppRecord;
use residue_core::history::OwnerHistory;
use residue_core::{Finding, Target};
use residue_removal::{
    Entry, Manifest, OpError, Outcome, Picked, Removal, Scope, Unfinished, Watch,
};

/// What could not be restored: which item, and why.
#[derive(Debug, Clone)]
pub struct Trouble {
    pub scope: Scope,
    pub n: Option<u32>,
    pub why: OpError,
}

pub trait Desk {
    /// Why an item can only be viewed, or `None`. `app` is the uninstalled app
    /// that left it, if that is how it was found.
    fn blocked(&self, f: &Finding, app: Option<&AppRecord>) -> Option<String>;
    fn asks_for_admin(&self, t: &Target) -> bool;
    fn is_own_account(&self) -> bool;
    fn list(&self) -> Vec<Entry>;
    fn remove(&self, app: Option<&AppRecord>, picked: Vec<Picked>, watch: &dyn Watch) -> Outcome;
    fn restore(
        &self,
        r: &Removal,
        which: Option<&[(Scope, u32)]>,
        watch: &dyn Watch,
    ) -> Vec<Trouble>;
    fn delete(&self, r: &Removal, watch: &dyn Watch) -> Result<(), OpError>;
    fn discard(&self, scope: Scope, batch: &str, watch: &dyn Watch) -> Result<(), OpError>;
    fn settle(&self, r: &Removal, watch: &dyn Watch) -> Result<(), OpError>;
    /// How a removal, or a restore of it, was cut off, if it was.
    fn unfinished(&self, r: &Removal) -> Option<Unfinished>;
    /// What really happened to the items of a record that broke off.
    fn settled(&self, m: &Manifest) -> Option<Manifest>;
    fn needs_tidying(&self) -> bool;
    /// Finishes deletions that were cut off.
    fn tidy(&self);
    /// Copies the files of a removal whose record can't be used.
    fn save_copy(&self, what: &Kept, to: &Path) -> Result<(u64, usize), OpError>;
    /// Letter of the drive that holds this record.
    fn drive_of(&self, m: &Manifest) -> Option<char>;
    fn ignore_path(&self) -> Option<PathBuf>;
    /// Which installed app used which folder, as earlier scans saw it.
    fn history(&self) -> OwnerHistory;
    fn clear_history(&self);
    /// Folder that holds a quarantined item.
    fn copy_of(&self, r: &Removal, scope: Scope, n: u32) -> Option<PathBuf>;
}

/// Files in Quarantine that can be copied out of it.
#[derive(Debug, Clone)]
#[cfg_attr(not(windows), allow(dead_code))] // the preview copies nothing
pub struct Kept {
    pub scope: Scope,
    pub batch: String,
    /// `None` for all of a removal whose record can't be used.
    pub items: Option<Vec<u32>>,
}

#[cfg(windows)]
pub fn desk() -> Box<dyn Desk> {
    Box::new(residue_removal::Engine::new())
}

#[cfg(not(windows))]
pub fn desk() -> Box<dyn Desk> {
    Box::new(fake::Fake)
}

#[cfg(windows)]
impl Desk for residue_removal::Engine {
    fn blocked(&self, f: &Finding, app: Option<&AppRecord>) -> Option<String> {
        self.blocked_for(f, app)
    }
    fn asks_for_admin(&self, t: &Target) -> bool {
        self.asks_for_admin(t)
    }
    fn is_own_account(&self) -> bool {
        self.is_own_account()
    }
    fn list(&self) -> Vec<Entry> {
        self.list()
    }
    fn remove(&self, app: Option<&AppRecord>, picked: Vec<Picked>, watch: &dyn Watch) -> Outcome {
        self.remove_for(app, picked, watch)
    }
    fn restore(
        &self,
        r: &Removal,
        which: Option<&[(Scope, u32)]>,
        watch: &dyn Watch,
    ) -> Vec<Trouble> {
        self.restore(r, which, watch)
            .into_iter()
            .map(|p| Trouble {
                scope: p.scope,
                n: p.n,
                why: p.why,
            })
            .collect()
    }
    fn delete(&self, r: &Removal, watch: &dyn Watch) -> Result<(), OpError> {
        self.delete(r, watch)
    }
    fn discard(&self, scope: Scope, batch: &str, watch: &dyn Watch) -> Result<(), OpError> {
        self.discard(scope, batch, watch)
    }
    fn settle(&self, r: &Removal, watch: &dyn Watch) -> Result<(), OpError> {
        self.settle(r, watch)
    }
    fn unfinished(&self, r: &Removal) -> Option<Unfinished> {
        self.unfinished(r)
    }
    fn settled(&self, m: &Manifest) -> Option<Manifest> {
        self.settled(m)
    }
    fn needs_tidying(&self) -> bool {
        self.needs_tidying()
    }
    fn tidy(&self) {
        self.tidy();
    }
    fn save_copy(&self, what: &Kept, to: &Path) -> Result<(u64, usize), OpError> {
        self.save_copy(what.scope, &what.batch, what.items.as_deref(), to)
    }
    fn drive_of(&self, m: &Manifest) -> Option<char> {
        let folder = self.folder_of(m)?;
        let letter = folder.to_string_lossy().chars().next()?;
        Some(letter.to_ascii_uppercase())
    }
    fn ignore_path(&self) -> Option<PathBuf> {
        self.ignore_path()
    }
    fn history(&self) -> OwnerHistory {
        residue_removal::owner_history()
    }
    fn clear_history(&self) {
        residue_removal::clear_owner_history();
    }
    fn copy_of(&self, r: &Removal, scope: Scope, n: u32) -> Option<PathBuf> {
        let m = r.records.iter().find(|m| m.scope == scope)?;
        let slot = self.folder_of(m)?.join("items").join(n.to_string());
        let item = m.items.iter().find(|i| i.n == n)?;
        match &item.target {
            Target::File { path } | Target::Folder { path } | Target::Shortcut { path } => {
                Some(slot.join(residue_core::paths::file_name(path)))
            }
            _ => Some(slot),
        }
    }
}

#[cfg(not(windows))]
pub mod fake {
    //! Moves nothing. Items called "Busy" are in use, and restoring one called
    //! "Back" finds something at its old place.

    use super::*;
    use residue_removal::{Ended, Item, Phase, State};
    use std::sync::Mutex;
    use std::time::Duration;

    static HELD: Mutex<Vec<Removal>> = Mutex::new(Vec::new());
    static CLEARED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

    pub struct Fake;

    fn scope(t: &Target) -> Scope {
        let s = t.display().to_lowercase();
        if s.contains(r"c:\users") || s.starts_with("hkcu") {
            Scope::User
        } else {
            Scope::Machine
        }
    }

    /// A removal of 14 items, or a restore of 12, that broke off.
    fn cut_off(restoring: bool) -> Removal {
        let (all, done) = if restoring { (12, 8) } else { (14, 5) };
        let item = |n: u32| Item {
            n,
            state: match (restoring, n <= done) {
                (true, true) => State::Restored,
                (true, false) | (false, true) => State::Moved,
                (false, false) => State::Skipped,
            },
            target: Target::Folder {
                path: format!(r"C:\Users\sam\AppData\Local\Tidepool\part {n}"),
            },
            app: "Tidepool Player".into(),
            class: residue_core::EvidenceClass::Proof,
            size_bytes: Some(31_000_000),
            saved_sha256: None,
            open_to_others: None,
            open_programs: Vec::new(),
            homes: Vec::new(),
            note: None,
        };
        let created_at = residue_core::time::rfc3339(std::time::SystemTime::now());
        Removal {
            group: "cut".into(),
            created_at: created_at.clone(),
            records: vec![Manifest {
                manifest_version: 2,
                ended: Some(if restoring {
                    Ended::Closed
                } else {
                    Ended::Shutdown
                }),
                wanted: (done + 1..=all).filter(|_| restoring).collect(),
                batch: "cut".into(),
                group: "cut".into(),
                partner: None,
                tool_version: String::new(),
                channel: residue_core::channel::Channel::Staging,
                scope: Scope::User,
                created_at,
                items: (1..=all).map(item).collect(),
            }],
        }
    }

    /// A made-up situation, from the environment.
    fn set(name: &str) -> Option<String> {
        std::env::var(name).ok()
    }

    pub fn pause() {
        let ms = std::env::var("RESIDUE_PREVIEW_PACE")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(400);
        std::thread::sleep(Duration::from_millis(ms));
    }

    impl Desk for Fake {
        fn blocked(&self, f: &Finding, app: Option<&AppRecord>) -> Option<String> {
            if let Some(why) = &f.protected {
                return Some(format!("Protected: {why}."));
            }
            if f.view_only.is_some() {
                return f.view_only.clone();
            }
            match &f.target {
                Target::RegKey { hive, key, .. }
                    if *hive == residue_core::Hive::LocalMachine
                        || (app.is_none() && key.split('\\').count() == 2) =>
                {
                    Some("This settings key can only be viewed.".into())
                }
                _ => None,
            }
        }
        fn asks_for_admin(&self, t: &Target) -> bool {
            scope(t) == Scope::Machine
        }
        fn is_own_account(&self) -> bool {
            std::env::var_os("RESIDUE_PREVIEW_OTHER").is_none()
        }
        fn list(&self) -> Vec<Entry> {
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| {
                if let Some(what) = set("RESIDUE_PREVIEW_CUT") {
                    HELD.lock().unwrap().push(cut_off(what == "restore"));
                }
            });
            let held = HELD.lock().unwrap();
            let made = held.iter().rev().cloned().map(Entry::Removal);
            let damaged = |why: &str, fault| Entry::Damaged {
                scope: Scope::User,
                batch: "20261226-194205-7f3a".into(),
                folder: PathBuf::new(),
                why: why.into(),
                fault,
            };
            let odd = match set("RESIDUE_PREVIEW_DAMAGED").as_deref() {
                Some("newer") => Some(damaged(
                    "Made by a newer version of Residue. Update Residue to restore it.",
                    residue_removal::Fault::Newer,
                )),
                Some(_) => Some(damaged(
                    "The record was changed outside Residue.",
                    residue_removal::Fault::Lost,
                )),
                None => None,
            };
            made.chain(odd).collect()
        }
        fn remove(&self, _: Option<&AppRecord>, picked: Vec<Picked>, watch: &dyn Watch) -> Outcome {
            watch.phase(Phase::Checking);
            pause();
            let group = format!("g{}", HELD.lock().unwrap().len());
            let mut out = Outcome {
                group: group.clone(),
                ..Default::default()
            };
            for s in [Scope::User, Scope::Machine] {
                let mine: Vec<&Picked> = picked.iter().filter(|p| scope(&p.target) == s).collect();
                if mine.is_empty() {
                    continue;
                }
                if s == Scope::Machine {
                    watch.phase(Phase::AskingForAdmin);
                    pause();
                }
                watch.phase(Phase::Working);
                let mut m = Manifest {
                    manifest_version: 2,
                    ended: None,
                    wanted: Vec::new(),
                    batch: format!("{group}{s:?}"),
                    group: group.clone(),
                    partner: None,
                    tool_version: String::new(),
                    channel: residue_core::channel::Channel::Staging,
                    scope: s,
                    created_at: residue_core::time::rfc3339(std::time::SystemTime::now()),
                    items: mine
                        .iter()
                        .enumerate()
                        .map(|(i, p)| Item {
                            n: i as u32 + 1,
                            state: State::Pending,
                            target: p.target.clone(),
                            app: p.app.clone(),
                            class: p.class,
                            size_bytes: p.size_bytes,
                            saved_sha256: None,
                            open_to_others: None,
                            open_programs: Vec::new(),
                            homes: Vec::new(),
                            note: None,
                        })
                        .collect(),
                };
                for i in 0..m.items.len() {
                    let full = set("RESIDUE_PREVIEW_FULL")
                        .and_then(|n| n.parse().ok())
                        .is_some_and(|n: usize| i >= n);
                    if full || watch.stop() {
                        m.ended = Some(if full { Ended::Full } else { watch.why() });
                        m.items[i].state = State::Skipped;
                        m.items[i].note = Some("Stopped before this item.".into());
                        continue;
                    }
                    m.items[i].state = State::Moving;
                    watch.progress(&m);
                    pause();
                    if i > 0 && set("RESIDUE_PREVIEW_OOPS").is_some() {
                        panic!("a made-up error");
                    }
                    if m.items[i].app.contains("Busy") {
                        m.items[i].state = State::Skipped;
                        m.items[i].note =
                            Some(OpError::InUse(vec!["Reel Player".into()]).to_string());
                    } else {
                        m.items[i].state = State::Moved;
                    }
                    watch.progress(&m);
                }
                out.records.push(m);
            }
            let records: Vec<Manifest> = out
                .records
                .iter()
                .filter(|m| m.held().next().is_some())
                .cloned()
                .collect();
            if let Some(first) = records.first() {
                HELD.lock().unwrap().push(Removal {
                    group,
                    created_at: first.created_at.clone(),
                    records,
                });
            }
            out
        }
        fn restore(
            &self,
            r: &Removal,
            which: Option<&[(Scope, u32)]>,
            watch: &dyn Watch,
        ) -> Vec<Trouble> {
            let mut held = HELD.lock().unwrap();
            let mut out = Vec::new();
            for mine in held.iter_mut().filter(|h| h.group == r.group) {
                for m in &mut mine.records {
                    let scope = m.scope;
                    let asked = |n: u32| which.is_none_or(|w| w.contains(&(scope, n)));
                    m.ended = None;
                    m.wanted = m.held().map(|i| i.n).filter(|n| asked(*n)).collect();
                    for at in 0..m.items.len() {
                        let n = m.items[at].n;
                        if !m.wanted.contains(&n) {
                            continue;
                        }
                        if watch.stop() {
                            m.ended = Some(watch.why());
                            break;
                        }
                        watch.progress(m);
                        pause();
                        m.wanted.retain(|w| *w != n);
                        let i = &mut m.items[at];
                        if i.app.contains("Back") {
                            out.push(Trouble {
                                scope: m.scope,
                                n: Some(i.n),
                                why: OpError::Exists,
                            });
                        } else {
                            i.state = State::Restored;
                        }
                    }
                }
            }
            held.retain(|h| h.held().next().is_some());
            out
        }
        fn delete(&self, r: &Removal, _: &dyn Watch) -> Result<(), OpError> {
            HELD.lock().unwrap().retain(|h| h.group != r.group);
            Ok(())
        }
        fn discard(&self, _: Scope, _: &str, _: &dyn Watch) -> Result<(), OpError> {
            Ok(())
        }
        fn settle(&self, r: &Removal, _: &dyn Watch) -> Result<(), OpError> {
            for h in HELD.lock().unwrap().iter_mut() {
                for m in h.records.iter_mut().filter(|_| h.group == r.group) {
                    m.ended = None;
                    m.wanted.clear();
                }
            }
            Ok(())
        }
        fn unfinished(&self, r: &Removal) -> Option<Unfinished> {
            r.unfinished(|m| Some(m.clone()), |_| false)
        }
        fn settled(&self, m: &Manifest) -> Option<Manifest> {
            let mut m = m.clone();
            for i in m.items.iter_mut().filter(|i| i.state == State::Moving) {
                i.state = State::Skipped;
            }
            Some(m)
        }
        fn needs_tidying(&self) -> bool {
            set("RESIDUE_PREVIEW_TIDY").is_some()
        }
        fn tidy(&self) {
            pause();
        }
        fn save_copy(&self, _: &Kept, _: &Path) -> Result<(u64, usize), OpError> {
            Ok((12, 0))
        }
        fn drive_of(&self, _: &Manifest) -> Option<char> {
            Some('C')
        }
        fn ignore_path(&self) -> Option<PathBuf> {
            Some(std::env::temp_dir().join(format!("residue-preview-{}.json", std::process::id())))
        }
        fn history(&self) -> OwnerHistory {
            let mut h = OwnerHistory::new();
            if !CLEARED.load(std::sync::atomic::Ordering::SeqCst) {
                for (path, app, day) in [
                    (r"C:\Program Files\Harbor Lane", "Harbor Lane", "2026-12-26"),
                    (
                        r"C:\Users\Ann\AppData\Roaming\Quillmark",
                        "Quillmark",
                        "2026-12-26",
                    ),
                    (
                        r"C:\Users\Ann\AppData\Local\Pixelforge",
                        "Pixelforge",
                        "2026-11-02",
                    ),
                ] {
                    h.record(path, app, day, false);
                }
            }
            h
        }
        fn clear_history(&self) {
            CLEARED.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        fn copy_of(&self, _: &Removal, _: Scope, _: u32) -> Option<PathBuf> {
            None
        }
    }
}
