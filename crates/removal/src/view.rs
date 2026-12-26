//! The quarantine list, as people see it: one entry per removal, even when half
//! of it is in the administrators' store.

use std::path::PathBuf;

use residue_quarantine::{Ended, Item, Listed, Manifest, Scope, State};

/// After this many days Residue reminds the user; it never deletes by itself.
pub const REMIND_AFTER_DAYS: u32 = 30;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    Removal(Removal),
    Damaged {
        scope: Scope,
        batch: String,
        folder: PathBuf,
        why: String,
        /// Made by a newer Residue, so nothing is wrong with it.
        newer: bool,
    },
}

/// What the start of Residue has to say about a removal that didn't come to its end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unfinished {
    /// A restore, not a removal.
    pub restoring: bool,
    pub why: Ended,
    pub done: usize,
    pub all: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removal {
    pub group: String,
    pub created_at: String,
    pub records: Vec<Manifest>,
}

impl Removal {
    /// Everything still kept, with the store it is in.
    pub fn held(&self) -> impl Iterator<Item = (Scope, &Item)> {
        self.records
            .iter()
            .flat_map(|m| m.held().map(move |i| (m.scope, i)))
    }

    pub fn held_bytes(&self) -> u64 {
        self.records.iter().map(Manifest::held_bytes).sum()
    }

    pub fn interrupted(&self) -> bool {
        self.records.iter().any(Manifest::interrupted)
    }

    /// Whether, and how, this removal or a restore of it was cut off. `settled` says
    /// what really happened to a half, and `restarted` whether Windows has started since,
    /// for one that ended without a word.
    pub fn unfinished(
        &self,
        settled: impl Fn(&Manifest) -> Option<Manifest>,
        restarted: impl Fn(&Manifest) -> bool,
    ) -> Option<Unfinished> {
        let cut = self.records.iter().find(|m| was_cut(m))?;
        let why = match &cut.ended {
            Some(e) if !cut.interrupted() => e.clone(),
            _ if restarted(cut) => Ended::Shutdown,
            _ => Ended::Closed,
        };
        let restoring = !cut.wanted.is_empty();
        let now: Vec<Manifest> = self
            .records
            .iter()
            .map(|m| settled(m).unwrap_or_else(|| m.clone()))
            .collect();
        let items = || now.iter().flat_map(|m| &m.items);
        let (mut done, mut all) = (0, 0);
        for i in items().filter(|i| i.state != State::Deleted) {
            all += 1;
            done += usize::from(if restoring {
                i.state == State::Restored
            } else {
                i.state.held()
            });
        }
        Some(Unfinished {
            restoring,
            why,
            done,
            all,
        })
    }

    pub fn was_cut(&self) -> bool {
        self.records.iter().any(was_cut)
    }

    /// The items that a restore which was cut off still has to bring back.
    pub fn to_restore(&self) -> Vec<(Scope, u32)> {
        let of = |m: &Manifest| m.to_restore().into_iter().map(|n| (m.scope, n)).collect();
        self.records
            .iter()
            .flat_map(|m| -> Vec<_> { of(m) })
            .collect()
    }

    pub fn needs_admin(&self) -> bool {
        self.records.iter().any(|m| m.scope == Scope::Machine)
    }

    pub fn days_old(&self, now: std::time::SystemTime) -> u32 {
        residue_core::time::days_since(&self.created_at, now).unwrap_or(0)
    }
}

/// Whether a removal, or a restore of it, ended before its last item without the person
/// having been told.
fn was_cut(m: &Manifest) -> bool {
    m.interrupted() || matches!(m.ended, Some(Ended::Closed | Ended::Shutdown))
}

/// Joins the two stores' lists, newest first, damaged records last.
pub fn merge(lists: Vec<(Scope, Vec<Listed>)>) -> Vec<Entry> {
    let mut removals: Vec<Removal> = Vec::new();
    let mut damaged = Vec::new();
    for (scope, list) in lists {
        for l in list {
            match l {
                Listed::Batch(m) => match removals.iter_mut().find(|r| r.group == m.group) {
                    Some(r) => {
                        if m.created_at < r.created_at {
                            r.created_at = m.created_at.clone();
                        }
                        r.records.push(m);
                    }
                    None => removals.push(Removal {
                        group: m.group.clone(),
                        created_at: m.created_at.clone(),
                        records: vec![m],
                    }),
                },
                Listed::Damaged {
                    batch,
                    folder,
                    why,
                    newer,
                } => damaged.push(Entry::Damaged {
                    scope,
                    batch,
                    folder,
                    why,
                    newer,
                }),
            }
        }
    }
    removals.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    removals
        .into_iter()
        .map(Entry::Removal)
        .chain(damaged)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use residue_core::{channel::Channel, EvidenceClass, Target};
    use residue_quarantine::MANIFEST_VERSION;

    fn record(group: &str, scope: Scope, at: &str, bytes: u64) -> Listed {
        Listed::Batch(Manifest {
            manifest_version: MANIFEST_VERSION,
            batch: format!("{group}{scope:?}"),
            group: group.into(),
            tool_version: String::new(),
            channel: Channel::Staging,
            scope,
            created_at: at.into(),
            ended: None,
            wanted: Vec::new(),
            items: vec![Item {
                n: 1,
                state: State::Moved,
                target: Target::Service { name: "x".into() },
                app: "Old".into(),
                class: EvidenceClass::Proof,
                size_bytes: Some(bytes),
                saved_sha256: None,
                note: None,
            }],
        })
    }

    #[test]
    fn both_halves_of_a_removal_are_one_entry() {
        let list = merge(vec![
            (
                Scope::User,
                vec![
                    record("a", Scope::User, "2026-12-01T00:00:00Z", 5),
                    record("b", Scope::User, "2026-12-20T00:00:00Z", 1),
                ],
            ),
            (
                Scope::Machine,
                vec![
                    Listed::Damaged {
                        batch: "z".into(),
                        folder: PathBuf::new(),
                        why: "w".into(),
                        newer: false,
                    },
                    record("a", Scope::Machine, "2026-12-01T00:00:09Z", 7),
                ],
            ),
        ]);
        let Entry::Removal(b) = &list[0] else {
            panic!()
        };
        let Entry::Removal(a) = &list[1] else {
            panic!()
        };
        assert_eq!((b.group.as_str(), b.needs_admin()), ("b", false));
        assert_eq!((a.held_bytes(), a.needs_admin()), (12, true));
        assert_eq!(a.held().count(), 2);
        assert!(matches!(list[2], Entry::Damaged { .. }));
    }
}
