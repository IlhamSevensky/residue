//! Protected rules. A protected finding is shown with its reason but can never
//! be selected. The same checks run again right before a removal and a restore.

use crate::channel::Channel;
use crate::model::{Hive, Target};
use crate::paths::{is_judgeable, is_within, normalize};

/// Folders that are never offered, and nothing above them. Filled from the
/// machine (Windows folder, Program Files roots, known folders) by the caller.
#[derive(Debug, Clone, Default)]
pub struct ProtectedRoots {
    /// Never offered, and nothing inside them either.
    pub never_inside: Vec<String>,
    /// Never offered themselves (or anything above them), but things inside may be.
    pub never_exact: Vec<String>,
}

/// Folder names that are never offered wherever they are (from BCU's list).
const NEVER_NAMES: [&str; 24] = [
    "microsoft",
    "microsoft games",
    "temp",
    "programs",
    "common",
    "common files",
    "clients",
    "downloads",
    "desktop",
    "internet explorer",
    "windows",
    "windows nt",
    "windows defender",
    "windows mail",
    "windows media player",
    "uninstall information",
    "reference assemblies",
    "installshield installation information",
    "installer",
    "winsxs",
    "windowsapps",
    "directx",
    "package cache",
    "steamapps",
];

/// Top-level keys under SOFTWARE that are never offered.
const NEVER_KEYS: [&str; 6] = [
    "microsoft",
    "classes",
    "policies",
    "clients",
    "registeredapplications",
    "wow6432node",
];

/// Keys directly under Software\Classes that are Windows' own, not file types.
pub const CLASSES_NEVER: [&str; 16] = [
    "*",
    "allfilesystemobjects",
    "appid",
    "applications",
    "clsid",
    "directory",
    "drive",
    "folder",
    "interface",
    "local settings",
    "mime",
    "protocols",
    "systemfileassociations",
    "typelib",
    "wow6432node",
    "unknown",
];

/// Link types that many apps can open, such as `mailto`. Under Software\Classes
/// each has one key that every such app writes to, so it is nobody's own.
const SHARED_LINKS: [&str; 34] = [
    "callto", "facetime", "feed", "file", "ftp", "ftps", "geo", "http", "https", "im", "irc",
    "ircs", "ldap", "ldaps", "magnet", "mailto", "maps", "mms", "news", "nntp", "rtmp", "rtsp",
    "sftp", "sip", "sips", "sms", "smsto", "snews", "ssh", "tel", "telnet", "webcal", "webcals",
    "xmpp",
];

/// Windows' own kinds of things, such as a DVD in a drive. Players and burners add an
/// entry to them, and the key stays Windows' own.
const SHARED_KINDS: [&str; 17] = [
    "audiocd",
    "audiovcd",
    "autorun",
    "briefcase",
    "chm.file",
    "desktopbackground",
    "dvd",
    "libraryfolder",
    "librarylocation",
    "network",
    "package",
    "pbrush",
    "printers",
    "soundrec",
    "svcd",
    "userlibraryfolder",
    "vcd",
];

/// Keys directly under SOFTWARE, for everyone, that are Windows' own or a list that drivers
/// and many apps write to.
const SHARED_TOPS: [&str; 9] = [
    "cvsm",
    "defaultuserenvironment",
    "khronos",
    "mozillaplugins",
    "odbc",
    "oem",
    "openssh",
    "partner",
    "setup",
];

/// Why the key of a link type, of one of Windows' own kinds or of a list that many apps
/// write to is left alone, or `None` for any other key. Not part of [`check`], which also
/// decides what may be put back.
pub fn shared_link(target: &Target) -> Option<String> {
    let Target::RegKey { hive, key, .. } = target else {
        return None;
    };
    let k = normalize(key);
    let parts: Vec<&str> = k.split('\\').filter(|p| *p != "wow6432node").collect();
    match parts.as_slice() {
        ["software", "classes", name, ..] if SHARED_LINKS.contains(name) => {
            Some(format!("Every app that opens {name} links uses this key"))
        }
        ["software", "classes", name] if SHARED_KINDS.contains(name) => {
            Some("Windows or other apps may use it".into())
        }
        ["software", top, ..] if *hive == Hive::LocalMachine && SHARED_TOPS.contains(top) => {
            Some("Windows or other apps may use it".into())
        }
        ["software", "mozilla", "nativemessaginghosts", ..] => {
            Some("Windows or other apps may use it".into())
        }
        _ => None,
    }
}

