//! One installed app, and the record of what belongs to it.
//!
//! While an app is installed, its own entries say what is its own. After an
//! uninstall that knowledge is gone, so Residue writes it down first. Recording
//! an installation writes the same format. See `docs/app-record.md`.
//!
//! Records are JSON files in Residue's own data folder. Nothing leaves the PC.

use serde::{Deserialize, Serialize};

use crate::model::{Evidence, FolderFacts, Target};
use crate::paths::normalize;

/// Bump when the meaning of a field changes (see CONTRIBUTING.md, Format versions).
pub const APP_RECORD_VERSION: u32 = 1;

/// Where an app came from, which decides how it is uninstalled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppSource {
    /// A classic app with its own uninstall command.
    Classic,
    WindowsInstaller,
    Store,
    Steam,
    Epic,
}

impl AppSource {
    /// What the Apps screen shows.
    pub fn label(self) -> &'static str {
        match self {
            AppSource::Classic | AppSource::WindowsInstaller => "Windows",
            AppSource::Store => "Store",
            AppSource::Steam => "Steam",
            AppSource::Epic => "Epic Games",
        }
    }
}

/// Enough to know an app again: what a record says about whose it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppIdentity {
    /// Stable between scans: `HKLM:64:<key>`, `HKCU:64:<key>`, `STORE:<family>`,
    /// `STEAM:<app id>`, `EPIC:<app name>`, or `RECORDED:<name>` for an
    /// installation that registered nothing.
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub publisher: String,
    #[serde(default)]
    pub version: String,
    pub source: AppSource,
    /// Installed for everyone on this PC, not only for the current user.
    #[serde(default)]
    pub all_users: bool,
}

/// How a record came to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordOrigin {
    /// Read from the app's own entries right before it was uninstalled.
    BeforeUninstall,
    /// Seen while its installer ran.
    InstallRecording,
}

/// Where the uninstall stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum RecordState {
    /// The app is installed; nothing was started.
    Installed,
    /// The uninstaller was started and its end was not seen (yet).
    Uninstalling,
    /// Windows finishes at the next restart. `booted_at` is when the PC had
    /// last started then, and `up_seconds` for how long it had been running, so a
    /// later start can be told apart.
    AwaitingRestart {
        booted_at: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        up_seconds: Option<u64>,
    },
    /// The app is gone, or is treated as gone because its uninstaller is missing
    /// or failed (`without_uninstaller`).
    Gone { without_uninstaller: bool },
}

/// One thing that belongs to the app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordItem {
    pub target: Target,
    /// Why Residue says it is the app's.
    pub evidence: Vec<Evidence>,
    /// Names of other installed apps that use it too.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub used_by: Vec<String>,
    /// What was inside when the record was made, for folders.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contents: Option<FolderFacts>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppRecord {
    pub record_version: u32,
    pub tool_version: String,
    pub app: AppIdentity,
    pub origin: RecordOrigin,
    /// RFC 3339.
    pub recorded_at: String,
    #[serde(flatten)]
    pub state: RecordState,
    pub items: Vec<RecordItem>,
    /// Sources that could not be read, in plain words. Empty when all were.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_read: Vec<String>,
    /// New during the installation, but not seen being made by it. Kept apart so
    /// that nobody takes them for the app's own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unconfirmed: Vec<RecordItem>,
    /// The recorded installations and updates, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub installs: Vec<InstallNote>,
    /// Programs in the recorded folders. For an app that is not in Installed
    /// apps, they tell whether it is still there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub programs: Vec<String>,
    /// What the app's folders and settings are called: its name and those of its
    /// programs and folder, in small letters without spaces. For another look
    /// after the uninstall, when the programs are gone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<String>,
    /// Recorded on its own, and nobody has looked at it yet.
    #[serde(default, skip_serializing_if = "is_false")]
    pub unseen: bool,
}

/// One recorded installation or update.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallNote {
    /// RFC 3339.
    pub started_at: String,
    pub finished_at: String,
    /// File name of the setup program, when one was chosen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<String>,
    /// Where that file was. It is only a setup, so it doesn't count as a program
    /// that still uses the app's folders.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup_path: Option<String>,
    #[serde(default)]
    pub version: String,
    /// False when something could not be seen; `not_read` says what.
    pub complete: bool,
    /// The recorder noticed it on its own; nobody started a recording.
    #[serde(default, skip_serializing_if = "is_false")]
    pub automatic: bool,
}

