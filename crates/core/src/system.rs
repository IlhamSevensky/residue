//! What the scanner reads from the machine, as plain data behind one trait.
//!
//! The Windows implementation lives in `residue-winsys`; tests use a fake.

use crate::model::{FolderFacts, Hive, RegView};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathState {
    Exists,
    Missing,
    /// Access denied or an I/O error. Never treated as missing.
    Unreadable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriveKind {
    Fixed,
    Removable,
    Network,
    /// The drive letter does not exist right now (unplugged, unmapped).
    Absent,
    Other,
}

/// A source that could not be read, or only in part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceError {
    pub reason: String,
}

impl SourceError {
    pub fn new(reason: impl Into<String>) -> Self {
        SourceError {
            reason: reason.into(),
        }
    }
}

/// A list read from one source, plus anything that could not be read.
#[derive(Debug, Clone)]
pub struct Read<T> {
    pub items: Vec<T>,
    /// Parts of the source that failed (for example one key with access denied).
    pub errors: Vec<String>,
}

impl<T> Default for Read<T> {
    fn default() -> Self {
        Read {
            items: Vec::new(),
            errors: Vec::new(),
        }
    }
}

impl<T> Read<T> {
    pub fn ok(items: Vec<T>) -> Self {
        Read {
            items,
            errors: Vec::new(),
        }
    }
}

/// One value under a Run or RunOnce key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunValue {
    pub hive: Hive,
    pub view: RegView,
    /// Key path under the hive, for example `Software\Microsoft\Windows\CurrentVersion\Run`.
    pub key: String,
    pub name: String,
    pub command: String,
}

/// One key under an `...\CurrentVersion\Uninstall` root.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UninstallEntry {
    pub hive: Option<Hive>,
    pub view: Option<RegView>,
    /// Full key path under the hive.
    pub key: String,
    /// The key's own name (often a product code GUID for MSI).
    pub key_name: String,
    pub display_name: String,
    pub publisher: String,
    pub install_location: String,
    pub uninstall_string: String,
    pub quiet_uninstall_string: String,
    pub windows_installer: bool,
    pub system_component: bool,
    /// Set for updates and patches (ParentKeyName or ReleaseType).
    pub is_update: bool,
    pub version: String,
    /// The app's own figure, in KB. 0 when it gives none.
    pub estimated_kb: u32,
    /// As stored, usually YYYYMMDD.
    pub install_date: String,
    /// The app's maker turned off uninstalling.
    pub no_remove: bool,
    /// As stored; often a program in the app's folder, with an icon number.
    pub display_icon: String,
}

/// A Store app installed for this user.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StorePackage {
    pub family: String,
    pub full_name: String,
    /// Name for people, when the package has a readable one.
    pub name: String,
    pub publisher: String,
    pub version: String,
    /// `YYYY-MM-DD`.
    pub installed_on: Option<String>,
    /// A shared library or language part of other packages.
    pub is_framework: bool,
    /// Signed as part of Windows.
    pub is_system: bool,
    /// The folder outside the package that holds its programs. Classic
    /// installers add such a package for their Explorer menu; it is a part of
    /// the app in that folder, not an app of its own.
    pub external: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServiceEntry {
    pub name: String,
    pub display_name: String,
    pub image_path: String,
    /// `Parameters\ServiceDll` for services hosted in svchost.
    pub service_dll: String,
    pub is_driver: bool,
}

/// Where a shortcut was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutPlace {
    StartMenu,
    Desktop,
    /// A Startup folder: the shortcut runs at sign-in.
    Startup,
}

/// One `.lnk` file in the Start menu, on the desktop or in a Startup folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutEntry {
    /// Full path of the `.lnk` file.
    pub path: String,
    pub place: ShortcutPlace,
    /// Target as stored, before environment variables are expanded. Empty for
    /// shortcuts to things that are not files (Control Panel items, web pages).
    pub target: String,
    /// Product code of a Windows Installer advertised shortcut, which has no
    /// plain target.
    pub msi_product: Option<String>,
    /// Programs and scripts that it gives to its target: `cmd.exe /c C:\Orbit\go.bat`.
    pub given: Vec<String>,
    /// The folder that the target starts in.
    pub folder: String,
}