/// Whether a file type for everyone may be Windows' own, such as `exefile` or `txtfile`.
/// An app can make itself the one that opens it, and the type still isn't the app's.
fn is_windows_type(name: &str) -> bool {
    let starts = ["microsoft.", "windows.", "explorer.", "ms-", "msi.", "wmp"];
    let all = [
        "cabfolder",
        "compressedfolder",
        "internetshortcut",
        "paint.picture",
        "regedit",
        "search",
        "shellscrap",
    ];
    (name.ends_with("file") && !name.contains(' '))
        || starts.iter().any(|s| name.starts_with(s))
        || all.contains(&name)
}

/// What an app adds to Software\Classes so that Windows and other apps can start it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClassPart {
    /// A component (COM class).
    Component,
    /// A file type for all users.
    FileType,
    /// An entry in Explorer's right-click menu.
    MenuEntry,
}

/// Which of them exactly this key is. Never one of the keys they are kept in, which
/// belong to Windows.
pub fn class_part(hive: Hive, key: &str) -> Option<ClassPart> {
    let k = normalize(key);
    let parts: Vec<&str> = k
        .split('\\')
        .filter(|p| !p.is_empty() && *p != "wow6432node")
        .collect();
    let ["software", "classes", rest @ ..] = parts.as_slice() else {
        return None;
    };
    let handlers = ["shellex", "contextmenuhandlers"];
    match rest {
        ["clsid", id] if is_guid(id) => Some(ClassPart::Component),
        ["*" | "allfilesystemobjects" | "directory" | "drive" | "folder", "shell", _]
        | ["directory", "background", "shell", _] => Some(ClassPart::MenuEntry),
        ["*" | "allfilesystemobjects" | "directory" | "drive" | "folder", a, b, _]
        | ["directory", "background", a, b, _]
            if [*a, *b] == handlers =>
        {
            Some(ClassPart::MenuEntry)
        }
        [name]
            if hive == Hive::LocalMachine
                && !name.starts_with('.')
                && !CLASSES_NEVER.contains(name)
                && !is_windows_type(name)
                && !SHARED_LINKS.contains(name) =>
        {
            Some(ClassPart::FileType)
        }
        _ => None,
    }
}

