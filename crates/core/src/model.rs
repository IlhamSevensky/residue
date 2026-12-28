//! The report and finding model. This is what `residue scan --json` writes.

use crate::inside::Inside;
use crate::shown::shown;
use serde::{Deserialize, Serialize};

pub const SCHEMA_VERSION: u32 = 1;

/// How strong the evidence is. Only `Proof` is ever preselected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceClass {
    /// A reference points to something that is gone.
    Proof,
    /// Linked to a proof item by path, or an exact name and publisher match.
    Strong,
    /// Unclaimed, judged by name, age and contents. Never preselected.
    Weak,
}

impl EvidenceClass {
    /// The label the app shows for this class.
    pub fn label(self) -> &'static str {
        match self {
            EvidenceClass::Proof => "Safe to remove",
            EvidenceClass::Strong => "Likely leftover",
            EvidenceClass::Weak => "Possible leftover",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Hive {
    #[serde(rename = "HKLM")]
    LocalMachine,
    #[serde(rename = "HKCU")]
    CurrentUser,
}

impl Hive {
    pub fn short(self) -> &'static str {
        match self {
            Hive::LocalMachine => "HKLM",
            Hive::CurrentUser => "HKCU",
        }
    }
}

/// Which registry view a key was read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Hash)]
#[serde(rename_all = "snake_case")]
pub enum RegView {
    Native64,
    Wow32,
}

/// What a finding would remove.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Target {
    File {
        path: String,
    },
    Folder {
        path: String,
    },
    Shortcut {
        path: String,
    },
    RegKey {
        hive: Hive,
        view: RegView,
        key: String,
    },
    RegValue {
        hive: Hive,
        view: RegView,
        key: String,
        name: String,
    },
    Service {
        name: String,
    },
    Task {
        path: String,
    },
}

impl Target {
    /// One line a person can read, such as `HKCU\Software\...\Run : OldTool`.
    pub fn display(&self) -> String {
        match self {
            Target::File { path } | Target::Folder { path } | Target::Shortcut { path } => {
                path.clone()
            }
            Target::RegKey { hive, key, .. } => format!("{}\\{}", hive.short(), key),
            Target::RegValue {
                hive, key, name, ..
            } => format!("{}\\{} : {}", hive.short(), key, name),
            Target::Service { name } => format!("Service {name}"),
            Target::Task { path } => format!("Task {path}"),
        }
    }
}

/// One reason for a finding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evidence {
    pub kind: EvidenceKind,
    /// Plain words, for the detail pane.
    pub detail: String,
}

