//! Name clean-up for grouping findings under an app.
//!
//! Follows RID Uninstaller's rule of whole names only (no fuzzy matching):
//! versions, architecture, bracketed parts and company suffixes are removed.

const SUFFIXES: [&str; 10] = [
    "inc",
    "inc.",
    "llc",
    "ltd",
    "ltd.",
    "gmbh",
    "corp",
    "corp.",
    "corporation",
    "limited",
];

/// A name as its letters and digits, and where its words end: at a space or sign, where
/// a capital starts a new word, and between letters and digits. So "Zephyr" is a word of
/// "Zephyr Note", "zephyr-note" and "ZephyrNote", but not of "Zephyrnote".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Name {
    key: String,
    ends: Vec<usize>,
    /// Nothing in it tells its words apart: all lowercase, without spaces or signs.
    plain: bool,
}

/// How much two names have in common.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Likeness {
    /// The same letters: "GitHubDesktop" and "GitHub Desktop".
    Same,
    /// One begins with all the words of the other.
    Words,
    /// One begins with the other's letters, in the middle of a word.
    Letters,
    Different,
}

impl Name {
    pub fn of(text: &str) -> Self {
        let all: Vec<char> = text.chars().collect();
        let mut n = Name {
            key: String::new(),
            ends: Vec::new(),
            plain: all.iter().all(|c| c.is_lowercase()),
        };
        // Neither a capital nor a small letter: writing without words apart.
        let no_case = |c: char| c.is_alphabetic() && !c.is_lowercase() && !c.is_uppercase();
        for (i, c) in all.iter().copied().enumerate() {
            if !c.is_alphanumeric() {
                n.end_word();
                continue;
            }
            let next_is_small = all.get(i + 1).is_some_and(|n| n.is_lowercase());
            let before = i.checked_sub(1).map(|b| all[b]);
            let starts = before.is_some_and(|b| {
                b.is_alphanumeric()
                    && ((b.is_lowercase() && c.is_uppercase())
                        || (b.is_uppercase() && c.is_uppercase() && next_is_small)
                        || b.is_numeric() != c.is_numeric()
                        || no_case(b)
                        || no_case(c))
            });
            if starts {
                n.end_word();
            }
            n.key.extend(c.to_lowercase());
        }
        n
    }

    fn end_word(&mut self) {
        let at = self.key.len();
        if at > 0 && self.ends.last() != Some(&at) {
            self.ends.push(at);
        }
    }

    /// Its letters and digits, in lowercase.
    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn is_plain(&self) -> bool {
        self.plain
    }

    pub fn likeness(&self, other: &Name) -> Likeness {
        if self.key == other.key {
            return Likeness::Same;
        }
        let (short, long) = if self.key.len() < other.key.len() {
            (self, other)
        } else {
            (other, self)
        };
        if short.key.is_empty() || !long.key.starts_with(&short.key) {
            Likeness::Different
        } else if long.ends.contains(&short.key.len()) {
            Likeness::Words
        } else {
            Likeness::Letters
        }
    }

    /// The name without a last word such as "updater", which says nothing about the app.
    pub fn base(&self) -> Option<Name> {
        let mut ends = self.ends.clone();
        ends.retain(|e| *e < self.key.len());
        let at = *ends.last()?;
        GENERIC.contains(&&self.key[at..]).then(|| Name {
            key: self.key[..at].to_string(),
            ends,
            plain: self.plain,
        })
    }

    /// Whether this begins with one or more whole words of `other`, wherever they stand in
    /// it: ".vscode-shared" after "Microsoft VS Code". Words that any app can use don't
    /// count.
    pub fn begins_with_words_of(&self, other: &Name) -> bool {
        const ANYONES: [&str; 22] = [
            "app",
            "apps",
            "cache",
            "code",
            "common",
            "config",
            "data",
            "desktop",
            "file",
            "files",
            "free",
            "local",
            "microsoft",
            "open",
            "program",
            "programs",
            "shared",
            "software",
            "studio",
            "the",
            "user",
            "windows",
        ];
        let my_ends = self.ends.iter().copied().chain([self.key.len()]);
        self.key == other.key
            || my_ends.map(|e| &self.key[..e]).any(|mine| {
                mine.chars().count() >= 3
                    && !ANYONES.contains(&mine)
                    && !GENERIC.contains(&mine)
                    && other.has_words(mine)
            })
    }