/// `{5B0D8C52-6C1E-4E1B-9B5F-3C7A2F1E9D01}`
fn is_guid(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 38
        && b.iter().enumerate().all(|(i, c)| match i {
            0 => *c == b'{',
            37 => *c == b'}',
            9 | 14 | 19 | 24 => *c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// Folders such as `.ssh` in the user's own folder that many programs read, or that hold
/// keys and sign-ins.
const SHARED_DOTS: [&str; 14] = [
    ".aws", ".azure", ".cache", ".config", ".docker", ".git", ".gnupg", ".kube", ".local", ".ssh",
    ".vscode", ".dotnet", ".nuget", ".m2",
];

/// Whether a folder in the user's own folder can be one app's: `.zephyrnote`.
pub fn is_apps_dot_folder(name: &str) -> bool {
    let n = name.to_lowercase();
    n.len() > 3 && n.starts_with('.') && !n.starts_with("..") && !SHARED_DOTS.contains(&n.as_str())
}

/// Start menu folders Windows itself keeps, even when empty.
const START_MENU_KEEP: [&str; 7] = [
    "startup",
    "accessibility",
    "accessories",
    "administrative tools",
    "maintenance",
    "system tools",
    "windows powershell",
];

/// Whether a folder directly in the Start menu is one of Windows' own.
pub fn is_windows_menu_folder(name: &str) -> bool {
    let n = name.to_lowercase();
    START_MENU_KEEP.contains(&n.as_str()) || n.starts_with("windows ")
}

/// More keys under HKCU\Software that Windows itself keeps.
const HKCU_NEVER_KEYS: [&str; 1] = ["appdatalow"];

/// Residue's own settings and its service. Only its setup takes them away.
fn is_residues_own(target: &Target) -> bool {
    let channels = [Channel::Prod, Channel::Staging];
    match target {
        Target::Service { name } => channels
            .iter()
            .any(|c| c.service_name().eq_ignore_ascii_case(name.trim())),
        Target::RegKey { key, .. } | Target::RegValue { key, .. } => {
            let k = normalize(key);
            let mut parts = k
                .split('\\')
                .filter(|p| !p.is_empty() && *p != "wow6432node");
            parts.next() == Some("software")
                && parts.next().is_some_and(|top| {
                    let mut names = channels.iter().map(|c| c.app_name());
                    names.any(|n| n.eq_ignore_ascii_case(top))
                })
        }
        _ => false,
    }
}

/// Returns the reason the target is protected, or `None`.
pub fn check(target: &Target, roots: &ProtectedRoots) -> Option<String> {
    if is_residues_own(target) {
        return Some("Part of Residue itself".into());
    }
    if is_told_by_scan(target) {
        return None;
    }
    match target {
        Target::File { path } | Target::Folder { path } | Target::Shortcut { path } => {
            check_path(path, roots)
        }
        Target::RegKey { hive, key, .. } => check_key(*hive, key, None),
        Target::RegValue {
            hive, key, name, ..
        } => check_key(*hive, key, Some(name)),
        Target::Service { name } => {
            (name.trim().is_empty()).then(|| "Service has no name".to_string())
        }
        Target::Task { path } => {
            is_within(path, r"\Microsoft").then(|| "Windows' own scheduled task".to_string())
        }
    }
}

fn check_path(path: &str, roots: &ProtectedRoots) -> Option<String> {
    if !is_judgeable(path) {
        return Some("Not a full local path".into());
    }
    let p = normalize(path);
    if p.len() <= 3 {
        return Some("A drive root".into());
    }
    for r in &roots.never_inside {
        if is_within(&p, r) {
            return Some(format!("Inside a protected folder ({r})"));
        }
    }
    for r in roots.never_exact.iter().chain(roots.never_inside.iter()) {
        // The path itself, or anything above a protected folder.
        if is_within(r, &p) {
            return Some(format!("Holds or is a protected folder ({r})"));
        }
    }
    let name = crate::paths::file_name(&p);
    if NEVER_NAMES.contains(&name) {
        return Some(format!("Folder name \"{name}\" is never removed"));
    }
    None
}

/// What Windows and Office have in Common Files themselves.
pub const WINDOWS_COMMON: [&str; 6] = [
    "designer",
    "microsoft shared",
    "odbc",
    "services",
    "speechengines",
    "system",
];

/// Whether a folder is in one where Windows keeps its own: `ProgramData\Microsoft\Crypto`,
/// `Program Files\WindowsApps\...`. Any program can say that an app is in there. In Microsoft's
/// own folder only those that people uninstall are apps.
pub fn is_part_of_windows(path: &str) -> bool {
    const APPS: [&str; 14] = [
        "bingwallpaper",
        "edge",
        "edge beta",
        "edge dev",
        "edgeupdate",
        "onedrive",
        "powertoys",
        "skype",
        "skype for desktop",
        "sql server management studio",
        "teams",
        "visual studio",
        "visualstudio",
        "vscommon",
    ];
    let path = normalize(path);
    let parts: Vec<&str> = path.split('\\').collect();
    parts.windows(2).any(|p| match p {
        ["microsoft", name] => !APPS.contains(name),
        ["common files", name] => WINDOWS_COMMON.contains(name),
        ["windowsapps" | "modifiablewindowsapps", _] => true,
        [up, _] => up.starts_with("windows ") || *up == "windowspowershell",
        _ => false,
    })
}

/// The one key with this PC's own Windows Firewall rules.
pub const FIREWALL_RULES: &str =
    r"SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\FirewallRules";

/// Whether a value is a Windows Firewall rule kept on this PC.
pub fn is_firewall_rule(hive: Hive, key: &str, name: &str) -> bool {
    hive == Hive::LocalMachine && normalize(key) == normalize(FIREWALL_RULES) && !name.is_empty()
}

/// Whether a value is the sound file of one event: the default value of
/// `AppEvents\Schemes\Apps\<app>\<event>\.Current`.
pub fn is_event_sound(hive: Hive, key: &str, name: &str) -> bool {
    let k = normalize(key);
    let parts: Vec<&str> = k.split('\\').collect();
    hive == Hive::CurrentUser
        && name.is_empty()
        && matches!(parts.as_slice(), ["appevents", "schemes", "apps", app, event, ".current"]
            if !app.is_empty() && !event.is_empty())
}

/// What Windows keeps about one program or one app, in places that are otherwise its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trace {
    /// The compatibility settings of one program.
    Compatibility,
    /// The name that Explorer remembers for one program.
    ShownName,
    /// What lets an app write to the event log.
    EventSource,
    /// Where crash reports of one program go.
    CrashReports,
    /// The network tracing settings of one program.
    NetworkTrace,
    /// The app's line in the list for default apps.
    DefaultApp,
    /// A file extension, `.zeph`. Which file types it names is inside.
    Extension,
    /// An app's settings for everyone: `SOFTWARE\<app>` or `SOFTWARE\<maker>\<app>`.
    SettingsForAll,
}

/// Whether many apps open files with this extension. Its key stays whoever wrote it: the
/// next app that opens such files, or Windows itself, looks there.
fn is_everyones(extension: &str) -> bool {
    const KNOWN: &str = include_str!("everyones-extensions.txt");
    let ext = extension.to_ascii_lowercase();
    KNOWN.split_whitespace().any(|k| k == ext)
}

/// Which of them exactly this key or value is. Never one of the keys they are kept in.
pub fn trace(target: &Target) -> Option<Trace> {
    let (hive, key, value) = match target {
        Target::RegKey { hive, key, .. } => (*hive, key, None),
        Target::RegValue {
            hive, key, name, ..
        } => (*hive, key, Some(name.as_str())),
        _ => return None,
    };
    let k = normalize(key);
    let parts: Vec<&str> = k
        .split('\\')
        .filter(|p| !p.is_empty() && *p != "wow6432node")
        .collect();
    let machine = hive == Hive::LocalMachine;
    if let Some(name) = value {
        return match parts.as_slice() {
            ["software", "microsoft", "windows nt", "currentversion", "appcompatflags", "layers"]
                if is_judgeable(name) =>
            {
                Some(Trace::Compatibility)
            }
            ["software", "classes", "local settings", "software", "microsoft", "windows", "shell", "muicache"]
                if !machine && is_judgeable(name) =>
            {
                Some(Trace::ShownName)
            }
            ["software", "registeredapplications"] if !name.is_empty() => Some(Trace::DefaultApp),
            _ => None,
        };
    }
    if let ["software", "classes", name] = parts.as_slice() {
        let ext = name.strip_prefix('.').filter(|e| !e.is_empty())?;
        return (!is_everyones(ext)).then_some(Trace::Extension);
    }
    if !machine {
        return None;
    }
    match parts.as_slice() {
        ["system", "currentcontrolset", "services", "eventlog", "application", _] => {
            Some(Trace::EventSource)
        }
        ["software", "microsoft", "windows", "windows error reporting", "localdumps", exe]
            if exe.ends_with(".exe") =>
        {
            Some(Trace::CrashReports)
        }
        ["software", "microsoft", "tracing", name]
            if name.ends_with("_rasapi32") || name.ends_with("_rasmancs") =>
        {
            Some(Trace::NetworkTrace)
        }
        ["software", top] | ["software", top, _]
            if !NEVER_KEYS.contains(top) && !top.starts_with("windows") =>
        {
            Some(Trace::SettingsForAll)
        }
        _ => None,
    }
}

/// [`check`] for what the record of a removed app names. That may also be what Windows
/// keeps about the app.
pub fn check_named(target: &Target, roots: &ProtectedRoots) -> Option<String> {
    match trace(target) {
        Some(_) if !is_residues_own(target) => None,
        _ => check(target, roots),
    }
}

/// Whether a normal scan can tell by itself that one of these leads to nothing any more.
pub fn is_told_by_scan(target: &Target) -> bool {
    let kinds = [Trace::Compatibility, Trace::EventSource, Trace::DefaultApp];
    trace(target).is_some_and(|t| kinds.contains(&t))
}

fn check_key(hive: Hive, key: &str, value: Option<&str>) -> Option<String> {
    let k = normalize(key);
    if value.is_some_and(|v| is_firewall_rule(hive, key, v) || is_event_sound(hive, key, v)) {
        return None;
    }
    let parts: Vec<&str> = k.split('\\').filter(|s| !s.is_empty()).collect();
    if parts.first() != Some(&"software") {
        return Some("Outside the SOFTWARE key".into());
    }
    // Fold WOW6432Node so one rule covers both views.
    let rest: Vec<&str> = parts[1..]
        .iter()
        .copied()
        .filter(|p| *p != "wow6432node")
        .collect();
    let Some(top) = rest.first() else {
        return Some("The SOFTWARE key itself".into());
    };
    let is_run = k.ends_with(r"\currentversion\run") || k.ends_with(r"\currentversion\runonce");
    let is_uninstall_entry = rest.len() == 5 && k.contains(r"\currentversion\uninstall\");
    let is_app_paths_entry = rest.len() == 5 && k.contains(r"\currentversion\app paths\");
    let is_shared_dlls = k.ends_with(r"\currentversion\shareddlls");
    let is_fonts = k.ends_with(r"\windows nt\currentversion\fonts");
    // HKCU Software\Classes\<ProgID>: a file type a user's app registered. Keys
    // Windows itself keeps there are refused by name.
    let is_user_file_type = hive == Hive::CurrentUser
        && rest.len() == 2
        && rest[0] == "classes"
        && !rest[1].starts_with('.')
        && !CLASSES_NEVER.contains(&rest[1]);
    // Software\Classes\Applications\<program>: the "Open with" entry of one program.
    let is_open_with_entry = rest.len() == 3 && rest[0] == "classes" && rest[1] == "applications";
    match value {
        Some(_) if is_run || is_shared_dlls || is_fonts => None,
        Some(_) => {
            Some("Only startup values and shared-file counters may be removed one by one".into())
        }
        None if is_uninstall_entry
            || is_app_paths_entry
            || is_open_with_entry
            || is_user_file_type
            || class_part(hive, key).is_some() =>
        {
            None
        }
        None if NEVER_KEYS.contains(top) || HKCU_NEVER_KEYS.contains(top) => {
            Some(format!("Shared key ({top})"))
        }
        // A whole vendor key is only offered for the current user; a machine-wide
        // one can belong to every user of the PC.
        None if rest.len() < 2 && hive != Hive::CurrentUser => {
            Some("A settings key for all users".into())
        }
        None => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::RegView;

    fn roots() -> ProtectedRoots {
        ProtectedRoots {
            never_inside: vec![r"C:\Windows".into()],
            never_exact: vec![
                r"C:\Program Files".into(),
                r"C:\Users\Ann\AppData\Roaming".into(),
            ],
        }
    }

    #[test]
    fn residue_never_takes_a_part_of_itself() {
        let key = |hive, key: &str| Target::RegKey {
            hive,
            view: RegView::Native64,
            key: key.into(),
        };
        let service = |name: &str| Target::Service { name: name.into() };
        for t in [
            key(Hive::LocalMachine, r"SOFTWARE\Residue"),
            key(Hive::LocalMachine, r"SOFTWARE\WOW6432Node\residue staging"),
            key(Hive::CurrentUser, r"Software\Residue\Seals"),
            service("ResidueRecorder"),
            service("residuestagingrecorder"),
        ] {
            assert!(check(&t, &roots()).is_some(), "{t:?}");
            assert!(check_named(&t, &roots()).is_some(), "{t:?}");
        }
        assert_eq!(check(&service("ResidueTools"), &roots()), None);
    }

    #[test]
    fn parts_of_an_app_in_classes() {
        let id = "{5B0D8C52-6C1E-4E1B-9B5F-3C7A2F1E9D01}";
        let part = |k: &str| class_part(Hive::LocalMachine, &format!(r"SOFTWARE\Classes\{k}"));
        let com = Some(ClassPart::Component);
        assert_eq!(part(&format!(r"CLSID\{id}")), com);
        let wow = format!(r"SOFTWARE\WOW6432Node\Classes\CLSID\{id}");
        assert_eq!(class_part(Hive::LocalMachine, &wow), com);
        assert_eq!(part("Zephyrnote.Document"), Some(ClassPart::FileType));
        for k in [
            r"*\shell\Zephyrnote",
            r"Directory\Background\shell\Zephyrnote",
            r"*\shellex\ContextMenuHandlers\Zephyrnote",
            r"Directory\Background\shellex\ContextMenuHandlers\Zephyrnote",
        ] {
            assert_eq!(part(k), Some(ClassPart::MenuEntry), "{k}");
        }
        for k in [
            "",
            "CLSID",
            r"CLSID\{x}",
            &format!(r"CLSID\{id}\InprocServer32"),
            "*",
            r"*\shell",
            r"*\shellex\ContextMenuHandlers",
            r"Directory\Background",
            r"Directory\Background\shell",
            r"Folder\shell",
            ".zeph",
            "mailto",
            "Interface",
            r"Zephyrnote.Document\shell",
        ] {
            assert_eq!(part(k), None, "{k}");
        }
        // The user's own file types have a rule of their own.
        let mine = r"Software\Classes\Zephyrnote.Document";
        assert_eq!(class_part(Hive::CurrentUser, mine), None);
    }

    #[test]
    fn what_windows_keeps_about_a_program() {
        let key = |hive, key: &str| Target::RegKey {
            hive,
            view: RegView::Native64,
            key: key.into(),
        };
        let value = |hive, key: &str, name: &str| Target::RegValue {
            hive,
            view: RegView::Native64,
            key: key.into(),
            name: name.into(),
        };
        let (all, me) = (Hive::LocalMachine, Hive::CurrentUser);
        let layers = r"Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers";
        let names = r"Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache";
        let sources = r"SYSTEM\CurrentControlSet\Services\EventLog\Application";
        let dumps = r"SOFTWARE\Microsoft\Windows\Windows Error Reporting\LocalDumps";
        let exe = r"C:\Zephyrnote\zephyrnote.exe";
        for (t, kind, told) in [
            (value(me, layers, exe), Trace::Compatibility, true),
            (
                value(me, names, &format!("{exe}.FriendlyAppName")),
                Trace::ShownName,
                false,
            ),
            (
                key(all, &format!(r"{sources}\Zephyrnote")),
                Trace::EventSource,
                true,
            ),
            (
                key(all, &format!(r"{dumps}\zephyrnote.exe")),
                Trace::CrashReports,
                false,
            ),
            (
                key(all, r"SOFTWARE\Microsoft\Tracing\zephyrnote_RASAPI32"),
                Trace::NetworkTrace,
                false,
            ),
            (
                value(all, r"SOFTWARE\RegisteredApplications", "Zephyrnote"),
                Trace::DefaultApp,
                true,
            ),
            (key(me, r"Software\Classes\.zeph"), Trace::Extension, false),
            (
                key(all, r"SOFTWARE\WOW6432Node\Quillmark\Zephyrnote"),
                Trace::SettingsForAll,
                false,
            ),
        ] {
            assert_eq!(trace(&t), Some(kind), "{t:?}");
            assert_eq!(check_named(&t, &roots()), None, "{t:?}");
            // Without a record, only what a scan can tell by itself.
            assert_eq!(is_told_by_scan(&t), told, "{t:?}");
            assert!(!told || check(&t, &roots()).is_none(), "{t:?}");
        }
        for t in [
            value(me, layers, ""),
            value(me, layers, "zephyrnote.exe"),
            value(me, names, "LangID"),
            key(me, layers),
            key(all, sources),
            key(
                all,
                r"SYSTEM\CurrentControlSet\Services\EventLog\System\Zephyrnote",
            ),
            key(all, &format!(r"{sources}\Zephyrnote\Deeper")),
            key(all, dumps),
            key(all, r"SOFTWARE\Microsoft\Tracing"),
            key(all, r"SOFTWARE\Microsoft\Tracing\Zephyrnote"),
            key(all, r"SOFTWARE\RegisteredApplications"),
            value(all, r"SOFTWARE\RegisteredApplications", ""),
            key(all, r"SOFTWARE\Microsoft\Zephyrnote"),
            key(all, r"SOFTWARE\Policies\Zephyrnote"),
            key(all, r"SOFTWARE\Classes\."),
            key(all, r"SOFTWARE\Classes\.docx"),
            key(me, r"Software\Classes\.JPG"),
            key(all, r"SOFTWARE\Classes\.zeph\OpenWithProgids"),
            key(all, r"SOFTWARE\WOW6432Node"),
            key(all, r"SOFTWARE\Windows Extras\Zephyrnote"),
            key(all, r"SOFTWARE\Quillmark\Zephyrnote\Deeper"),
            key(all, "SOFTWARE"),
        ] {
            assert_eq!(trace(&t), None, "{t:?}");
            assert_eq!(check_named(&t, &roots()), check(&t, &roots()), "{t:?}");
        }
    }

    #[test]
    fn link_types_many_apps_open() {
        let key = |key: &str| Target::RegKey {
            hive: Hive::CurrentUser,
            view: RegView::Native64,
            key: key.into(),
        };
        assert!(shared_link(&key(r"Software\Classes\MailTo")).is_some());
        assert!(shared_link(&key(r"Software\Classes\tel")).is_some());
        assert!(shared_link(&key(r"Software\Classes\HarborCall")).is_none());
        assert!(shared_link(&key(r"Software\Tel")).is_none());
        // Lists for everyone, and an app of someone that is called the same.
        assert!(shared_link(&key(r"Software\ODBC\Harbor")).is_none());
        let list = Target::RegKey {
            hive: Hive::LocalMachine,
            view: RegView::Wow32,
            key: r"SOFTWARE\WOW6432Node\ODBC\ODBCINST.INI".into(),
        };
        assert!(shared_link(&list).is_some());
        assert!(check_named(&list, &roots()).is_none(), "it can come back");
        // One that was moved before this rule can still come back.
        assert!(check(&key(r"Software\Classes\mailto"), &roots()).is_none());
    }

    #[test]
    fn paths() {
        let r = roots();
        assert!(check_path(r"C:\Windows\System32\x.dll", &r).is_some());
        assert!(check_path(r"C:\Program Files", &r).is_some());
        assert!(check_path(r"C:\", &r).is_some());
        assert!(
            check_path(r"C:\Users", &r).is_some(),
            "above a protected folder"
        );
        assert!(
            check_path(r"C:\Users\Ann\AppData\Roaming\Microsoft", &r).is_some(),
            "name rule"
        );
        assert!(check_path(r"C:\Program Files\OldTool", &r).is_none());
        assert!(check_path(r"\\server\share\x", &r).is_some());
    }

    #[test]
    fn keys() {
        let run = Target::RegValue {
            hive: Hive::CurrentUser,
            view: RegView::Native64,
            key: r"Software\Microsoft\Windows\CurrentVersion\Run".into(),
            name: "OldTool".into(),
        };
        assert!(check(&run, &roots()).is_none());
        let other_value = Target::RegValue {
            hive: Hive::CurrentUser,
            view: RegView::Native64,
            key: r"Software\Vendor".into(),
            name: "X".into(),
        };
        assert!(check(&other_value, &roots()).is_some());
        let un = Target::RegKey {
            hive: Hive::LocalMachine,
            view: RegView::Wow32,
            key: r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\{A31F09C2-1111-2222-3333-444455556666}".into(),
        };
        assert!(check(&un, &roots()).is_none());
        let ms = Target::RegKey {
            hive: Hive::LocalMachine,
            view: RegView::Native64,
            key: r"SOFTWARE\Microsoft".into(),
        };
        assert!(check(&ms, &roots()).is_some());
        let uninstall_root = Target::RegKey {
            hive: Hive::LocalMachine,
            view: RegView::Native64,
            key: r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall".into(),
        };
        assert!(check(&uninstall_root, &roots()).is_some());
        let vendor = |hive| Target::RegKey {
            hive,
            view: RegView::Native64,
            key: r"Software\OldVendor".into(),
        };
        assert!(check(&vendor(Hive::CurrentUser), &roots()).is_none());
        assert!(check(&vendor(Hive::LocalMachine), &roots()).is_some());
        let low = Target::RegKey {
            hive: Hive::CurrentUser,
            view: RegView::Native64,
            key: r"Software\AppDataLow".into(),
        };
        assert!(check(&low, &roots()).is_some());
    }

    #[test]
    fn firewall_rules_and_sounds_one_value_at_a_time() {
        let value = |hive, key: &str, name: &str| {
            let t = Target::RegValue {
                hive,
                view: RegView::Native64,
                key: key.into(),
                name: name.into(),
            };
            check(&t, &roots()).is_none()
        };
        use Hive::{CurrentUser, LocalMachine};
        assert!(value(LocalMachine, FIREWALL_RULES, "{A1}"));
        assert!(!value(LocalMachine, FIREWALL_RULES, ""));
        assert!(!value(CurrentUser, FIREWALL_RULES, "{A1}"));
        let policy = r"SOFTWARE\Policies\Microsoft\WindowsFirewall\FirewallRules";
        assert!(!value(LocalMachine, policy, "{A1}"));
        let up = FIREWALL_RULES.trim_end_matches(r"\FirewallRules");
        assert!(!value(LocalMachine, up, "x"));
        let sound = r"AppEvents\Schemes\Apps\Harbor\Ding\.Current";
        assert!(value(CurrentUser, sound, ""));
        assert!(!value(CurrentUser, sound, "x"));
        assert!(!value(LocalMachine, sound, ""));
        assert!(!value(
            CurrentUser,
            r"AppEvents\Schemes\Apps\Harbor\Ding\.Default",
            ""
        ));
        assert!(!value(CurrentUser, r"AppEvents\Schemes\Apps", ""));
        let whole = Target::RegKey {
            hive: LocalMachine,
            view: RegView::Native64,
            key: FIREWALL_RULES.into(),
        };
        assert!(check(&whole, &roots()).is_some());
    }

    #[test]
    fn tasks() {
        assert!(check(
            &Target::Task {
                path: r"\Microsoft\Windows\Defrag\ScheduledDefrag".into()
            },
            &roots()
        )
        .is_some());
        assert!(check(
            &Target::Task {
                path: r"\HarborVPN\UpdateCheck".into()
            },
            &roots()
        )
        .is_none());
    }
}
