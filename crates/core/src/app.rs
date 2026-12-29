//! One installed app, and the record of what belongs to it.
//!
//! While an app is installed, its own entries say what is its own. After an
//! uninstall that knowledge is gone, so Residue writes it down first. Recording
//! an installation writes the same format. See `docs/app-record.md`.
//!
//! Records are JSON files in Residue's own data folder. Nothing leaves the PC.

use std::collections::HashMap;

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
    /// It comes from a file that anyone could have written, so what it says is no proof.
    #[serde(default, skip_serializing_if = "is_false")]
    pub doubted: bool,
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
    /// It isn't as Residue wrote it, so anyone can have written it, see [`AppRecord::doubt`].
    #[serde(default, skip_serializing_if = "is_false")]
    pub doubted: bool,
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

/// How it is remembered, where only administrators can write, which records are Residue's
/// own. Any program of the person can change the files themselves.
pub struct Seals {
    /// Remembers the fingerprint of a record by the name of its file, or forgets it.
    pub put: fn(&str, Option<&str>),
    /// Whether this is the fingerprint that was remembered.
    pub holds: fn(&str, &str) -> bool,
}

static SEALS: std::sync::OnceLock<Seals> = std::sync::OnceLock::new();

/// Says how records are sealed on this system. Without it every record counts as Residue's.
pub fn seal_with(seals: Seals) {
    let _ = SEALS.set(seals);
}

