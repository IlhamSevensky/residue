//! Path helpers that work on Windows-style strings on any OS, so the rules can
//! be unit tested anywhere.

/// Lower-cases, turns `/` into `\` and drops a trailing `\` (except after `C:`).
pub fn normalize(path: &str) -> String {
    let mut p = path.trim().replace('/', "\\").to_lowercase();
    while p.len() > 3 && p.ends_with('\\') {
        p.pop();
    }
    p
}

/// True when `path` is `base` or inside it, respecting folder boundaries:
/// `C:\App` is not inside `C:\Ap`.
pub fn is_within(path: &str, base: &str) -> bool {
    let p = normalize(path);
    let b = normalize(base);
    if b.is_empty() {
        return false;
    }
    p == b || (p.starts_with(&b) && (b.ends_with('\\') || p[b.len()..].starts_with('\\')))
}

/// `C:\x\y.exe` style: a drive letter, a colon and a backslash.
pub fn is_drive_absolute(path: &str) -> bool {
    let b = path.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')
}

/// Paths the scanner refuses to judge: relative, UNC, device paths, or with `..`.
pub fn is_judgeable(path: &str) -> bool {
    is_drive_absolute(path) && !path.contains("..") && !path.starts_with("\\\\")
}

/// The parent folder, or `None` for a drive root.
pub fn parent(path: &str) -> Option<String> {
    let p = path.trim_end_matches(['\\', '/']);
    let i = p.rfind(['\\', '/'])?;
    let head = &p[..i];
    if head.len() == 2 && head.ends_with(':') {
        Some(format!("{head}\\"))
    } else if head.is_empty() {
        None
    } else {
        Some(head.to_string())
    }
}

/// The last component of a path.
pub fn file_name(path: &str) -> &str {
    let p = path.trim_end_matches(['\\', '/']);
    p.rsplit(['\\', '/']).next().unwrap_or(p)
}

/// Expands `%VAR%` with the given lookup. Unknown variables stay as written,
/// which later makes the path unjudgeable rather than wrong.
pub fn expand_env(s: &str, lookup: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) if end > 0 => {
                let name = &after[..end];
                match lookup(name) {
                    Some(v) => out.push_str(&v),
                    None => {
                        out.push('%');
                        out.push_str(name);
                        out.push('%');
                    }
                }
                rest = &after[end + 1..];
            }
            _ => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn within_respects_boundaries() {
        assert!(is_within(
            r"C:\Program Files\App\x.exe",
            r"C:\Program Files\App"
        ));
        assert!(is_within(r"c:\program files\app", r"C:\Program Files\App\"));
        assert!(!is_within(
            r"C:\Program Files\AppX",
            r"C:\Program Files\App"
        ));
        assert!(is_within(r"C:\anything", r"C:\"));
    }

    #[test]
    fn judgeable_paths() {
        assert!(is_judgeable(r"D:\Apps\x.exe"));
        assert!(!is_judgeable(r"\\server\share\x.exe"));
        assert!(!is_judgeable(r"x.exe"));
        assert!(!is_judgeable(r"C:\a\..\b.exe"));
    }

    #[test]
    fn parents() {
        assert_eq!(parent(r"C:\a\b.exe").as_deref(), Some(r"C:\a"));
        assert_eq!(parent(r"C:\b.exe").as_deref(), Some(r"C:\"));
        assert_eq!(file_name(r"C:\a\b.exe"), "b.exe");
    }

    #[test]
    fn env_expansion() {
        let look = |n: &str| {
            (n.eq_ignore_ascii_case("ProgramFiles")).then(|| r"C:\Program Files".to_string())
        };
        assert_eq!(
            expand_env(r"%ProgramFiles%\X\x.exe", &look),
            r"C:\Program Files\X\x.exe"
        );
        assert_eq!(expand_env(r"%Nope%\x.exe", &look), r"%Nope%\x.exe");
        assert_eq!(expand_env("50% off", &look), "50% off");
    }
}