    /// Whether `key` is one or more of its whole words that stand together: "code" and
    /// "vscode" in "Microsoft VS Code".
    pub fn has_words(&self, key: &str) -> bool {
        let ends = || self.ends.iter().copied().chain([self.key.len()]);
        [0].into_iter()
            .chain(self.ends.iter().copied())
            .any(|from| ends().any(|to| from < to && &self.key[from..to] == key))
    }

    /// Whether this is `short` with more after it that can name something else:
    /// "Orbit Networks" for "Orbit". "orbit-updater" still says no more than "Orbit".
    pub fn says_more_than(&self, short: &Name) -> bool {
        match self.key.strip_prefix(&short.key) {
            Some(rest) => !rest.is_empty() && !GENERIC.contains(&rest),
            None => false,
        }
    }
}

/// Removes trailing versions, architecture tags, `(...)`/`[...]` parts and `(R)`/`(TM)`.
pub fn clean_app_name(name: &str) -> String {
    /// Letters of the longest name that is looked at. Any program can write one of megabytes.
    const LONGEST: usize = 500;
    let end = name.char_indices().nth(LONGEST).map_or(name.len(), |c| c.0);
    let mut s = name[..end]
        .replace("(R)", "")
        .replace("(TM)", "")
        .replace(['®', '™'], "");
    // Drop bracketed parts.
    for (open, close) in [('(', ')'), ('[', ']'), ('{', '}')] {
        while let (Some(a), Some(b)) = (s.find(open), s.find(close)) {
            if b > a {
                s.replace_range(a..=b, "");
            } else {
                break;
            }
        }
    }
    let mut words: Vec<&str> = s.split_whitespace().collect();
    let mut had_version = false;
    while let Some(last) = words.last() {
        let l = last.to_lowercase();
        let is_version = l
            .trim_start_matches('v')
            .chars()
            .all(|c| c.is_ascii_digit() || c == '.')
            && l.chars().any(|c| c.is_ascii_digit());
        let is_arch = matches!(
            l.as_str(),
            "x64" | "x86" | "64-bit" | "32-bit" | "amd64" | "arm64" | "-" | "–"
        );
        // "App version 1.0", as many installers write it.
        let is_word =
            had_version && words.len() > 1 && matches!(l.as_str(), "version" | "ver" | "ver.");
        if is_version || is_arch || is_word {
            had_version |= is_version;
            words.pop();
        } else {
            break;
        }
    }
    crate::shown::shown(&words.join(" "))
}

/// Removes company suffixes such as Inc. or GmbH, and trailing commas.
pub fn clean_publisher(name: &str) -> String {
    let mut words: Vec<String> = clean_app_name(name)
        .split_whitespace()
        .map(|w| w.trim_end_matches(',').to_string())
        .collect();
    while let Some(last) = words.last() {
        if SUFFIXES.contains(&last.to_lowercase().as_str()) {
            words.pop();
        } else {
            break;
        }
    }
    words.join(" ")
}

/// Program names that say nothing about the app, such as `setup.exe`. For
/// these the app is named after the folder the program is in.
const GENERIC: [&str; 18] = [
    "setup",
    "install",
    "installer",
    "uninstall",
    "uninst",
    "update",
    "updater",
    "launcher",
    "helper",
    "app",
    "main",
    "run",
    "start",
    "bootstrapper",
    "service",
    "svc",
    "host",
    "bin",
];