/// Whether these bytes in the file called `file` are sealed as Residue's own. Without a seal
/// store (as in tests), everything counts as Residue's, as records do. Used for files other
/// than records, such as the owner history, which a program of the person's can also write.
pub fn blob_is_ours(file: &str, bytes: &[u8]) -> bool {
    let digest = crate::release::hex(&crate::release::sha256(bytes));
    SEALS.get().is_none_or(|s| (s.holds)(file, &digest))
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
            doubted: false,
        }
    }

    /// Reads a stored record; `None` when it is damaged or from another format.
    pub fn from_json(text: &str) -> Option<Self> {
        serde_json::from_str::<AppRecord>(text)
            .ok()
            .filter(|r| r.record_version == APP_RECORD_VERSION)
    }

    /// Reads the record in the file called `file`. When it isn't as Residue wrote it, every
    /// item is [doubted](RecordItem::doubted).
    pub fn read(file: &str, bytes: &[u8]) -> Option<Self> {
        let mut r = Self::from_json(std::str::from_utf8(bytes).ok()?)?;
        let digest = || crate::release::hex(&crate::release::sha256(bytes));
        r.items.truncate(MOST_ITEMS);
        r.unconfirmed.truncate(MOST_ITEMS);
        if SEALS.get().is_some_and(|s| !(s.holds)(file, &digest())) {
            r.doubt();
        }
        Some(r)
    }

    /// Call it when these bytes are in the file called `file`.
    pub fn seal(file: &str, bytes: &[u8]) {
        if let Some(s) = SEALS.get() {
            let digest = crate::release::hex(&crate::release::sha256(bytes));
            (s.put)(file, Some(&digest));
        }
    }

    /// Call it when that file is gone.
    pub fn forget_seal(file: &str) {
        if let Some(s) = SEALS.get() {
            (s.put)(file, None);
        }
    }

    pub fn doubt(&mut self) {
        self.names.clear();
        for n in &mut self.installs {
            n.setup_path = None;
        }
        self.doubted = true;
        let all = self.items.iter_mut().chain(&mut self.unconfirmed);
        all.for_each(|i| i.doubted = true);
    }

    /// Adds an item, or its reasons when the thing is already there. A doubted one adds to
    /// one that isn't only that it was seen during an installation.
    pub fn add(&mut self, item: RecordItem) {
        let mut all = self.items.iter_mut();
        match all.find(|i| same_target(&i.target, &item.target)) {
            Some(have) => have.merge(item),
            None => self.items.push(item),
        }
    }

    /// Keeps only what was seen during an installation. The other reasons say how things
    /// were when the record was made: the app can have been in another folder then, and an
    /// entry can start something else by now.
    pub fn only_seen(&mut self) {
        let seen = |e: &Evidence| e.kind.is_from_a_recording();
        for i in &mut self.items {
            i.evidence.retain(seen);
        }
        self.items.retain(|i| !i.evidence.is_empty());
    }

    /// The app of an uninstall that waited is gone. Nobody looked at it right before when a new
    /// recording of its setup came in between, and a recording alone is never enough.
    pub fn is_gone_now(&mut self) {
        if self.origin == RecordOrigin::InstallRecording {
            self.only_seen();
        }
        self.state = RecordState::Gone {
            without_uninstaller: false,
        };
    }

    /// Takes over what an earlier record of the same app knew, such as one made
    /// while it was installed.
    pub fn take_over(&mut self, earlier: AppRecord) {
        self.unseen |= earlier.unseen;
        // Looked up and not compared one by one: there can be thousands.
        let names = |all: &[RecordItem]| -> HashMap<String, usize> {
            let all = all.iter().enumerate();
            all.map(|(i, r)| (name_of_target(&r.target), i)).collect()
        };
        let mut known = names(&self.items);
        for i in earlier.items {
            let name = name_of_target(&i.target);
            match known.get(&name) {
                Some(&at) => self.items[at].merge(i),
                None if self.items.len() < MOST_ITEMS => {
                    known.insert(name, self.items.len());
                    self.items.push(i);
                }
                None => {}
            }
        }
        let mut unsure = names(&self.unconfirmed);
        for i in earlier.unconfirmed {
            let name = name_of_target(&i.target);
            let is_new = !known.contains_key(&name) && !unsure.contains_key(&name);
            if is_new && self.unconfirmed.len() < MOST_ITEMS {
                unsure.insert(name, self.unconfirmed.len());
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
        // Whoever wrote that one can have named programs of other apps.
        let programs = match earlier.doubted {
            true => Vec::new(),
            false => earlier.programs,
        };
        for p in programs {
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

/// Equal for two targets exactly when they are the same thing: see [`same_target`].
pub fn name_of_target(t: &Target) -> String {
    let (kind, hive, view, path, name) = match t {
        Target::File { path } => ("file", None, None, path, ""),
        Target::Folder { path } => ("folder", None, None, path, ""),
        Target::Shortcut { path } => ("shortcut", None, None, path, ""),
        Target::Service { name } => ("service", None, None, name, ""),
        Target::Task { path } => ("task", None, None, path, ""),
        Target::RegKey { hive, view, key } => ("key", Some(hive), Some(view), key, ""),
        Target::RegValue {
            hive,
            view,
            key,
            name,
        } => ("value", Some(hive), Some(view), key, name.as_str()),
    };
    let (path, name) = (normalize(path), normalize(name));
    format!("{kind}\0{hive:?}\0{view:?}\0{path}\0{name}")
}

impl RecordItem {
    /// Adds what is known about the same thing from elsewhere.
    fn merge(&mut self, mut item: RecordItem) {
        let seen = |e: &Evidence| e.kind.is_from_a_recording();
        if item.doubted && !self.doubted {
            item.evidence.retain(seen);
            item.contents = None;
        } else if self.doubted && !item.doubted {
            self.evidence.retain(seen);
            self.contents = None;
            self.doubted = false;
        }
        for e in item.evidence {
            if !self.evidence.contains(&e) {
                self.evidence.push(e);
            }
        }
        for u in item.used_by {
            if !self.used_by.contains(&u) {
                self.used_by.push(u);
            }
        }
        if self.contents.is_none() {
            self.contents = item.contents;
        }
    }
}

/// More things than an app has, however often it is updated. Every one is looked at.
const MOST_ITEMS: usize = 50_000;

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
            doubted: false,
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
    fn the_name_of_a_target_tells_what_is_the_same() {
        let key = |hive, view, key: &str| Target::RegKey {
            hive,
            view,
            key: key.into(),
        };
        let (lm, cu) = (Hive::LocalMachine, Hive::CurrentUser);
        let (n, w) = (RegView::Native64, RegView::Wow32);
        let value = |key: &str, name: &str| Target::RegValue {
            hive: cu,
            view: n,
            key: key.into(),
            name: name.into(),
        };
        let path = |p: &str| p.to_string();
        let all = [
            Target::File {
                path: path(r"C:\Orbit\a"),
            },
            Target::File {
                path: path(r"c:\orbit\A"),
            },
            Target::Folder {
                path: path(r"C:\Orbit\a"),
            },
            Target::Folder {
                path: path(r"C:\Orbit\a\"),
            },
            Target::Service {
                name: path("Orbit"),
            },
            Target::Task {
                path: path("Orbit"),
            },
            key(lm, n, r"Software\Orbit"),
            key(lm, w, r"Software\Orbit"),
            key(cu, n, r"Software\Orbit"),
            key(cu, n, r"SOFTWARE\orbit"),
            value(r"Software\Orbit", "a"),
            value(r"Software\Orbit", "A"),
            value(r"Software", r"Orbit\a"),
        ];
        for a in &all {
            for b in &all {
                let same = name_of_target(a) == name_of_target(b);
                assert_eq!(same, same_target(a, b), "{a:?} {b:?}");
            }
        }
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