/// One scheduled task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskEntry {
    /// Full task path, for example `\Vendor\Updater`.
    pub path: String,
    /// Program of each "start a program" action, as stored (may be quoted or
    /// hold environment variables).
    pub programs: Vec<String>,
    /// Whether it runs as the person whose Residue this is, and nobody else.
    pub mine: bool,
    /// Whether it runs as another person, and not as Windows or a group.
    pub theirs: bool,
    /// Number of actions of other kinds (COM handlers, mail, message).
    pub other_actions: usize,
}

/// One key under `...\CurrentVersion\App Paths`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPathEntry {
    pub hive: Hive,
    pub view: RegView,
    /// Full key path under the hive.
    pub key: String,
    /// The key's own name, the program's file name (for example `tool.exe`).
    pub exe_name: String,
    /// The key's default value: the program's full path, as stored.
    pub path: String,
}

/// One value under `...\CurrentVersion\SharedDLLs`: the value name is a file path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedDllEntry {
    pub hive: Hive,
    pub view: RegView,
    pub key: String,
    pub path: String,
}

/// One key under `Software\Classes\Applications`: a program in "Open with".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenWithEntry {
    pub hive: Hive,
    pub view: RegView,
    pub key: String,
    /// The key's own name, the program's file name.
    pub exe_name: String,
    /// The command of each `shell\<verb>\command`.
    pub commands: Vec<String>,
}

/// A file type (ProgID) under the current user's `Software\Classes`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgIdEntry {
    pub key: String,
    pub name: String,
    /// The command of each `shell\<verb>\command`.
    pub commands: Vec<String>,
}

/// A component, a file type for all users or an entry in Explorer's right-click menu:
/// one key under `Software\Classes`, see `protect::class_part`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassEntry {
    pub hive: Hive,
    pub view: RegView,
    pub key: String,
    /// Every program or library it starts, as stored: command lines and paths. Empty
    /// when something in it couldn't be told.
    pub commands: Vec<String>,
}

/// One value under `...\Windows NT\CurrentVersion\Fonts`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontEntry {
    pub hive: Hive,
    pub view: RegView,
    pub key: String,
    /// The font's name, the value name.
    pub name: String,
    /// The font file, as stored: a bare file name means the Windows Fonts folder.
    pub file: String,
}

/// The sound file of one event, under `AppEvents\Schemes\Apps` of the current user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SoundEntry {
    /// Full key path under the hive, ending in `.Current`. The file is its default value.
    pub key: String,
    /// The app's part of the path; `.Default` for Windows' own events.
    pub app: String,
    pub event: String,
    /// As stored; empty when the event has no sound.
    pub file: String,
}

/// One rule of Windows Firewall that is kept on this PC (not by a policy).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirewallRule {
    /// The value's name.
    pub id: String,
    /// The value: `v2.33|Action=Allow|Active=TRUE|Dir=In|App=C:\x.exe|Name=X|`.
    pub text: String,
}

/// What Windows Installer keeps about one product installed for everyone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MsiRecord {
    /// Full key path under HKLM.
    pub key: String,
    /// The product code, upper case with braces.
    pub code: String,
    pub name: String,
}

/// One folder directly inside a folder the scan looks at for leftovers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntry {
    pub path: String,
    pub name: String,
    /// A junction, symbolic link or cloud placeholder: never offered.
    pub is_link: bool,
}

/// Something that Windows keeps about programs and that names their files by full path:
/// compatibility settings, the names Explorer remembers, sources of the event log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedFiles {
    pub target: crate::model::Target,
    pub files: Vec<String>,
}