/// Folders that never name an app: system and profile folders.
const NOT_APPS: [&str; 14] = [
    "program files",
    "program files (x86)",
    "programdata",
    "appdata",
    "local",
    "locallow",
    "roaming",
    "users",
    "windows",
    "temp",
    "tmp",
    "downloads",
    "desktop",
    "documents",
];

/// Whether a program name says nothing about its app, such as `setup`.
pub fn is_generic_name(stem: &str) -> bool {
    let l = stem.to_lowercase();
    GENERIC.contains(&l.as_str()) || l.starts_with("unins") || l.starts_with("setup_")
}

/// Version and build folders, such as `24.1.0`, `app-1.2.3`, `x64` or `current`.
fn is_version_dir(seg: &str) -> bool {
    let l = seg.to_lowercase();
    let v = l.trim_start_matches("app-").trim_start_matches('v');
    (!v.is_empty()
        && v.chars().all(|c| c.is_ascii_digit() || c == '.')
        && v.chars().any(|c| c.is_ascii_digit()))
        || matches!(
            l.as_str(),
            "x64" | "x86" | "amd64" | "arm64" | "current" | "latest"
        )
}

/// The app named by a registry entry's program name (such as an App Paths
/// key `setup.exe`), or by the program's full path when that name says
/// nothing about the app.
pub fn name_from_entry(exe_name: &str, path: &str) -> String {
    let own = name_from_path(exe_name);
    if is_generic_name(&own) && !path.trim().is_empty() {
        name_from_path(path.trim().trim_matches('"'))
    } else {
        own
    }
}

