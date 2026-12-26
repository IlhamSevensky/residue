//! What the window needs from the removal engine: the real one on Windows, and a
//! made-up one elsewhere, so the screens can be worked on and tested anywhere.

use std::path::PathBuf;

use residue_core::app::AppRecord;
use residue_core::history::OwnerHistory;
use residue_core::{Finding, Target};
use residue_removal::{Entry, OpError, Outcome, Picked, Removal, Scope, Watch};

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
    fn ignore_path(&self) -> Option<PathBuf>;
    /// Which installed app used which folder, as earlier scans saw it.
    fn history(&self) -> OwnerHistory;
    fn clear_history(&self);
    /// Folder that holds a quarantined item.
    fn copy_of(&self, r: &Removal, scope: Scope, n: u32) -> Option<PathBuf>;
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
    use residue_removal::{Item, Manifest, Phase, State};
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
            HELD.lock()
                .unwrap()
                .iter()
                .rev()
                .cloned()
                .map(Entry::Removal)
                .collect()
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
                    manifest_version: 1,
                    batch: format!("{group}{s:?}"),
                    group: group.clone(),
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
                            note: None,
                        })
                        .collect(),
                };
                for i in 0..m.items.len() {
                    if watch.stop() {
                        m.items[i].state = State::Skipped;
                        m.items[i].note = Some("Stopped before this item.".into());
                        continue;
                    }
                    m.items[i].state = State::Moving;
                    watch.progress(&m);
                    pause();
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
            _: &dyn Watch,
        ) -> Vec<Trouble> {
            pause();
            let mut held = HELD.lock().unwrap();
            let mut out = Vec::new();
            for mine in held.iter_mut().filter(|h| h.group == r.group) {
                for m in &mut mine.records {
                    for i in m.items.iter_mut().filter(|i| i.state.held()) {
                        if which.is_some_and(|w| !w.contains(&(m.scope, i.n))) {
                            continue;
                        }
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
        fn settle(&self, _: &Removal, _: &dyn Watch) -> Result<(), OpError> {
            Ok(())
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
                    h.record(path, app, day);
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