/// One file extension, a key such as `Software\Classes\.zeph`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionEntry {
    pub hive: Hive,
    pub view: RegView,
    pub key: String,
    /// Every file type it names.
    pub types: Vec<String>,
    /// It holds something else too, such as what kind of file it is.
    pub more: bool,
}

/// One value under `Software\RegisteredApplications`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisteredApp {
    pub hive: Hive,
    pub view: RegView,
    pub key: String,
    pub name: String,
    /// The key with what the app can open, below the same hive.
    pub points: String,
}

/// Everything the scan needs from the machine. All methods are read-only.
pub trait SystemView {
    fn path_state(&self, path: &str) -> PathState;
    /// Kind of the drive a full path such as `D:\Apps\x.exe` is on.
    fn drive_kind(&self, path: &str) -> DriveKind;
    fn env(&self, name: &str) -> Option<String>;
    fn run_values(&self) -> Result<Read<RunValue>, SourceError>;
    fn uninstall_entries(&self) -> Result<Read<UninstallEntry>, SourceError>;
    fn services(&self) -> Result<Read<ServiceEntry>, SourceError>;
    /// Shortcuts in the Start menu, on the desktop and in Startup folders
    /// (current user and all users).
    fn shortcuts(&self) -> Result<Read<ShortcutEntry>, SourceError>;
    /// Scheduled tasks the current user can see (all of them when elevated).
    fn tasks(&self) -> Result<Read<TaskEntry>, SourceError>;
    /// App Paths entries (where Windows finds a program by its file name).
    fn app_paths(&self) -> Result<Read<AppPathEntry>, SourceError>;
    /// SharedDLLs counters.
    fn shared_dlls(&self) -> Result<Read<SharedDllEntry>, SourceError>;
    /// Programs listed in "Open with" (`Software\Classes\Applications`).
    fn open_with(&self) -> Result<Read<OpenWithEntry>, SourceError>;
    /// File types the current user's apps registered (`HKCU\Software\Classes`).
    fn user_file_types(&self) -> Result<Read<ProgIdEntry>, SourceError>;
    /// Components, file types for all users and Explorer's menu entries.
    fn class_entries(&self) -> Result<Read<ClassEntry>, SourceError> {
        Ok(Read::default())
    }
    /// Installed fonts (machine and current user).
    fn fonts(&self) -> Result<Read<FontEntry>, SourceError>;
    /// The current user's sounds for events of Windows and apps.
    fn sounds(&self) -> Result<Read<SoundEntry>, SourceError> {
        Ok(Read::default())
    }
    /// Windows Firewall rules kept on this PC.
    fn firewall_rules(&self) -> Result<Read<FirewallRule>, SourceError> {
        Ok(Read::default())
    }
    /// What Windows Installer keeps about products installed for everyone.
    fn msi_records(&self) -> Result<Vec<MsiRecord>, SourceError> {
        Ok(Vec::new())
    }
    /// Everything besides the installed apps list that can name a folder in the
    /// Package Cache: product and bundle codes, and folders setups run from. An
    /// error when any part of it can't be read.
    fn package_refs(&self) -> Result<Vec<String>, SourceError> {
        Err(SourceError::new("not known"))
    }
    /// Folders directly inside `root` (not followed through links).
    fn list_dirs(&self, root: &str) -> Result<Vec<DirEntry>, SourceError>;
    /// Days since a folder, or anything directly in it, last changed, when known.
    fn idle_days(&self, _path: &str) -> Option<u32> {
        None
    }
    /// What is inside a folder, at any depth, without following links. `None`
    /// when it can't be opened at all.
    fn folder_facts(&self, path: &str) -> Option<FolderFacts>;
    /// When a file or folder was made, in milliseconds since 1970.
    fn made_at(&self, _path: &str) -> Option<u64> {
        None
    }
    /// Full paths of the programs running right now that this user may see.
    fn running_programs(&self) -> Result<Vec<String>, SourceError> {
        Ok(Vec::new())
    }
    /// Names of the programs that have a file in this folder open right now.
    fn open_in(&self, _path: &str) -> Vec<String> {
        Vec::new()
    }
    /// Programs Windows remembers this user starting, whether or not they still
    /// exist. The only trace of an app that was never installed.
    fn remembered_programs(&self) -> Vec<String> {
        Vec::new()
    }
    /// Package family names of Store apps installed for this user.
    fn store_families(&self) -> Result<Vec<String>, SourceError>;
    /// Store apps installed for this user, with what a list of apps needs.
    fn store_packages(&self) -> Result<Vec<StorePackage>, SourceError> {
        Ok(Vec::new())
    }
    /// The files that Windows loads into every program that uses the network.
    fn network_parts(&self) -> Vec<String> {
        Vec::new()
    }
    /// Names of the keys directly under `HKCU\Software\<vendor>`.
    fn user_vendor_keys(&self, _vendor: &str) -> Vec<String> {
        Vec::new()
    }
    /// Files Windows Installer placed for a product, as far as it keeps track.
    /// Slow: only asked for one app at a time.
    fn msi_product_files(&self, _code: &str) -> Vec<String> {
        Vec::new()
    }
    /// Files that Windows Installer placed in these folders, each with the code of its
    /// product. Slow as well, whatever the number of folders.
    fn msi_files_in(&self, _folders: &[String]) -> Vec<(String, String)> {
        Vec::new()
    }
    /// Paths that Windows moves or deletes at the next restart.
    fn restart_changes(&self) -> Vec<String> {
        Vec::new()
    }
    /// Names of the keys directly under HKCU\Software.
    fn user_software_keys(&self) -> Result<Vec<String>, SourceError>;
    /// Names of the files (not folders) directly inside `dir`. Empty when it
    /// can't be read.
    fn list_files(&self, _dir: &str) -> Vec<String> {
        Vec::new()
    }
    /// Every environment variable of this process, name and value.
    fn env_vars(&self) -> Vec<(String, String)> {
        Vec::new()
    }
    /// A small text file's contents (launcher manifests), or None.
    fn read_text(&self, _path: &str) -> Option<String> {
        None
    }
    /// Whether a key exists, by its path as Registry Editor shows it. `None`
    /// when that can't be told.
    fn key_exists(&self, _hive: Hive, _key: &str) -> Option<bool> {
        None
    }
    /// When something was last written right in this key, in milliseconds since 1970.
    fn key_written(&self, _hive: Hive, _key: &str) -> Option<u64> {
        None
    }
    /// What Windows keeps about programs, with the files it names.
    fn named_files(&self) -> Result<Read<NamedFiles>, SourceError> {
        Ok(Read::default())
    }
    /// File extensions, for everyone and for the current user.
    fn extensions(&self) -> Result<Read<ExtensionEntry>, SourceError> {
        Ok(Read::default())
    }
    /// The apps in the list for default apps.
    fn registered_apps(&self) -> Result<Read<RegisteredApp>, SourceError> {
        Ok(Read::default())
    }
    /// The names of the keys directly in a key. `None` when it holds values as well, or can't
    /// be read.
    fn only_keys_in(&self, _hive: Hive, _key: &str) -> Option<Vec<String>> {
        None
    }
    /// Every text in a key and in the keys below it. `None` when not all of it can be
    /// read, or when there is too much for the settings of one app.
    fn key_texts(&self, _hive: Hive, _key: &str) -> Option<Vec<String>> {
        None
    }
    /// Whether a registry value exists, with the path as in [`SystemView::key_exists`].
    fn value_exists(&self, _hive: Hive, _key: &str, _name: &str) -> Option<bool> {
        None
    }
    /// Product codes registered with Windows Installer, upper case with braces.
    fn msi_product_codes(&self) -> Result<Vec<String>, SourceError>;
    /// The maker that a program names in its own file.
    fn program_maker(&self, _path: &str) -> Option<String> {
        None
    }
    fn os_description(&self) -> String;
    fn is_elevated(&self) -> bool;
}