/// A readable app name from a file path, such as `oldtool.exe` -> `oldtool`.
/// A generic program name (`setup.exe`, `uninstall.exe`) is replaced by the
/// nearest folder that names something, skipping version folders; it stays
/// as it is when that would be a system or profile folder.
pub fn name_from_path(path: &str) -> String {
    let f = crate::paths::file_name(path);
    let stem = match f.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem.to_string(),
        _ => f.to_string(),
    };
    if !is_generic_name(&stem) {
        return stem;
    }
    let mut dir = crate::paths::parent(path);
    while let Some(d) = dir {
        let seg = crate::paths::file_name(&d);
        let lower = seg.to_lowercase();
        if seg.is_empty() || seg.ends_with(':') || NOT_APPS.contains(&lower.as_str()) {
            break;
        }
        let up = crate::paths::parent(&d);
        // C:\Users\<name>: a person, not an app.
        if up
            .as_deref()
            .map(|u| crate::paths::file_name(u).eq_ignore_ascii_case("users"))
            .unwrap_or(false)
        {
            break;
        }
        if !is_version_dir(seg) && !is_generic_name(seg) {
            return seg.to_string();
        }
        dir = up;
    }
    stem
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_in_the_words_of_another() {
        let in_it = |a: &str, b: &str| Name::of(a).begins_with_words_of(&Name::of(b));
        assert!(in_it("vscode-shared", "Microsoft VS Code"));
        assert!(in_it("Epic", "Epic Games, Inc."));
        assert!(in_it("Zoom", "Zoom Workplace"));
        assert!(in_it("Code", "code"));
        assert!(!in_it("Code", "Visual Studio Code"));
        assert!(!in_it("Zephyrnotes", "Zephyrnote"));
        assert!(!in_it("gradle", "Android Studio"));
        assert!(!in_it("Shared Files", "The Shared Company"));
        assert!(!in_it("no", "No Name"));
    }

    #[test]
    fn whole_words_only() {
        let like = |a: &str, b: &str| {
            let (a, b) = (Name::of(a), Name::of(b));
            assert_eq!(a.likeness(&b), b.likeness(&a));
            a.likeness(&b)
        };
        for (a, b) in [
            ("GitHubDesktop", "GitHub Desktop"),
            ("obs-studio", "OBS Studio"),
            ("ZEPHYR", "zephyr"),
        ] {
            assert_eq!(like(a, b), Likeness::Same, "{a} {b}");
        }
        for (a, b) in [
            ("Zephyr", "Zephyr Note"),
            ("Zephyr", "ZephyrNote"),
            ("zephyr", "zephyr-note"),
            ("Zephyr", "zephyr2"),
            ("GitHub", "GitHubDesktop"),
            ("VS", "VSCode"),
            ("Zephyrnote", "zephyrnote-updater"),
            // Writing without spaces between words: better too much than too little.
            ("微信", "微信输入法"),
        ] {
            assert_eq!(like(a, b), Likeness::Words, "{a} {b}");
        }
        for (a, b) in [
            ("Zephyr", "Zephyrnote"),
            ("Zephyr", "zephyrnote-updater"),
            ("Orbit", "Orbital Systems"),
        ] {
            assert_eq!(like(a, b), Likeness::Letters, "{a} {b}");
        }
        assert_eq!(like("Orbit", "Tarnwick"), Likeness::Different);
        assert_eq!(like("", "Tarnwick"), Likeness::Different);
        for (long, short, more) in [
            ("Orbit Networks", "Orbit", true),
            ("OrbitDB", "Orbit", true),
            ("orbit-updater", "Orbit", false),
            ("Orbit", "Orbit", false),
            ("Orbit", "Orbit Networks", false),
        ] {
            let (long, short) = (Name::of(long), Name::of(short));
            assert_eq!(long.says_more_than(&short), more);
        }
        for (name, base) in [
            ("zephyrnote-updater", Some("zephyrnote")),
            ("ZephyrnoteUpdater", Some("zephyrnote")),
            ("Zephyrnote", None),
            ("Zephyrnote Reader", None),
            ("updater", None),
        ] {
            let found = Name::of(name).base();
            assert_eq!(found.as_ref().map(Name::key), base, "{name}");
        }
        assert!(Name::of("zephyrnote").is_plain());
        assert!(!Name::of("Zephyrnote").is_plain());
    }

    #[test]
    fn app_names() {
        assert_eq!(
            clean_app_name("Orbitcast Recorder 3.2.1 (x64)"),
            "Orbitcast Recorder"
        );
        assert_eq!(
            clean_app_name("Bluefin(R) Photo Editor v12"),
            "Bluefin Photo Editor"
        );
        assert_eq!(clean_app_name("Tool [beta] 64-bit"), "Tool");
        assert_eq!(
            clean_app_name("VendorUpdateTask{386EB828-4B9D-4E98-A4F6-79C7C2A84FCA}"),
            "VendorUpdateTask"
        );
        assert_eq!(clean_app_name("7-Zip"), "7-Zip");
    }

    #[test]
    fn publishers() {
        assert_eq!(clean_publisher("Harbor Networks, Inc."), "Harbor Networks");
        assert_eq!(
            clean_publisher("Kestrel Interactive GmbH"),
            "Kestrel Interactive"
        );
    }

    #[test]
    fn from_path() {
        assert_eq!(name_from_path(r"C:\Apps\OldTool\oldtool.exe"), "oldtool");
        assert_eq!(
            name_from_path(r"C:\Program Files\Orbitcast\setup.exe"),
            "Orbitcast"
        );
        assert_eq!(
            name_from_path(r"C:\Users\Ann\AppData\Local\Kestrel\app-2.4.1\Update.exe"),
            "Kestrel"
        );
        assert_eq!(
            name_from_path(r"C:\Program Files\Bluefin\unins000.exe"),
            "Bluefin"
        );
        // No folder that names an app: keep the program's own name.
        assert_eq!(name_from_path(r"C:\Users\Ann\Downloads\setup.exe"), "setup");
        assert_eq!(name_from_path(r"C:\Users\Ann\setup.exe"), "setup");
        assert_eq!(name_from_path(r"D:\setup.exe"), "setup");
        assert_eq!(
            name_from_entry("setup.exe", r"C:\Program Files\Orbitcast\setup.exe"),
            "Orbitcast"
        );
        assert_eq!(
            name_from_entry("oldtool.exe", r"C:\Apps\Other\oldtool.exe"),
            "oldtool"
        );
    }
}
