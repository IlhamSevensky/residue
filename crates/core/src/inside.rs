//! What kind of data is in an app's folder, told from the names that the parts apps
//! are commonly built from (Chromium, Electron, Firefox, .NET) use themselves.
//! Whatever has another name is "other data": Residue doesn't guess.

use serde::{Deserialize, Serialize};

use crate::paths::{file_name, is_within, normalize, parent};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Cache,
    Settings,
    Personal,
    Other,
}

/// How the bytes of a folder divide. What is in none of these is other data.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inside {
    #[serde(default)]
    pub cache: u64,
    #[serde(default)]
    pub settings: u64,
    #[serde(default)]
    pub personal: u64,
    /// The cache folders, which can be moved without the rest.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cache_folders: Vec<CacheFolder>,
}

impl Inside {
    pub fn is_empty(&self) -> bool {
        self.cache == 0 && self.settings == 0 && self.personal == 0
    }
}

/// One cache folder in an app's folder, and what it held when it was looked at.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheFolder {
    pub path: String,
    pub bytes: u64,
    pub files: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed_at: Option<String>,
}

/// Names that Chromium, Electron and Firefox give only to caches.
const CACHES: &[&str] = &[
    "code cache",
    "gpucache",
    "shadercache",
    "grshadercache",
    "graphitedawncache",
    "dawncache",
    "dawngraphitecache",
    "dawnwebgpucache",
    "component_crx_cache",
    "extensions_crx_cache",
    "cache2",
    "startupcache",
    "inetcache",
];

/// Names that other apps may use for something else, so these need a sign.
const CACHES_WITH_SIGN: &[&str] = &["cache", "cacheddata", "cachedextensionvsixs"];

/// Whether a folder with this name can be a cache at all.
pub fn may_be_cache(name: &str) -> bool {
    let n = name.to_lowercase();
    CACHES.contains(&n.as_str()) || CACHES_WITH_SIGN.contains(&n.as_str())
}

/// Whether this folder is a cache. `there` says whether a folder exists.
pub fn is_cache(path: &str, there: &dyn Fn(&str) -> bool) -> bool {
    let name = file_name(path).to_lowercase();
    if CACHES.contains(&name.as_str()) {
        return true;
    }
    if !CACHES_WITH_SIGN.contains(&name.as_str()) {
        return false;
    }
    // Chromium's own cache keeps its files in there; the others are Electron's, next
    // to its caches that have names of their own.
    let beside = |n: &str| parent(path).is_some_and(|up| there(&format!(r"{up}\{n}")));
    (name == "cache" && there(&format!(r"{path}\Cache_Data")))
        || beside("Code Cache")
        || beside("GPUCache")
}

/// Whether everything in a folder with this name is settings or sign-in data.
pub fn is_settings_folder(name: &str) -> bool {
    ["local storage", "session storage"].contains(&name.to_lowercase().as_str())
}

/// The kind of one file that is in no cache or settings folder.
pub fn kind_of_file(name: &str) -> Kind {
    let n = name.to_lowercase();
    if is_personal(&n) {
        return Kind::Personal;
    }
    const FILES: &[&str] = &[
        "preferences",
        "secure preferences",
        "local state",
        "cookies",
        "cookies-journal",
        "login data",
        "login data-journal",
        "login data for account",
        "login data for account-journal",
        "web data",
        "web data-journal",
        "prefs.js",
        "user.js",
        "cookies.sqlite",
        "logins.json",
        "key4.db",
        "user.config",
        "settings.json",
        "settings.xml",
        "config.json",
        "config.xml",
        "preferences.json",
        "preferences.xml",
    ];
    let ends = [".ini", ".cfg", ".conf"];
    if FILES.contains(&n.as_str()) || ends.iter().any(|e| n.len() > e.len() && n.ends_with(e)) {
        Kind::Settings
    } else {
        Kind::Other
    }
}

