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

/// Removes trailing versions, architecture tags, `(...)`/`[...]` parts and `(R)`/`(TM)`.
pub fn clean_app_name(name: &str) -> String {
    let mut s = name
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
        if is_version || is_arch {
            words.pop();
        } else {
            break;
        }
    }
    words.join(" ")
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

/// A readable app name from a file path, such as `oldtool.exe` -> `oldtool`.
pub fn name_from_path(path: &str) -> String {
    let f = crate::paths::file_name(path);
    match f.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem.to_string(),
        _ => f.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    }
}
