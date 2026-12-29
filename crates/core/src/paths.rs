//! Path helpers that work on Windows-style strings on any OS, so the rules can
//! be unit tested anywhere.

/// Lower-cases, turns `/` into `\` and drops a trailing `\` (except after `C:`). Two of them in
/// a row are one to Windows, except at the beginning.
pub fn normalize(path: &str) -> String {
    let mut p = path.trim().replace('/', "\\").to_lowercase();
    if p.get(1..).is_some_and(|rest| rest.contains(r"\\")) {
        let mut before = None;
        let (mut at, mut one) = (0, String::with_capacity(p.len()));
        for c in p.chars() {
            if !(c == '\\' && before == Some('\\') && at > 1) {
                one.push(c);
            }
            before = Some(c);
            at += 1;
        }
        p = one;
    }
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

/// Paths the scanner refuses to judge: relative, UNC, device paths, with `..`, or with a
/// part that Windows reads as another name than the one written: it drops dots and
/// spaces at the end, and what follows a `:` is another stream of the file.
pub fn is_judgeable(path: &str) -> bool {
    let strange = |c: char| c.is_control() || matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|');
    is_drive_absolute(path)
        // Stands for what isn't text, so the real name is another one.
        && !path.contains(char::REPLACEMENT_CHARACTER)
        && !path[2..].contains(strange)
        && !path
            .split(['\\', '/'])
            .any(|part| part.ends_with(['.', ' ']))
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

/// Where Windows says that the people of this PC have their folders.
static PEOPLE: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();

/// Tells [`is_someone_elses`] the folders of all people on this PC. They are most often next to
/// each other, but one can have been moved to another drive.
pub fn know_people(folders: Vec<String>) {
    let _ = PEOPLE.set(folders);
}

/// Whether a path is in the folder of a person other than the one with this profile. What
/// everyone on the PC shares isn't.
pub fn is_someone_elses(path: &str, profile: &str) -> bool {
    let mut others = PEOPLE.get().into_iter().flatten();
    let is_in = |home: &String| is_within(path, home) && !is_within(profile, home);
    if !is_within(path, profile) && others.any(is_in) {
        return true;
    }
    parent(profile).is_some_and(|people| {
        is_within(path, &people)
            && !is_within(path, profile)
            && !is_within(path, &format!(r"{people}\Public"))
            && normalize(path) != normalize(&people)
    })
}

/// A text with each of the folders `old` in its paths as the folder that it leads to.
/// Windows keeps names such as `C:\Users\All Users` for setups from before they changed.
pub fn with_new_places(text: &str, old: &[(String, String)]) -> String {
    let mut out = text.to_string();
    for (old, new) in old
        .iter()
        .filter(|(old, new)| old.len() > 3 && !new.is_empty())
    {
        let mut now = String::new();
        let mut rest = out.as_str();
        while let Some(at) = find_ignoring_case(rest, old) {
            let (seen, after) = rest.split_at(at + old.len());
            let next = after.chars().next();
            match next.is_none_or(|c| "\\/\";,".contains(c)) {
                true => {
                    now.push_str(&seen[..at]);
                    now.push_str(new);
                }
                false => now.push_str(seen),
            }
            rest = after;
        }
        if !now.is_empty() {
            now.push_str(rest);
            out = now;
        }
    }
    out
}

/// Where a text of plain letters begins in another one, whatever its case.
fn find_ignoring_case(text: &str, part: &str) -> Option<usize> {
    let (text, part) = (text.as_bytes(), part.as_bytes());
    let is_here = |w: &[u8]| w.eq_ignore_ascii_case(part);
    text.windows(part.len()).position(is_here)
}

/// The last component of a path.
pub fn file_name(path: &str) -> &str {
    let p = path.trim_end_matches(['\\', '/']);
    p.rsplit(['\\', '/']).next().unwrap_or(p)
}

/// Whether a name fits a pattern where `*` stands for any text, ignoring case.
pub fn name_fits(pattern: &str, name: &str) -> bool {
    let (p, n) = (pattern.to_lowercase(), name.to_lowercase());
    let mut parts = p.split('*');
    let first = parts.next().unwrap_or("");
    let Some(mut rest) = n.strip_prefix(first) else {
        return false;
    };
    let mut parts: Vec<&str> = parts.collect();
    let Some(last) = parts.pop() else {
        return rest.is_empty();
    };
    for part in parts {
        match rest.find(part) {
            Some(i) => rest = &rest[i + part.len()..],
            None => return false,
        }
    }
    rest.ends_with(last)
}

/// Whether a path fits a pattern, folder by folder: `*` never reaches across a `\`.
pub fn path_fits(pattern: &str, path: &str) -> bool {
    let (p, n) = (normalize(pattern), normalize(path));
    let (p, n): (Vec<&str>, Vec<&str>) = (p.split('\\').collect(), n.split('\\').collect());
    p.len() == n.len() && p.iter().zip(&n).all(|(a, b)| name_fits(a, b))
}

/// Expands `%VAR%` with the given lookup. Unknown variables stay as written,
/// which later makes the path unjudgeable rather than wrong.
///
/// Longer than any command or path can be, the text stays as it is: a person's programs can
/// set a long variable and name it thousands of times.
pub fn expand_env(s: &str, lookup: &dyn Fn(&str) -> Option<String>) -> String {
    const LONGEST: usize = 300_000;
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) if end > 0 => {
                let name = &after[..end];
                match lookup(name) {
                    Some(v) if out.len() + v.len() > LONGEST => return s.to_string(),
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

/// A text with the short names in its paths (`C:\PROGRA~1`) as the long ones, which is how
/// everything else names those folders. `long` answers for one full path that is there.
pub fn with_long_names(text: &str, long: &dyn Fn(&str) -> Option<String>) -> String {
    /// More than any path or command has.
    const MOST: usize = 50;
    let mut out = text.to_string();
    let mut from = 0;
    for _ in 0..MOST {
        let Some(tilde) = out[from..].find('~').map(|i| from + i) else {
            break;
        };
        from = tilde + 1;
        if !out[from..].starts_with(|c: char| c.is_ascii_digit()) {
            continue;
        }
        let Some(colon) = out[..tilde].rfind(r":\").filter(|i| *i > 0) else {
            continue;
        };
        if !out.as_bytes()[colon - 1].is_ascii_alphabetic() {
            continue;
        }
        let ends = |c: char| c.is_whitespace() || c.is_control() || "\\/\",;|<>*?".contains(c);
        let end = out[tilde..].find(ends).map_or(out.len(), |i| tilde + i);
        let part = out[..tilde].rfind('\\').map_or(0, |i| i + 1);
        let whole = long(&out[colon - 1..end]);
        let Some(name) = whole.as_deref().map(file_name).filter(|n| !n.is_empty()) else {
            continue;
        };
        out.replace_range(part..end, name);
        from = part + name.len();
    }
    out
}

/// Whether a text names a variable that isn't surely the same for everyone on this PC.
pub fn names_own_place(raw: &str) -> bool {
    const SAME: [&str; 12] = [
        "systemroot",
        "windir",
        "systemdrive",
        "programfiles",
        "programfiles(x86)",
        "programw6432",
        "commonprogramfiles",
        "commonprogramfiles(x86)",
        "commonprogramw6432",
        "programdata",
        "allusersprofile",
        "public",
    ];
    let mut rest = raw;
    while let Some((_, after)) = rest.split_once('%') {
        let Some((name, next)) = after.split_once('%') else {
            break;
        };
        // `"%1" %*` is what a program is started with, not a variable.
        let is_name = |c: char| c.is_alphanumeric() || "_()-.".contains(c);
        if name.is_empty() || !name.chars().all(is_name) {
            rest = after;
            continue;
        }
        if !SAME.contains(&&*name.to_lowercase()) {
            return true;
        }
        rest = next;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_marks_are_one() {
        assert_eq!(normalize(r"C:\\A\\\b//c\\"), r"c:\a\b\c");
        assert_eq!(normalize(r"\\Server\\Share\x"), r"\\server\share\x");
        assert!(is_within(
            r"C:\Program Files\\Orbit\a",
            r"C:\Program Files\Orbit"
        ));
        assert!(is_judgeable(r"C:\D\Report..pdf") && !is_judgeable(r"C:\D\..\a"));
        let many = format!("C:{}a", r"\\".repeat(200_000));
        assert_eq!(normalize(&many), r"c:\a");
    }

    #[test]
    fn old_places_are_the_new_ones() {
        let known = |a: &str, b: &str| (a.to_string(), b.to_string());
        let old = [
            known(r"C:\Documents and Settings", r"C:\Users"),
            known(r"C:\Users\All Users", r"C:\ProgramData"),
            known(r"C:\ProgramData\Application Data", r"C:\ProgramData"),
        ];
        let new = |t: &str| with_new_places(t, &old);
        for old in [
            r"C:\Users\All Users\Orbit\a.exe",
            r"c:\programdata\application data\Orbit\a.exe",
            r"C:\Documents and Settings\All Users\Application Data\Orbit\a.exe",
        ] {
            let said = new(&format!("\"{old}\" -k"));
            assert_eq!(said.to_lowercase(), r#""c:\programdata\orbit\a.exe" -k"#);
        }
        let many = new(&r"C:\Users\All Users\x;".repeat(50_000));
        assert_eq!(many, r"C:\ProgramData\x;".repeat(50_000));
        for same in [
            "",
            r"C:\Users\All Users Tools\a.exe",
            r"C:\Users\Ann\é.exe",
            r"D:\Users\All Users\a.exe",
        ] {
            assert_eq!(new(same), same);
        }
    }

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
        assert!(is_judgeable(r"C:\Program Files (x86)\Harbor 1.0\"));
        // Windows would open C:\Program Files, a stream, or something else again.
        for other in [
            r"C:\Program Files.",
            r"C:\Program Files \Harbor",
            r"C:\Harbor\x.exe:hidden",
            r"C:\Harbor\x.exe::$DATA",
            r"C:\Har?or",
            "C:\\Harbor\n",
        ] {
            assert!(!is_judgeable(other), "{other:?}");
        }
    }

    #[test]
    fn parents() {
        assert_eq!(parent(r"C:\a\b.exe").as_deref(), Some(r"C:\a"));
        assert_eq!(parent(r"C:\b.exe").as_deref(), Some(r"C:\"));
        assert_eq!(file_name(r"C:\a\b.exe"), "b.exe");
    }

    #[test]
    fn patterns() {
        assert!(name_fits("Harbor", "harbor"));
        assert!(!name_fits("Harbor", "Harbor 2"));
        assert!(name_fits("Harbor*", "Harbor 2"));
        assert!(name_fits("Har*r*", "Harbor"));
        assert!(!name_fits("Har*x*", "Harbor"));
        assert!(name_fits("*2", "Harbor 2"));
        assert!(!name_fits("ab*ba", "aba"));
        assert!(path_fits(r"C:\Data\Harbor*", r"c:\data\Harbor 2\"));
        assert!(!path_fits(r"C:\Data\Harbor*", r"C:\Data\Harbor\Sub"));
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

    #[test]
    fn variables_that_are_the_same_for_everyone() {
        for own in [
            r"%LocalAppData%\Orbit\orbit.exe",
            r"%TEMP%\a.exe",
            r"%ORBIT_HOME%\a.exe",
            r"%ProgramFiles%\%USERNAME%\a.exe",
        ] {
            assert!(names_own_place(own), "{own}");
        }
        for same in [
            r"%ProgramFiles%\Orbit\orbit.exe",
            r"%ProgramFiles(x86)%\Orbit\orbit.exe",
            r#""C:\Orbit\orbit.exe" "%1" %*"#,
            r#""C:\Orbit\orbit.exe" %1 100% %2"#,
            r"C:\Orbit\orbit.exe",
            "%",
            "",
        ] {
            assert!(!names_own_place(same), "{same}");
        }
    }

    #[test]
    fn short_names() {
        let long = |p: &str| {
            let all = [
                (r"C:\PROGRA~1", r"C:\Program Files"),
                (
                    r"C:\Program Files\ORBITT~2",
                    r"C:\Program Files\Orbit Tools",
                ),
                (r"C:\a~1", r"C:\a~1"),
            ];
            all.iter()
                .find(|(s, _)| *s == p)
                .map(|(_, l)| l.to_string())
        };
        for (text, want) in [
            (
                r"C:\PROGRA~1\ORBITT~2\app.exe -k",
                r"C:\Program Files\Orbit Tools\app.exe -k",
            ),
            (r#""C:\PROGRA~1",0"#, r#""C:\Program Files",0"#),
            (r"C:\a~1\GONE~1\x", r"C:\a~1\GONE~1\x"),
            (
                r"D:\x.exe C:\PROGRA~1 ~1 C:~2 ~",
                r"D:\x.exe C:\Program Files ~1 C:~2 ~",
            ),
            ("ſ:\\a~1", "ſ:\\a~1"),
        ] {
            assert_eq!(with_long_names(text, &long), want);
        }
    }
}