/// Kinds of files people make themselves, and saved games.
pub fn is_personal(name: &str) -> bool {
    const ENDS: &[&str] = &[
        "doc", "docx", "xls", "xlsx", "ppt", "pptx", "pdf", "odt", "ods", "odp", "rtf", "jpg",
        "jpeg", "heic", "raw", "psd", "mp4", "mov", "mkv", "sav", "save", "sgm", "srm", "avi",
        "wmv", "m4v", "mts", "cr2", "cr3", "nef", "arw", "dng", "orf", "rw2", "raf", "csv", "tif",
        "tiff", "heif", "docm", "xlsm", "pptm", "vsd", "vsdx", "one", "accdb", "pst", "eml", "msg",
        "kdbx", "epub", "blend", "flac", "m4a",
    ];
    // Apps bring pictures like these themselves, so their name has to say more.
    const PICTURES: &[&str] = &["png", "bmp", "gif", "webp", "webm"];
    const CAPTURED: &[&str] = &["screenshot", "screen shot", "screen recording", "capture_"];
    let n = name.to_lowercase();
    n.rsplit_once('.').is_some_and(|(start, x)| {
        let captured = || CAPTURED.iter().any(|c| start.starts_with(c));
        ENDS.contains(&x) || PICTURES.contains(&x) && captured()
    })
}

/// Whether a file left in an app's own folder has a name that apps give to theirs. Any other
/// can be the person's: a game keeps what was saved, a tool what was made with it, a server its
/// database. An uninstaller takes away what its setup brought, so what it leaves is mostly newer.
/// `own` are the names of the app, its maker and its folder.
pub fn is_part_of_app(name: &str, own: &[String]) -> bool {
    const ENDS: &[&str] = &[
        "exe", "dll", "sys", "ocx", "drv", "com", "msi", "msp", "mst", "cat", "inf", "pnf", "pdb",
        "manifest", "config", "ini", "cfg", "conf", "etl", "dmp", "mdmp", "tmp", "temp", "old",
        "cache", "lnk", "url", "ico", "cur", "res", "mui", "lng", "lang", "pak", "nls", "chm",
        "hlp", "dtd", "xsd", "tlb", "lib", "node", "asar", "ttf", "otf", "pyc", "pyd", "sig",
        "pid",
    ];
    let n = name.to_lowercase();
    if n.starts_with("unins") || kind_of_file(&n) == Kind::Settings {
        return true;
    }
    match n.rsplit_once('.') {
        Some((start, "txt" | "md" | "htm" | "html" | "rtf")) => is_text_of_app(start, own, false),
        Some((start, "log")) => is_text_of_app(start, own, true),
        Some((_, x)) => ENDS.contains(&x),
        None => is_text_of_app(&n, own, false),
    }
}

/// Whether every word of a name is one that apps use for such a file, or the app's own name:
/// `Orbit_error_2.txt`, and not `terms of our lease.txt`. For a log no other word is needed.
fn is_text_of_app(name: &str, own: &[String], is_log: bool) -> bool {
    /// One of these has to be there.
    const SAYS: &[&str] = &[
        "readme",
        "license",
        "licence",
        "licenses",
        "eula",
        "copying",
        "copyright",
        "notice",
        "notices",
        "changelog",
        "changes",
        "history",
        "release",
        "whatsnew",
        "version",
        "credits",
        "authors",
        "thirdparty",
        "install",
        "uninstall",
        "log",
        "logs",
        "error",
        "errors",
        "debug",
        "crash",
        "manifest",
        "privacy",
    ];
    const WITH: &[&str] = &[
        "and",
        "app",
        "client",
        "file",
        "first",
        "for",
        "gpu",
        "help",
        "info",
        "installer",
        "last",
        "main",
        "msi",
        "network",
        "new",
        "notes",
        "of",
        "old",
        "output",
        "party",
        "policy",
        "render",
        "renderer",
        "report",
        "run",
        "server",
        "service",
        "setup",
        "software",
        "startup",
        "stderr",
        "stdout",
        "terms",
        "the",
        "third",
        "trace",
        "update",
        "updater",
        "use",
        "win",
        "windows",
    ];
    let own: Vec<String> = own
        .iter()
        .flat_map(|o| {
            let o = o.to_lowercase();
            let parts: Vec<&str> = o.split(|c: char| !c.is_alphanumeric()).collect();
            let mut all: Vec<String> = parts.iter().map(|p| p.to_string()).collect();
            all.push(parts.concat());
            all
        })
        .filter(|w| w.len() >= 2)
        .collect();
    let mut says = is_log;
    let mut words = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty());
    words.all(|w| {
        // Numbers, dates, and languages such as `de`.
        let is_short = w.len() <= 2 || w.chars().all(|c| c.is_ascii_digit());
        says |= SAYS.contains(&w);
        SAYS.contains(&w) || WITH.contains(&w) || is_short || own.iter().any(|o| o == w)
    }) && (says || name.starts_with("read me") || name.starts_with("what's new"))
}

