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
        "jpeg", "heic", "raw", "psd", "mp4", "mov", "mkv", "sav", "save", "sgm", "srm",
    ];
    let n = name.to_lowercase();
    n.rsplit_once('.').is_some_and(|(_, x)| ENDS.contains(&x))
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
        assert_eq!(kind_of_file("messages.db"), Kind::Other);
        assert_eq!(kind_of_file("cache.bin"), Kind::Other);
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
