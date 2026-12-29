//! The record of one removal, `manifest.json`, and what is saved per item.

use residue_core::channel::Channel;
use residue_core::inside::CacheFolder;
use residue_core::{EvidenceClass, Finding, FolderFacts, Target};
use serde::{Deserialize, Serialize};

/// Bump when the meaning of a field changes (see CONTRIBUTING.md, Format versions).
/// Version 2 added [`State::Restoring`]; records of version 1 are read as they are.
pub const MANIFEST_VERSION: u32 = 2;

/// Whose store a removal is recorded in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    /// The signed-in user's own files and `HKCU`. Never needs an administrator.
    User,
    /// Program Files, ProgramData, `HKLM`, services and tasks.
    Machine,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Not touched yet.
    Pending,
    /// The undo record is on disk; the item may or may not be gone. Only seen
    /// after a crash.
    Moving,
    /// In quarantine.
    Moved,
    /// A crash left it half removed or half restored. Restoring fills in what is
    /// missing.
    Partial,
    /// On its way back; it may or may not be there already. Only seen after a crash.
    Restoring,
    /// Stayed where it was; `note` says why.
    Skipped,
    /// Back in its original place.
    Restored,
    /// Deleted permanently from quarantine.
    Deleted,
}

impl State {
    /// Whether quarantine still holds something for this item.
    pub fn held(self) -> bool {
        matches!(
            self,
            State::Moving | State::Moved | State::Partial | State::Restoring
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    /// 1-based number, also the name of the item's folder under `items`.
    pub n: u32,
    pub state: State,
    pub target: Target,
    pub app: String,
    pub class: EvidenceClass,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
    /// SHA-256 of the item's `saved.json`, set once that is written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_sha256: Option<String>,
    /// Whether what it starts already lay where someone who isn't an administrator could
    /// have put another program. Only for items for everyone; `None` in older records.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_to_others: Option<bool>,
    /// Which programs those were, in small letters. Empty in older records.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub open_programs: Vec<String>,
    /// What had the names that others can take on the way to the programs it starts, or to the
    /// folder itself.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub homes: Vec<Home>,
    /// Why it was skipped or could not be restored, in plain words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// A file or folder, and what tells it from another one that has its name later.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Home {
    /// In small letters.
    pub path: String,
    pub id: String,
}

/// Why a removal or a restore ended before its last item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ended {
    /// The person stopped it.
    Asked,
    /// The window was closed.
    Closed,
    /// Windows shut down, restarted or signed the person out.
    Shutdown,
    /// No space left on the drive.
    Full,
    /// Something went wrong, in plain words.
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub manifest_version: u32,
    pub batch: String,
    /// The same for both halves of one removal: what this user owns and what
    /// needed an administrator are recorded in different places.
    pub group: String,
    /// In the administrators' half, the batch of the person's own half. Any program of the
    /// person can write a record with the same group, but not one here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partner: Option<String>,
    pub tool_version: String,
    pub channel: Channel,
    pub scope: Scope,
    pub created_at: String,
    /// Why the last removal or restore of these items stopped early.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<Ended>,
    /// The items a restore that hasn't finished was asked to bring back.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wanted: Vec<u32>,
    pub items: Vec<Item>,
}

impl Manifest {
    pub fn held(&self) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(|i| i.state.held())
    }

    /// Bytes of files this removal still keeps on disk.
    pub fn held_bytes(&self) -> u64 {
        self.held().filter_map(|i| i.size_bytes).sum()
    }

    /// Whether a crash or power cut stopped this removal, or a restore of it, in the
    /// middle, so the record doesn't say what really happened.
    pub fn interrupted(&self) -> bool {
        let half = |i: &Item| matches!(i.state, State::Pending | State::Moving | State::Restoring);
        // A restore that got to its end wants nothing any more.
        let between = self.ended.is_none() && !self.to_restore().is_empty();
        self.items.iter().any(half) || between
    }

    /// The items a restore that stopped early still has to bring back.
    pub fn to_restore(&self) -> Vec<u32> {
        self.held()
            .filter(|i| self.wanted.contains(&i.n))
            .map(|i| i.n)
            .collect()
    }
}

/// Which store an item belongs to, from the target alone. `own` are the folders of the
/// signed-in user: the profile, and a desktop or Start menu that was moved out of it.
pub fn scope_of(target: &Target, own: &[String]) -> Scope {
    use residue_core::Hive;
    match target {
        Target::File { path } | Target::Folder { path } | Target::Shortcut { path }
            if own.iter().any(|o| residue_core::paths::is_within(path, o)) =>
        {
            Scope::User
        }
        Target::RegKey { hive, .. } | Target::RegValue { hive, .. }
            if *hive == Hive::CurrentUser =>
        {
            Scope::User
        }
        _ => Scope::Machine,
    }
}