/// The folders above a cache folder that a scan could have listed, nearest first.
/// None when the path doesn't end in a name that a cache has.
pub fn holders(path: &str) -> Vec<String> {
    let mut out = Vec::new();
    if may_be_cache(file_name(path)) {
        let mut at = path.to_string();
        while let Some(up) = parent(&at) {
            out.push(up.clone());
            at = up;
        }
    }
    out
}

/// Whether `part` is really inside `whole`, and not the same folder.
pub fn is_part(part: &str, whole: &str) -> bool {
    normalize(part) != normalize(whole) && is_within(part, whole)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_folder_with_a_sign_is_a_cache() {
        let none = |_: &str| false;
        assert!(is_cache(r"C:\D\Harbor\GPUCache", &none));
        assert!(is_cache(r"C:\D\Harbor\code cache", &none));
        assert!(!is_cache(r"C:\D\Harbor\Cache", &none));
        assert!(!is_cache(r"C:\D\Harbor\My cache", &none));
        assert!(!is_cache(r"C:\D\Harbor\CacheStorage", &none));
        let data = |p: &str| p == r"C:\D\Harbor\Cache\Cache_Data";
        assert!(is_cache(r"C:\D\Harbor\Cache", &data));
        let electron = |p: &str| p == r"C:\D\Harbor\Code Cache";
        assert!(is_cache(r"C:\D\Harbor\Cache", &electron));
        assert!(is_cache(r"C:\D\Harbor\CachedData", &electron));
        assert!(!is_cache(r"C:\D\Harbor\Backups", &electron));
    }

    #[test]
    fn a_file_with_an_unknown_name_is_other_data() {
        assert_eq!(kind_of_file("Cookies"), Kind::Settings);
        assert_eq!(kind_of_file("harbor.ini"), Kind::Settings);
        assert_eq!(kind_of_file(".ini"), Kind::Other);
        assert_eq!(kind_of_file("Trip.PDF"), Kind::Personal);
        assert_eq!(kind_of_file("IMG_0042.CR2"), Kind::Personal);
        assert_eq!(kind_of_file("lecture.avi"), Kind::Personal);
        assert_eq!(kind_of_file("Screenshot 2026-12-27.png"), Kind::Personal);
        assert_eq!(kind_of_file("toolbar.png"), Kind::Other);
        assert_eq!(kind_of_file("messages.db"), Kind::Other);
        assert_eq!(kind_of_file("cache.bin"), Kind::Other);
    }

    #[test]
    fn files_that_apps_leave() {
        let own = ["Orbit", "Quillmark Labs", "Orbit Recorder"].map(String::from);
        for app in [
            "unins000.dat",
            "Orbit.log",
            "OrbitRecorder-2026-12-27.log",
            "debug.log",
            "changelog.txt",
            "Release Notes.html",
            "third-party-licenses.txt",
            "README.md",
            "LICENSE",
            "licence-orbit.txt",
            "error_log.txt",
            "settings.json",
        ] {
            assert!(is_part_of_app(app, &own), "{app}");
        }
        for theirs in [
            "notes.txt",
            "todo.md",
            "world.zip",
            "quicksave.ess",
            "Mcd001.ps2",
            "SLOT.001",
            "id_ed25519",
            "key.pem",
            "vault.kdb",
            "vault",
            "dump.rdb",
            "backup.bat",
            "contest.log",
            "logins.txt",
            "logbook",
            "dialog.txt",
            "my blog.html",
            "history homework.txt",
            "terms of our lease.txt",
            "installation plan.md",
            "changes for Ann.md",
            "thirdchapter.txt",
            "song.mp3",
            "model.stl",
        ] {
            assert!(!is_part_of_app(theirs, &own), "{theirs}");
        }
    }

    #[test]
    fn a_part_is_never_the_whole_folder() {
        assert!(is_part(r"C:\D\Harbor\GPUCache", r"C:\d\harbor"));
        assert!(!is_part(r"C:\D\Harbor", r"C:\d\harbor"));
        assert!(!is_part(r"C:\D\Harbor2\GPUCache", r"C:\d\harbor"));
        assert_eq!(
            holders(r"C:\D\Harbor\GPUCache"),
            [r"C:\D\Harbor", r"C:\D", r"C:\"]
        );
        assert!(holders(r"C:\D\Harbor\Backups").is_empty());
    }
}