fn is_false(b: &bool) -> bool {
    !b
}

impl AppRecord {
    pub fn new(app: AppIdentity, origin: RecordOrigin, recorded_at: String) -> Self {
        AppRecord {
            record_version: APP_RECORD_VERSION,
            tool_version: crate::channel::version(),
            app,
            origin,
            recorded_at,
            state: RecordState::Installed,
            items: Vec::new(),
            not_read: Vec::new(),
            unconfirmed: Vec::new(),
            installs: Vec::new(),
            programs: Vec::new(),
            names: Vec::new(),
            unseen: false,
        }
    }

    /// Reads a stored record; `None` when it is damaged or from another format.
    pub fn from_json(text: &str) -> Option<Self> {
        serde_json::from_str::<AppRecord>(text)
            .ok()
            .filter(|r| r.record_version == APP_RECORD_VERSION)
    }

    /// Adds an item, or its reasons when the thing is already there.
    pub fn add(&mut self, item: RecordItem) {
        match self
            .items
            .iter_mut()
            .find(|i| same_target(&i.target, &item.target))
        {
            Some(have) => {
                for e in item.evidence {
                    if !have.evidence.contains(&e) {
                        have.evidence.push(e);
                    }
                }
                for u in item.used_by {
                    if !have.used_by.contains(&u) {
                        have.used_by.push(u);
                    }
                }
                if have.contents.is_none() {
                    have.contents = item.contents;
                }
            }
            None => self.items.push(item),
        }
    }

    /// Takes over what an earlier record of the same app knew, such as one made
    /// while it was installed.
    pub fn take_over(&mut self, earlier: AppRecord) {
        self.unseen |= earlier.unseen;
        for i in earlier.items {
            self.add(i);
        }
        for i in earlier.unconfirmed {
            if !self.has(&i.target) && !self.unconfirmed.contains(&i) {
                self.unconfirmed.push(i);
            }
        }
        for n in earlier.installs {
            if !self.installs.contains(&n) {
                self.installs.push(n);
            }
        }
        self.installs
            .sort_by(|a, b| a.started_at.cmp(&b.started_at));
        for p in earlier.programs {
            if !self.programs.contains(&p) {
                self.programs.push(p);
            }
        }
        for n in earlier.names {
            if !self.names.contains(&n) {
                self.names.push(n);
            }
        }
    }

    /// The setup files of its recorded installations, by full path. Empty for an
    /// app without a line in Installed apps, whose "setup" may be the app itself.
    pub fn setup_files(&self) -> impl Iterator<Item = &str> {
        let known = !self.app.id.starts_with("RECORDED:");
        let paths = self.installs.iter().filter_map(|n| n.setup_path.as_deref());
        paths.filter(move |p| known && !self.programs.iter().any(|q| normalize(q) == normalize(p)))
    }

    pub fn has(&self, target: &Target) -> bool {
        self.items.iter().any(|i| same_target(&i.target, target))
    }

    /// File name for this app's record. The readable part is only for people;
    /// the number keeps two apps apart.
    pub fn file_name(id: &str) -> String {
        let mut words = String::new();
        for c in id.chars() {
            if c.is_ascii_alphanumeric() {
                words.push(c.to_ascii_lowercase());
            } else if !words.ends_with('-') {
                words.push('-');
            }
            if words.len() >= 60 {
                break;
            }
        }
        // FNV-1a: small, and the same on every run and version.
        let hash = id
            .to_lowercase()
            .bytes()
            .fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
                (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
            });
        format!("{}-{hash:016x}.json", words.trim_matches('-'))
    }
}

/// Whether two targets are the same thing. Windows ignores upper and lower case
/// in all of these names.
pub fn same_target(a: &Target, b: &Target) -> bool {
    use Target::*;
    let eq = |x: &str, y: &str| normalize(x) == normalize(y);
    match (a, b) {
        (File { path: x }, File { path: y })
        | (Folder { path: x }, Folder { path: y })
        | (Shortcut { path: x }, Shortcut { path: y })
        | (Service { name: x }, Service { name: y })
        | (Task { path: x }, Task { path: y }) => eq(x, y),
        (
            RegKey {
                hive: h1,
                view: v1,
                key: k1,
            },
            RegKey {
                hive: h2,
                view: v2,
                key: k2,
            },
        ) => h1 == h2 && v1 == v2 && eq(k1, k2),
        (
            RegValue {
                hive: h1,
                view: v1,
                key: k1,
                name: n1,
            },
            RegValue {
                hive: h2,
                view: v2,
                key: k2,
                name: n2,
            },
        ) => h1 == h2 && v1 == v2 && eq(k1, k2) && n1.eq_ignore_ascii_case(n2),
        _ => false,
    }
}