/// What is saved so an item can come back. Written to the item's `saved.json`
/// before the item is touched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Saved {
    /// The file or folder itself waits in the item's folder under `name`.
    Path {
        name: String,
    },
    RegKey {
        key: KeySnapshot,
    },
    RegValue {
        value: ValueSnapshot,
    },
    Task {
        xml: String,
        #[serde(default)]
        sddl: Option<String>,
    },
    Service {
        service: Box<ServiceSnapshot>,
    },
}

/// A registry key with everything below it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeySnapshot {
    pub name: String,
    /// The key's class, which nearly no key has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
    /// Owner, group and permissions, as an SDDL string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sddl: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<ValueSnapshot>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<KeySnapshot>,
}

/// One registry value, kept as raw type and bytes so nothing is lost in between.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValueSnapshot {
    /// Empty for the key's default value.
    pub name: String,
    pub vtype: u32,
    #[serde(with = "hex")]
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceSnapshot {
    pub name: String,
    pub display_name: String,
    pub service_type: u32,
    pub start_type: u32,
    pub error_control: u32,
    /// Command line, exactly as stored.
    pub image_path: String,
    pub load_order_group: String,
    pub dependencies: Vec<String>,
    /// `LocalSystem` or another built-in account; named accounts are refused.
    pub account: String,
    pub description: String,
    pub delayed_auto_start: bool,
    #[serde(default)]
    pub sddl: Option<String>,
    /// The service's whole key, for everything the fields above don't cover
    /// (`Parameters`, failure actions, triggers).
    pub key: KeySnapshot,
}

impl KeySnapshot {
    /// Whether everything that exists in `now` is the same in `self`: a half
    /// removed key can then be completed without overwriting anything.
    pub fn covers(&self, now: &KeySnapshot) -> bool {
        let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
        now.values.iter().all(|v| {
            self.values
                .iter()
                .any(|s| same(&s.name, &v.name) && s.vtype == v.vtype && s.data == v.data)
        }) && now.keys.iter().all(|k| {
            self.keys
                .iter()
                .any(|s| same(&s.name, &k.name) && s.covers(k))
        })
    }

    /// Whether `now` and what is in both have the permissions that were saved. They come last
    /// in a restore, so a key can have all its content and still be closed to its app.
    pub fn is_open_in(&self, now: &KeySnapshot) -> bool {
        self.sddl
            .as_ref()
            .is_none_or(|s| now.sddl.as_ref() == Some(s))
            && now.keys.iter().all(|k| {
                let mut same = self
                    .keys
                    .iter()
                    .filter(|s| s.name.eq_ignore_ascii_case(&k.name));
                same.all(|s| s.is_open_in(k))
            })
    }

    /// Same content, whatever order Windows lists it in.
    pub fn same_content(&self, other: &KeySnapshot) -> bool {
        self.covers(other) && other.covers(self)
    }
}

/// A finding the user selected, as handed to the store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Picked {
    pub target: Target,
    pub app: String,
    pub class: EvidenceClass,
    #[serde(default)]
    pub size_bytes: Option<u64>,
    /// What a folder held when it was scanned.
    #[serde(default)]
    pub contents: Option<FolderFacts>,
    /// For a cache folder that goes without the rest: the folder that the scan lists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part_of: Option<String>,
}

impl Picked {
    /// Only the cache folders of what a finding found; empty when it has none.
    pub fn caches_of(f: &Finding) -> Vec<Picked> {
        let (Target::Folder { path: whole }, Some(c)) = (&f.target, &f.contents) else {
            return Vec::new();
        };
        let part = |p: &CacheFolder| Picked {
            target: Target::Folder {
                path: p.path.clone(),
            },
            app: f.app_guess.clone(),
            class: f.class,
            size_bytes: Some(p.bytes),
            contents: Some(FolderFacts {
                bytes: p.bytes,
                files: p.files,
                changed_at: p.changed_at.clone(),
                complete: true,
                ..Default::default()
            }),
            part_of: Some(whole.clone()),
        };
        c.inside.cache_folders.iter().map(part).collect()
    }

    /// The path of the folder that a scan lists for this.
    pub fn listed(&self) -> Target {
        match &self.part_of {
            Some(path) => Target::Folder { path: path.clone() },
            None => self.target.clone(),
        }
    }
}

impl From<&Finding> for Picked {
    fn from(f: &Finding) -> Self {
        Picked {
            target: f.target.clone(),
            app: f.app_guess.clone(),
            class: f.class,
            size_bytes: f.size_bytes,
            contents: f.contents.clone(),
            part_of: None,
        }
    }
}

mod hex {
    //! Bytes as a hex string, so the record stays readable text.
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(data: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&super::to_hex(data))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let text = String::deserialize(d)?;
        let bad = || serde::de::Error::custom("not hex");
        if !text.len().is_multiple_of(2) || !text.is_ascii() {
            return Err(bad());
        }
        (0..text.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&text[i..i + 2], 16).map_err(|_| bad()))
            .collect()
    }
}

pub(crate) fn to_hex(data: &[u8]) -> String {
    use std::fmt::Write;
    data.iter()
        .fold(String::with_capacity(data.len() * 2), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
}