impl Evidence {
    pub fn new(kind: EvidenceKind, detail: impl Into<String>) -> Self {
        Evidence {
            kind,
            detail: shown(&detail.into()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceKind {
    TargetMissing,
    UninstallerMissing,
    InstallLocationMissing,
    MsiProductNotRegistered,
    ServiceBinaryMissing,
    /// No installed app, service, task, shortcut or startup entry claims it.
    Unclaimed,
    /// Not changed for a long time.
    Untouched,
    /// Data of a Store app that is no longer installed for this user.
    PackageNotInstalled,
    /// Owner history: an app that used it is no longer installed.
    OwnerUninstalled,
    /// Something in it changed recently, so an app may still use it.
    RecentlyChanged,
    /// Something on this PC has a name that begins with the same letters. Another app,
    /// most likely.
    SimilarName,
    /// A folder that holds no files at all.
    EmptyFolder,
    /// The list of known apps says whose folder it is.
    KnownApp,
    /// What shows that a known app is installed is gone too.
    KnownAppGone,
    /// Windows remembers starting a program of this name that no longer exists.
    RanBefore,
    /// A cache that its tool makes again when it needs it.
    CacheOfTool,
    // From here on: why something belongs to one app (see `app::AppRecord`).
    /// The app's own line in Installed apps.
    UninstallEntry,
    /// The folder the app is installed in.
    InstallFolder,
    /// It starts a program in the app's folder.
    StartsAppProgram,
    /// It has the name of the app or one of its programs.
    NamedAfterApp,
    /// Seen while the app's installer ran.
    CreatedDuringInstall,
    /// New during an installation, but not seen being made by it. Never enough
    /// to call something the app's.
    AppearedDuringInstall,
    /// New during an installation, and uses something that the installer made.
    LinkedDuringInstall,
    /// The app was uninstalled and left it behind.
    LeftByUninstall,
    /// It names a file in the app's own folder, by its full path.
    PointsToApp,
    /// It is named after the file of one of the app's programs.
    NamedAfterProgram,
}

impl EvidenceKind {
    /// Whether only a recording of an installation says so. That alone is never sure.
    pub fn is_from_a_recording(self) -> bool {
        use EvidenceKind::*;
        matches!(
            self,
            CreatedDuringInstall | AppearedDuringInstall | LinkedDuringInstall
        )
    }
}

/// What is inside a folder, at any depth. Links are counted, never followed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderFacts {
    pub bytes: u64,
    pub files: u64,
    /// Newest change of anything in it, RFC 3339.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed_at: Option<String>,
    /// When a file in it was last written, RFC 3339. Unlike `changed_at`, taking files out
    /// doesn't change it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub written_at: Option<String>,
    /// Documents, photos, videos and saved games.
    #[serde(default)]
    pub personal: u64,
    /// Files that are only in the cloud.
    #[serde(default)]
    pub cloud: u64,
    /// Whether all of it could be read.
    pub complete: bool,
    /// How the size divides into cache, settings and personal files.
    #[serde(default, skip_serializing_if = "Inside::is_empty")]
    pub inside: Inside,
}

/// Findings that are shown apart from the leftovers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    /// The cache of a developer tool that may well still be used.
    DeveloperCache,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub id: String,
    pub target: Target,
    pub app_guess: String,
    pub class: EvidenceClass,
    pub score: u8,
    /// Whether it starts selected.
    pub would_preselect: bool,
    pub evidence: Vec<Evidence>,
    /// What it is and what breaks if it is removed, in plain words.
    pub verdict: String,
    /// Set when a protected rule applies; the item is shown but never selectable.
    pub protected: Option<String>,
    /// Set when Residue lists the item but doesn't remove things of its kind or
    /// in its place; says why.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view_only: Option<String>,
    /// Size on disk for folders, when it could be measured.
    #[serde(default)]
    pub size_bytes: Option<u64>,
    /// What is inside, for folders. A removal checks that it is still the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contents: Option<FolderFacts>,
    /// Set when it is not a leftover, but listed in a group of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<Group>,
    /// The programs it starts that are still there. Only for deciding what goes with what.
    #[serde(skip)]
    pub starts: Vec<String>,
}

impl Finding {
    pub fn new(
        target: Target,
        app_guess: String,
        class: EvidenceClass,
        score: u8,
        evidence: Vec<Evidence>,
        verdict: String,
    ) -> Self {
        Finding {
            id: String::new(),
            target,
            app_guess: shown(&app_guess),
            class,
            score,
            would_preselect: false,
            evidence,
            verdict: shown(&verdict),
            protected: None,
            view_only: None,
            size_bytes: None,
            contents: None,
            group: None,
            starts: Vec::new(),
        }
    }

    /// Whether it is a developer tool's cache rather than a leftover.
    pub fn is_cache(&self) -> bool {
        self.group == Some(Group::DeveloperCache)
    }

    /// Whether it belongs under "View only" after a scan: it surely is a leftover, but
    /// Residue can't move it, so "Safe to remove" would promise too much. Weaker finds
    /// keep their label, and say on the item that they can only be viewed.
    pub fn only_viewed(&self) -> bool {
        self.class == EvidenceClass::Proof && self.protected.is_none() && self.view_only.is_some()
    }

    /// Applies the selection rule: only unprotected proof is preselected.
    pub fn settle(mut self) -> Self {
        // It can hold the name that some app gave itself.
        self.protected = self.protected.map(|why| shown(&why));
        self.would_preselect = self.class == EvidenceClass::Proof
            && self.group.is_none()
            && self.protected.is_none()
            && self.view_only.is_none();
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoverageStatus {
    Read,
    Partial,
    Skipped,
}

/// What the scan could and could not read, per source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Coverage {
    pub source: String,
    pub status: CoverageStatus,
    pub items: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl Coverage {
    /// A source that was read in full.
    pub fn read(source: impl Into<String>, items: usize) -> Self {
        Coverage {
            source: source.into(),
            status: CoverageStatus::Read,
            items,
            reason: None,
        }
    }

    /// A source that nothing was read from, and why.
    pub fn skipped(source: impl Into<String>, reason: impl Into<String>) -> Self {
        Coverage {
            source: source.into(),
            status: CoverageStatus::Skipped,
            items: 0,
            reason: Some(reason.into()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineInfo {
    pub os: String,
    pub elevated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub schema_version: u32,
    pub tool_version: String,
    /// `staging` or `prod`; added without a schema bump (new optional field).
    pub channel: crate::channel::Channel,
    pub scanned_at: String,
    pub machine: MachineInfo,
    pub coverage: Vec<Coverage>,
    pub findings: Vec<Finding>,
}

impl Report {
    /// How many leftovers of one class there are, without developer caches.
    pub fn count(&self, class: EvidenceClass) -> usize {
        let leftovers = self.findings.iter().filter(|f| f.group.is_none());
        leftovers.filter(|f| f.class == class).count()
    }

    /// Why nothing was looked for: without the list of installed apps every app would
    /// look uninstalled.
    pub fn stopped(&self) -> Option<&str> {
        let mut all = self.coverage.iter();
        let list = all.find(|c| c.source == "uninstall_entries")?;
        (list.status == CoverageStatus::Skipped)
            .then_some(list.reason.as_deref().unwrap_or("unknown"))
    }

    /// Whether running as administrator would let the scan read more.
    pub fn needs_admin(&self) -> bool {
        !self.machine.elevated
            && self
                .coverage
                .iter()
                .any(|c| c.status != CoverageStatus::Read && c.source != "steam_libraries")
    }
}