/// How an app's uninstall is started.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum UninstallWay {
    /// The command line the app registered, unchanged.
    Command(String),
    /// Windows Installer, by product code (with braces).
    Msi(String),
    /// A Store app, by its package's full name.
    Package(String),
    /// Steam asks the user itself; the number is the game's app id.
    Steam(String),
    /// The Epic Games Launcher, where the user presses Uninstall.
    EpicLauncher,
    /// There is no uninstaller, or its file is gone.
    Missing,
}

/// One row of the Apps screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstalledApp {
    pub identity: AppIdentity,
    /// The app's own figure; its real folder is measured only when asked.
    pub size_bytes: Option<u64>,
    /// `YYYY-MM-DD`.
    pub installed_on: Option<String>,
    pub install_dir: Option<String>,
    pub way: UninstallWay,
    /// Why Residue doesn't uninstall it, or `None` when it does.
    pub refused: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{EvidenceKind, Hive, RegView};

    fn item(target: Target, kind: EvidenceKind) -> RecordItem {
        RecordItem {
            target,
            evidence: vec![Evidence::new(kind, "d")],
            used_by: vec![],
            contents: None,
        }
    }

    fn record() -> AppRecord {
        AppRecord::new(
            AppIdentity {
                id: "HKLM:64:Orbitcast_is1".into(),
                name: "Orbitcast".into(),
                publisher: "Orbitcast Labs".into(),
                version: "4.2".into(),
                source: AppSource::Classic,
                all_users: true,
            },
            RecordOrigin::BeforeUninstall,
            "2026-12-26T14:00:00Z".into(),
        )
    }

    #[test]
    fn reasons_for_the_same_thing_are_joined() {
        let mut r = record();
        let folder = |p: &str| Target::Folder { path: p.into() };
        r.add(item(folder(r"C:\Apps\Orbit"), EvidenceKind::InstallFolder));
        r.add(item(
            folder(r"c:\apps\orbit\"),
            EvidenceKind::CreatedDuringInstall,
        ));
        assert_eq!(r.items.len(), 1);
        assert_eq!(r.items[0].evidence.len(), 2);
        let mut again = record();
        again.take_over(r);
        assert!(again.has(&folder(r"C:\APPS\ORBIT")));
        assert!(!again.has(&folder(r"C:\Apps\Orbiter")));
    }

    #[test]
    fn round_trip_keeps_the_state_flat() {
        for state in [
            RecordState::Installed,
            RecordState::Uninstalling,
            RecordState::AwaitingRestart {
                booted_at: "2026-12-26T01:00:00Z".into(),
                up_seconds: Some(4000),
            },
            RecordState::Gone {
                without_uninstaller: true,
            },
        ] {
            let mut r = record();
            r.state = state;
            r.add(item(
                Target::RegKey {
                    hive: Hive::LocalMachine,
                    view: RegView::Native64,
                    key: "K".into(),
                },
                EvidenceKind::UninstallEntry,
            ));
            let text = serde_json::to_string(&r).unwrap();
            assert!(text.contains(r#""state":""#), "{text}");
            assert_eq!(AppRecord::from_json(&text), Some(r));
        }
        assert_eq!(AppRecord::from_json("{}"), None);
        let newer = serde_json::to_string(&record())
            .unwrap()
            .replace(r#""record_version":1"#, r#""record_version":9"#);
        assert_eq!(AppRecord::from_json(&newer), None);
    }

    #[test]
    fn file_names_are_plain_and_differ() {
        let a = AppRecord::file_name("HKLM:64:Orbitcast_is1");
        assert!(a.starts_with("hklm-64-orbitcast-is1-") && a.ends_with(".json"));
        assert_eq!(a, AppRecord::file_name("hklm:64:orbitcast_IS1"));
        assert_ne!(a, AppRecord::file_name("HKLM:32:Orbitcast_is1"));
        assert_ne!(
            AppRecord::file_name("STORE:é"),
            AppRecord::file_name("STORE:ü")
        );
    }
}
