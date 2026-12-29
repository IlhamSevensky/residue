//! Which programs a command, a list of paths or a scheduled task starts, for telling who
//! can put another one in their place. Rather one too many than one too few.

use crate::paths::{expand_env, is_drive_absolute};

/// What Windows runs or loads, and what other programs run when it is given to them.
const ENDINGS: [&str; 58] = [
    ".exe",
    ".dll",
    ".sys",
    ".bat",
    ".cmd",
    ".com",
    ".ocx",
    ".ps1",
    ".vbs",
    ".vbe",
    ".js",
    ".jse",
    ".wsf",
    ".msi",
    ".scr",
    ".cpl",
    ".pif",
    ".lnk",
    ".url",
    ".msp",
    ".mst",
    ".msc",
    ".inf",
    ".reg",
    ".hta",
    ".wsh",
    ".ws",
    ".wsc",
    ".sct",
    ".chm",
    ".psm1",
    ".psd1",
    ".ps1xml",
    ".jar",
    ".war",
    ".class",
    ".py",
    ".pyw",
    ".pyc",
    ".pyz",
    ".mjs",
    ".cjs",
    ".ts",
    ".rb",
    ".pl",
    ".php",
    ".lua",
    ".tcl",
    ".sh",
    ".ahk",
    ".au3",
    ".node",
    ".ax",
    ".drv",
    ".xll",
    ".application",
    ".cs",
    ".csx",
];

/// What Windows tries when a program is named without its ending.
pub const ADDED: [&str; 5] = [".exe", ".com", ".bat", ".cmd", ".pif"];

/// More than Windows takes as a command. In a longer text nothing is looked for.
const LONGEST: usize = 32_767;

fn is_too_long(text: &str) -> bool {
    text.len() > LONGEST && text.encode_utf16().count() > LONGEST
}

/// No path to a program is longer, and no command names as many.
const LONGEST_PATH: usize = 1024;
const MOST: usize = 200;

pub fn has_known_ending(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    ENDINGS.iter().any(|e| lower.ends_with(e))
}

/// Every program or part of one that a text names by a full path, wherever in the text it
/// is.
pub fn programs_in(text: &str, env: &dyn Fn(&str) -> Option<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if is_too_long(text) {
        return out;
    }
    let text = as_read(text, env);
    if is_too_long(&text) {
        return out;
    }
    for path in paths_in(&text) {
        let end = (0..=LONGEST_PATH.min(path.len())).rev();
        let end = end.into_iter().find(|i| path.is_char_boundary(*i));
        let path = &path[..end.unwrap_or(0)];
        let lower = path.to_ascii_lowercase();
        // `C:\Orbit.com Tools\app.exe`: every place where it could end counts.
        let ends = ENDINGS.iter().flat_map(|e| {
            let len = e.len();
            lower.match_indices(e).map(move |(at, _)| at + len)
        });
        for end in ends {
            let whole = lower[end..]
                .chars()
                .next()
                .is_none_or(|c| !c.is_alphanumeric());
            let p = path[..end].to_string();
            if whole && out.len() < MOST && !out.contains(&p) {
                out.push(p);
            }
        }
    }
    out
}

/// From each `C:\` to what no path can hold, or to the next path.
fn paths_in(text: &str) -> Vec<&str> {
    let mut starts = Vec::new();
    for (i, _) in text.match_indices(r":\") {
        let letter = text[..i].chars().next_back();
        if letter.is_some_and(|c| c.is_ascii_alphabetic()) {
            starts.push(i - 1);
        }
    }
    let one = |(n, start): (usize, &usize)| {
        let next = starts.get(n + 1).copied().unwrap_or(text.len());
        let rest = &text[*start..next];
        let bad = |c: char| c.is_control() || ":\"<>|*?".contains(c);
        let end = rest[3..].find(bad).map_or(rest.len(), |i| i + 3);
        &rest[..end]
    };
    starts.iter().enumerate().map(one).collect()
}

/// A text with the values of its variables, in the way of commands and of PowerShell, and with
/// this PC's drives by their letters.
fn as_read(text: &str, env: &dyn Fn(&str) -> Option<String>) -> String {
    let text = expand_env(&with_percent(text), env).replace('/', r"\");
    without_shares(&text)
}

/// `$env:NAME` and `${env:NAME}` as `%NAME%`.
fn with_percent(text: &str) -> std::borrow::Cow<'_, str> {
    const SIGNS: [(&str, bool); 2] = [("$env:", false), ("${env:", true)];
    if !text.contains('$') {
        return text.into();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('$') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let sign = SIGNS.iter().find(|(s, _)| {
            let start = rest.get(..s.len());
            start.is_some_and(|r| r.eq_ignore_ascii_case(s))
        });
        let named = sign.and_then(|(s, closed)| {
            let after = &rest[s.len()..];
            let end = match closed {
                // No name of a variable is longer.
                true => after.char_indices().take(256).find(|(_, c)| *c == '}')?.0,
                false => {
                    let more = |c: char| c.is_alphanumeric() || c == '_';
                    after.find(|c| !more(c)).unwrap_or(after.len())
                }
            };
            let used = s.len() + end + usize::from(*closed);
            (end > 0).then(|| (&after[..end], &rest[used..]))
        });
        match named {
            Some((name, after)) => {
                out.push_str(&format!("%{name}%"));
                rest = after;
            }
            None => {
                out.push('$');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out.into()
}

/// `\\localhost\C$\` as `C:\`. The name can be any that this PC has.
fn without_shares(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find(r"$\") {
        let before = &rest[..i];
        let share = before.strip_suffix(|c: char| c.is_ascii_alphabetic());
        let host = share
            .and_then(|s| s.strip_suffix('\\'))
            .and_then(|s| s.rfind(r"\\").map(|at| (at, &s[at + 2..])))
            .filter(|(_, host)| !host.is_empty() && !host.contains(['\\', ' ', '"']));
        match host {
            Some((at, _)) => {
                out.push_str(&before[..at]);
                out.push_str(&before[i - 1..]);
                out.push_str(r":\");
            }
            None => out.push_str(&rest[..i + 2]),
        }
        rest = &rest[i + 2..];
    }
    out.push_str(rest);
    out
}

/// An address such as `file:///C:/Orbit%20Tools/a.dll` with the characters that it stands for.
/// `None` for a text without one.
fn as_paths(text: &str) -> Option<String> {
    let has = |part: &str| {
        let all = text.as_bytes().windows(part.len());
        all.into_iter()
            .any(|w| w.eq_ignore_ascii_case(part.as_bytes()))
    };
    if !text.contains('%') || !has("file:") {
        return None;
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let code = text.get(i + 1..i + 3).filter(|_| bytes[i] == b'%');
        let code = code.filter(|c| c.bytes().all(|b| b.is_ascii_hexdigit()));
        match code.and_then(|c| u8::from_str_radix(c, 16).ok()) {
            Some(b) => {
                out.push(b);
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    Some(String::from_utf8_lossy(&out).into_owned())
}

/// Whether a text names this folder or something in it, whatever the ending. `usual` gives
/// a path as Windows reads it.
pub fn names_folder(
    text: &str,
    folder: &str,
    env: &dyn Fn(&str) -> Option<String>,
    usual: &dyn Fn(&str) -> String,
) -> bool {
    as_paths(text).is_some_and(|t| names_it(&t, folder, env, usual))
        || names_it(text, folder, env, usual)
}

fn names_it(
    text: &str,
    folder: &str,
    env: &dyn Fn(&str) -> Option<String>,
    usual: &dyn Fn(&str) -> String,
) -> bool {
    if !text.contains([':', '%', '\\', '/']) {
        return false;
    }
    let text = as_read(text, env);
    let folder = folder.trim_end_matches('\\').to_lowercase();
    let is_in = |path: &str| {
        let path = path.to_lowercase();
        path.strip_prefix(folder.as_str()).is_some_and(ends_name)
    };
    let paths = paths_in(&text);
    // Too much to look at closely: then the folder's own name is enough.
    if is_too_long(&text) || paths.len() > MOST {
        return text.to_lowercase().contains(below_first(&folder));
    }
    let named = paths.iter().any(|p| {
        let (whole, first) = without_options(p);
        [p, whole, first]
            .iter()
            .any(|p| is_in(p) || is_in(&usual(p)))
    });
    named || without_drive(&text.to_lowercase(), &folder)
}

/// Whether a folder's name ends where this begins: with nothing, the next option, or a
/// character that isn't more of the name, such as one of a script.
fn ends_name(rest: &str) -> bool {
    let rest = rest.trim_end();
    let more = |c: char| c.is_alphanumeric() || " _-.([{~@#$!".contains(c);
    [" -", r" \", " &", " |", " >", " ;", " ,"]
        .iter()
        .any(|e| rest.starts_with(e))
        || !rest.chars().next().is_some_and(more)
}

/// `\orbit\cache` of `c:\programdata\orbit\cache`, and `\orbit` of `c:\orbit`.
fn below_first(folder: &str) -> &str {
    let parts: Vec<usize> = folder.match_indices('\\').map(|(i, _)| i).collect();
    let from = parts.get(1).or(parts.first());
    from.map_or(folder, |i| &folder[*i..])
}

/// Whether the folder is there without its drive's letter: `\ProgramData\Orbit`, or after
/// `\\?\Volume{...}` or `\Device\HarddiskVolume3`. Both in small letters.
fn without_drive(text: &str, folder: &str) -> bool {
    let Some(rest) = folder.get(2..).filter(|r| r.len() > 1) else {
        return false;
    };
    text.match_indices(rest).any(|(at, _)| {
        let before = &text[..at];
        let volume = before.trim_end_matches(|c: char| c.is_ascii_digit());
        let starts = match before.chars().next_back() {
            None => true,
            Some(c) => c.is_whitespace() || "\"'`=,;(}".contains(c),
        };
        (starts || volume.ends_with(r"\harddiskvolume")) && ends_name(&text[at + rest.len()..])
    })
}

/// Whether a text can be about this folder in a way that [`names_folder`] doesn't see: a
/// script puts the path together, it goes on where the folder's name ends, or it is given to
/// PowerShell as a code. For the question whether a folder can go, where one too many does
/// no harm. `is_there` says whether something has this path.
pub fn can_mean_folder(
    text: &str,
    folder: &str,
    env: &dyn Fn(&str) -> Option<String>,
    usual: &dyn Fn(&str) -> String,
    is_there: &dyn Fn(&str) -> bool,
) -> bool {
    let lower = text.to_lowercase();
    let code = in_code(text);
    let last = folder.trim_end_matches('\\').to_lowercase();
    let last = &last[last.rfind('\\').map_or(0, |i| i + 1)..];
    let mean = |text: &str| {
        let text = as_read(text, env).to_lowercase();
        let folder = folder.trim_end_matches('\\').to_lowercase();
        !is_too_long(&text) && (goes_on(&text, &folder, is_there) || in_parts(&text, &folder))
    };
    lower.contains(last) && mean(text)
        || code.is_some_and(|c| names_folder(&c, folder, env, usual) || mean(&c))
}

/// `C:\Orbit bin\run.exe`, where there is no folder `C:\Orbit bin`.
fn goes_on(text: &str, folder: &str, is_there: &dyn Fn(&str) -> bool) -> bool {
    let longer = paths_in(text).into_iter().take(MOST).filter_map(|p| {
        let rest = p.strip_prefix(folder).filter(|r| r.starts_with(' '))?;
        let end = rest.find('\\').unwrap_or(rest.len());
        Some(p[..folder.len() + end].trim_end())
    });
    longer.into_iter().any(|p| !is_there(p))
}

/// `Join-Path $env:ProgramData 'Orbit\run.ps1'`: the shared folder in any of its names, and
/// then each part of the rest, not in a folder of another name.
fn in_parts(text: &str, folder: &str) -> bool {
    const SHARED: [&str; 4] = [
        "programdata",
        "allusersprofile",
        "commonapplicationdata",
        "common_appdata",
    ];
    let mut parts = folder.split('\\').skip(1);
    if parts.next() != Some(SHARED[0]) || !SHARED.iter().any(|s| text.contains(s)) {
        return false;
    }
    let mut above = SHARED[0];
    let mut from = 0;
    for part in parts {
        let found = text[from..].match_indices(part).find(|(at, _)| {
            let at = from + at;
            let before = &text[..at];
            let starts = match before.strip_suffix('\\') {
                Some(up) => {
                    // `.\Orbit` in a script is in the folder that it works in.
                    let up = match up.strip_suffix('.') {
                        Some(rest) if !rest.ends_with(char::is_alphanumeric) => rest,
                        _ => up,
                    };
                    up.ends_with(above) || !up.ends_with(|c: char| c.is_alphanumeric() || c == '.')
                }
                None => !before.ends_with(|c: char| c.is_alphanumeric() || "_-.".contains(c)),
            };
            starts && ends_name(&text[at + part.len()..])
        });
        let Some((at, _)) = found else { return false };
        from += at + part.len();
        above = part;
    }
    from > 0
}

/// What PowerShell is given with `-EncodedCommand`, which can be written shorter. The program
/// itself can be in another text, such as the setting of a program that runs others.
fn in_code(text: &str) -> Option<String> {
    const OPTION: &str = "encodedcommand";
    let mut out = String::new();
    let mut words = text.split_whitespace().peekable();
    while let Some(word) = words.next() {
        // It takes the longer dashes as well.
        let marks = ['-', '/', '\u{2013}', '\u{2014}', '\u{2015}'];
        let option = word.strip_prefix(marks).map(str::to_lowercase);
        let is_it = option.is_some_and(|o| !o.is_empty() && (OPTION.starts_with(&o) || o == "ec"));
        if !is_it {
            continue;
        }
        // For another program it can be anything, also the next option.
        let code = words.peek().map(|w| w.trim_matches(['"', '\'']));
        if let Some(text) = code.and_then(decoded) {
            out.push_str(&text);
            out.push('\n');
        }
    }
    (!out.is_empty()).then_some(out)
}

/// Reads base64 of UTF-16.
fn decoded(code: &str) -> Option<String> {
    let (mut bytes, mut bits, mut count) = (Vec::new(), 0u32, 0);
    for c in code.bytes().take_while(|c| *c != b'=') {
        let six = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = bits << 6 | u32::from(six);
        count += 6;
        if count >= 8 {
            count -= 8;
            bytes.push((bits >> count) as u8);
            bits &= (1 << count) - 1;
        }
    }
    let units = bytes.as_chunks::<2>().0;
    let units: Vec<u16> = units.iter().map(|b| u16::from_le_bytes(*b)).collect();
    Some(String::from_utf16_lossy(&units))
}

/// A path in a command, up to its first option, and up to the first space in its last
/// part.
fn without_options(path: &str) -> (&str, &str) {
    let options = [" -", r" \"].iter().filter_map(|o| path.find(o));
    let whole = path[..options.min().unwrap_or(path.len())].trim_end();
    let name = whole.rfind('\\').map_or(0, |i| i + 1);
    let first = whole[name..].find(' ').map_or(whole.len(), |i| name + i);
    (whole, &whole[..first])
}

/// The same for a command. Its program can also be named without an ending that is known,
/// and so can what is given to it: `node.exe C:\Orbit\server`.
pub fn started_by(command: &str, env: &dyn Fn(&str) -> Option<String>) -> Vec<String> {
    let plain = |text: &str| match with_drives(text, env) {
        Some(whole) => started_by_plain(&whole, env),
        None => started_by_plain(text, env),
    };
    let mut out = match as_paths(command) {
        Some(paths) => plain(&paths),
        None => plain(command),
    };
    for p in in_code(command).iter().flat_map(|c| plain(c)) {
        add(&mut out, &p);
    }
    out
}

/// `-jar /ProgramData/Orbit/a.jar` with the marks that Windows writes itself. Only where a
/// word has more than one, so that `/s` stays an option, and not in a web address.
fn with_backslashes(text: &str) -> Option<String> {
    if text.matches('/').take(2).count() < 2 {
        return None;
    }
    let ends = |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '=' | ',' | ';' | '|');
    let mut out = String::with_capacity(text.len());
    let mut changed = false;
    for part in text.split_inclusive(ends) {
        let word = part.trim_end_matches(ends);
        if word.starts_with('/') && word.matches('/').count() > 1 && !word.contains("//") {
            out.push_str(&word.replace('/', "\\"));
            out.push_str(&part[word.len()..]);
            changed = true;
        } else {
            out.push_str(part);
        }
    }
    changed.then_some(out)
}

/// Paths that Windows takes without a drive's letter, on the drive that Windows is on:
/// `\Orbit\a.exe`, `\Device\HarddiskVolume3\...`, `\\?\Volume{...}\...`, and `\SystemRoot\...`.
/// `None` for a text without one.
fn with_drives(text: &str, env: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    if is_too_long(text) {
        return None;
    }
    let turned = with_backslashes(text);
    let text = turned.as_deref().unwrap_or(text);
    if !text.contains('\\') {
        return None;
    }
    let drive = env("SystemDrive").filter(|d| d.len() == 2)?;
    let lower = text.to_ascii_lowercase();
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for (at, _) in lower.match_indices('\\') {
        if at < from {
            continue;
        }
        let rest = &lower[at..];
        let (used, put) = if rest.starts_with(r"\systemroot\") {
            (r"\systemroot".len(), env("SystemRoot").unwrap_or_default())
        } else if let Some(n) = rest.strip_prefix(r"\device\harddiskvolume") {
            let digits = n.len() - n.trim_start_matches(|c: char| c.is_ascii_digit()).len();
            (rest.len() - n.len() + digits, drive.clone())
        } else if let Some(n) = [r"\\?\volume{", r"\\.\volume{", r"\??\volume{"]
            .iter()
            .find_map(|p| rest.strip_prefix(p))
        {
            let Some(end) = n.char_indices().take(64).find(|(_, c)| *c == '}') else {
                continue;
            };
            (rest.len() - n.len() + end.0 + 1, drive.clone())
        } else {
            let before = lower[..at].chars().next_back();
            let starts = before.is_none_or(|c| c.is_whitespace() || "\"'`=,;(".contains(c));
            let named = rest[1..].starts_with(|c: char| c.is_alphanumeric() || "_.$%".contains(c));
            if !starts || !named {
                continue;
            }
            (0, drive.clone())
        };
        if used > 0 && !rest[used..].starts_with('\\') {
            continue;
        }
        out.push_str(&text[from..at]);
        out.push_str(&put);
        from = at + used;
    }
    if out.is_empty() {
        return None;
    }
    out.push_str(&text[from..]);
    Some(out)
}

fn started_by_plain(command: &str, env: &dyn Fn(&str) -> Option<String>) -> Vec<String> {
    let mut out = programs_in(command, env);
    if is_too_long(command) {
        return out;
    }
    let text = as_read(command, env);
    if is_too_long(&text) {
        return out;
    }
    for path in paths_in(&text).into_iter().take(MOST) {
        let start = path.as_ptr() as usize - text.as_ptr() as usize;
        let (whole, first) = match text[start + path.len()..].starts_with('"') {
            true => (path, path),
            false => without_options(path),
        };
        // A path in a script can end at one of these, though a name can hold them too:
        // `cd C:\Orbit && run.cmd`.
        let ends = ['\'', ')', '&', '+', '}', ']', '=', ';', ',', '|'];
        let short = whole.split(ends).next().unwrap_or(whole).trim_end();
        let is_told = |out: &[String], p: &str| out.iter().any(|k| p.starts_with(k.as_str()));
        let all = match is_told(&out, whole) {
            // `C:\R&D\orbit.exe` is no command that goes to another folder first.
            true if text[..start].trim_matches(['"', ' ']).is_empty() => &[][..],
            true => &[short],
            false => &[whole, first, short],
        };
        let all: Vec<&str> = all.iter().filter(|p| !is_told(&out, p)).copied().collect();
        for p in all {
            add(&mut out, p.trim_end_matches(['\\', '*']));
        }
    }
    out
}

fn add(out: &mut Vec<String>, path: &str) {
    let fits = path.len() > 3 && path.len() <= LONGEST_PATH && out.len() < 2 * MOST;
    if fits && !out.iter().any(|p| p == path) {
        out.push(path.to_string());
    }
}

/// The COM classes that a scheduled task runs instead of a program.
pub fn classes_of_task(xml: &str) -> Vec<String> {
    let all = elements(xml, "ComHandler");
    let ids = all.iter().flat_map(|a| elements(a, "ClassId"));
    ids.map(|id| plain(id).trim().to_string()).collect()
}

/// What the task gives to those classes, which can load what it names.
fn given_to_classes(xml: &str) -> Vec<String> {
    let all = elements(xml, "ComHandler");
    let data = all.iter().flat_map(|a| elements(a, "Data"));
    data.map(plain).filter(|t| !t.trim().is_empty()).collect()
}

/// Everything that a program, what it is given and the folder it starts in can name: each for
/// itself, and together as Windows runs them.
pub fn whole(program: &str, given: &str, dir: &str) -> Vec<String> {
    let bare = |t: &str| t.trim().trim_matches('"').to_string();
    let (program, given, dir) = (bare(program), given.trim(), bare(dir));
    let mut out = vec![format!("\"{program}\" {given}"), given.to_string()];
    if !dir.is_empty() {
        let has_folder = program.contains([':', '%']) || program.starts_with(['\\', '/']);
        if !has_folder {
            let up = dir.trim_end_matches(['\\', '/']);
            out.push(format!(r#""{up}\{program}" {given}"#));
        }
        out.push(dir);
    }
    out.retain(|t| !t.trim().is_empty());
    out
}

/// What each action of a scheduled task is told to run: the program, what is given to it, and
/// the folder it runs in.
fn actions(xml: &str) -> Vec<[String; 3]> {
    let of = |action: &str, name: &str| {
        let all = elements(action, name);
        all.first().map(|t| plain(t)).unwrap_or_default()
    };
    let all = elements(xml, "Exec").into_iter();
    all.map(|a| ["Command", "Arguments", "WorkingDirectory"].map(|n| of(a, n)))
        .collect()
}

/// The texts of a scheduled task that can name something: see [`whole`].
pub fn texts_of_task(xml: &str) -> Vec<String> {
    let all = actions(xml).into_iter();
    all.flat_map(|[program, given, dir]| whole(&program, &given, &dir))
        .chain(given_to_classes(xml))
        .collect()
}

/// The same for a scheduled task, given as Windows' XML.
pub fn started_by_task(xml: &str, env: &dyn Fn(&str) -> Option<String>) -> Vec<String> {
    let mut out = Vec::new();
    for [program, given, dir] in actions(xml) {
        for text in whole(&program, &given, &dir) {
            for p in started_by(&text, env) {
                add(&mut out, &p);
            }
        }
        let dir = expand_env(dir.trim().trim_matches('"'), env).replace('/', r"\");
        for p in in_folder(&dir) {
            add(&mut out, &p);
        }
    }
    for text in given_to_classes(xml) {
        started_by(&text, env).iter().for_each(|p| add(&mut out, p));
    }
    out
}

/// What a program that works in this folder can start: whoever can put something there
/// decides what a name without a folder means, and so does who can put another folder in
/// its place.
pub fn in_folder(dir: &str) -> Vec<String> {
    let dir = dir.trim_end_matches('\\');
    let all = [dir.to_string(), format!(r"{dir}\any.exe")];
    all.into_iter().filter(|p| is_drive_absolute(p)).collect()
}

/// What is in each element of this name. Task Scheduler writes them without a prefix.
fn elements<'a>(xml: &'a str, name: &str) -> Vec<&'a str> {
    let (open, close) = (format!("<{name}"), format!("</{name}>"));
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(i) = rest.find(&open) {
        rest = &rest[i + open.len()..];
        let Some(start) = rest.find('>') else { break };
        if !rest.starts_with(|c: char| c == '>' || c.is_whitespace()) {
            continue;
        }
        let body = &rest[start + 1..];
        let Some(end) = body.find(&close) else { break };
        out.push(&body[..end]);
        rest = &body[end..];
    }
    out
}

/// XML's ways to write a character, as the character.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let known = rest.find(';').and_then(|end| {
            let name = &rest[1..end];
            let c = match name {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                _ => {
                    let number = name.strip_prefix('#')?;
                    let code = match number.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16),
                        None => number.parse(),
                    };
                    char::from_u32(code.ok()?)?
                }
            };
            Some((c, end + 1))
        });
        let (c, taken) = known.unwrap_or(('&', 1));
        out.push(c);
        rest = &rest[taken..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(name: &str) -> Option<String> {
        name.eq_ignore_ascii_case("ProgramData")
            .then(|| r"C:\ProgramData".into())
    }

    #[test]
    fn marks_that_windows_takes_as_well() {
        let find = |t: &str| started_by(t, &env);
        let jar = [r"C:\ProgramData\Orbit\a.jar"];
        let variable = |n: &str| {
            env(n).or_else(|| (n.eq_ignore_ascii_case("SystemDrive")).then(|| "C:".into()))
        };
        let on_c = started_by("-jar /ProgramData/Orbit/a.jar", &variable);
        assert_eq!(on_c, jar);
        for not_a_path in ["/s /q", "https://zephyr.example/a.exe"] {
            let all = find(not_a_path);
            assert!(!all.iter().any(|p| p.contains(r"C:\")), "{all:?}");
        }
        for dash in ["\u{2013}", "\u{2014}", "\u{2015}", "/"] {
            let code =
                "JgAgAEMAOgBcAFAAcgBvAGcAcgBhAG0ARABhAHQAYQBcAE8AcgBiAGkAdABcAGEALgBwAHMAMQA=";
            let all = find(&format!("powershell {dash}enc {code}"));
            assert!(
                all.iter().any(|p| p == r"C:\ProgramData\Orbit\a.ps1"),
                "{dash}: {all:?}"
            );
        }
    }

    #[test]
    fn programs_that_a_text_names() {
        let find = |t: &str| programs_in(t, &env);
        assert_eq!(
            find(r#""C:\Orbit\app.exe" --log C:\logs\a.txt"#),
            [r"C:\Orbit\app.exe"]
        );
        assert_eq!(
            find("%ProgramData%/Orbit/svc.exe -k"),
            [r"C:\ProgramData\Orbit\svc.exe"]
        );
        assert_eq!(find(r"\??\C:\Orbit\d.sys"), [r"C:\Orbit\d.sys"]);
        let both = find(r"C:\Orbit.com Tools\app.exe,C:\b.dll");
        assert_eq!(
            both,
            [r"C:\Orbit.com Tools\app.exe", r"C:\Orbit.com", r"C:\b.dll"]
        );
        for script in [
            r"C:\Orbit\orbit.jar",
            r"C:\Orbit\run.py",
            r"C:\Orbit\page.hta",
            r"C:\Orbit\run.mjs",
        ] {
            assert_eq!(find(&format!("tool -x {script} -y")), [script]);
        }
        // Letters of more than one byte right before the next path.
        assert_eq!(find("C:\\a.exe \u{17f}:\\x"), [r"C:\a.exe"]);
        for none in [
            "",
            r"C:\Orbit",
            r":\",
            "É:\\a.exe",
            r"C:\Orbit\x.executed",
            "app.exe",
        ] {
            assert!(find(none).is_empty(), "{none}");
        }
    }

    /// Windows takes them all, and so must the question who could put another program there.
    #[test]
    fn programs_named_without_a_drives_letter() {
        let env = |name: &str| match name.to_ascii_lowercase().as_str() {
            "systemdrive" => Some("C:".into()),
            "systemroot" => Some(r"C:\Windows".into()),
            other => env(other),
        };
        let all = |t: &str| started_by(t, &env);
        for text in [
            r"\ProgramData\Orbit\svc.exe",
            r#""\ProgramData\Orbit\svc.exe" -k"#,
            r"\Device\HarddiskVolume3\ProgramData\Orbit\svc.exe",
            r"\\?\Volume{0a1b}\ProgramData\Orbit\svc.exe",
            r"\\?\GLOBALROOT\Device\HarddiskVolume12\ProgramData\Orbit\svc.exe",
        ] {
            let found = all(text);
            assert!(
                found.contains(&r"C:\ProgramData\Orbit\svc.exe".into()),
                "{text}"
            );
        }
        assert_eq!(
            all(r"\SystemRoot\..\ProgramData\Orbit\d.sys"),
            [r"C:\Windows\..\ProgramData\Orbit\d.sys"]
        );
        // `& C:\ProgramData\Orbit\a.ps1`
        let code = "powershell -NoP -enc JgAgAEMAOgBcAFAAcgBvAGcAcgBhAG0ARABhAHQAYQBcAE8AcgBiAGkAdABcAGEALgBwAHMAMQA=";
        assert_eq!(all(code), [r"C:\ProgramData\Orbit\a.ps1"]);
        for none in [
            r"HKLM\Software\Orbit",
            r"\\server\share\a.exe",
            "a.exe /S",
            r"\Device\x",
        ] {
            let found = all(none);
            let known = found.iter().all(|p| p == r"C:\Device\x");
            assert!(known, "{none}: {found:?}");
        }
    }

    /// A task and a shortcut keep the program and what it is given apart.
    #[test]
    fn a_code_that_is_given_to_powershell_is_read() {
        // `& C:\ProgramData\Orbit\a.ps1`
        const CODE: &str = "-NoP -enc JgAgAEMAOgBcAFAAcgBvAGcAcgBhAG0ARABhAHQAYQBcAE8AcgBiAGkAdABcAGEALgBwAHMAMQA=";
        let task = |command: &str, given: &str, dir: &str| {
            format!("<Exec><Command>{command}</Command><Arguments>{given}</Arguments><WorkingDirectory>{dir}</WorkingDirectory></Exec>")
        };
        let script = r"C:\ProgramData\Orbit\a.ps1".to_string();
        let xml = task("powershell.exe", CODE, "");
        assert!(started_by_task(&xml, &env).contains(&script));
        let same = |p: &str| p.to_string();
        let folder = r"C:\ProgramData\Orbit";
        let names = |t: &str| {
            names_folder(t, folder, &env, &same)
                || can_mean_folder(t, folder, &env, &same, &|_| true)
        };
        assert!(texts_of_task(&xml).iter().any(|t| names(t)));
        // Some program runs it with what is set in another place.
        assert!(names(CODE) && started_by(CODE, &env).contains(&script));
        assert!(names(&format!("pwsh -e x -ExecutionPolicy Bypass {CODE}")));
        assert!(names(r"powershell cd $env:ProgramData; .\Orbit\a.ps1"));
        assert!(!names("node -e run") && !names(r"$env:ProgramData\Tide\v1.\Orbit\a.ps1"));
        // The program is named from the folder that it starts in.
        let xml = task(r"Orbit\svc.exe", "-k", r"C:\ProgramData");
        assert!(started_by_task(&xml, &env).contains(&r"C:\ProgramData\Orbit\svc.exe".into()));
        assert!(texts_of_task(&xml).iter().any(|t| names(t)));
    }

    #[test]
    fn a_program_named_without_its_ending() {
        let find = |t: &str| started_by(t, &env);
        assert_eq!(
            find(r"C:\ProgramData\Orbit\svc -k C:\logs"),
            [r"C:\ProgramData\Orbit\svc", r"C:\logs"]
        );
        assert_eq!(
            find(r"node.exe C:\ProgramData\Orbit\server --port 80"),
            [r"C:\ProgramData\Orbit\server"]
        );
        assert_eq!(
            find(r#"java -cp "C:\Orbit App\lib\*" Main"#),
            [r"C:\Orbit App\lib"]
        );
        assert_eq!(
            find(r#""%ProgramData%\Orbit App\svc" -k"#),
            [r"C:\ProgramData\Orbit App\svc"]
        );
        assert_eq!(
            find(r"C:\Orbit App\svc run"),
            [r"C:\Orbit App\svc run", r"C:\Orbit App\svc"]
        );
        assert_eq!(find(r"C:\Orbit App\svc.exe run"), [r"C:\Orbit App\svc.exe"]);
        for none in ["", "svc -k", r"C:\", r"\\pc\share\svc"] {
            assert!(find(none).is_empty(), "{none}");
        }
        // Any program can write such a value.
        for n in [2_000, 8_000, 500_000] {
            let many = format!(r"C:\{}", ".exe".repeat(n));
            let size: usize = find(&many).iter().map(String::len).sum();
            assert!(size < 200_000, "{n}: {size}");
        }
    }

    #[test]
    fn texts_that_name_a_folder() {
        let usual = |p: &str| p.replace(r"\Other\..", "").replace("ORBIT~1", "Orbit");
        let names = |t: &str| names_folder(t, r"C:\ProgramData\Orbit", &env, &usual);
        for yes in [
            r"C:\ProgramData\Orbit",
            r"node.exe %ProgramData%/orbit/server --port 80",
            r#"svc.exe --config "C:\ProgramData\Orbit\app.ini""#,
            r"svc.exe --dir C:\ProgramData\Orbit -v",
            r"svc.exe C:\ProgramData\Orbit\a -d ..\..",
            r"C:\ProgramData\Other\..\Orbit\a.exe",
            r"C:\ProgramData\ORBIT~1\a.exe",
            r"C:\a.exe;C:\ProgramData\Orbit;C:\b",
            r"Set-Location 'C:\ProgramData\Orbit'; .\run.ps1",
            r"(Resolve-Path C:\ProgramData\Orbit)",
            r"cd /d C:\ProgramData\Orbit&&run.bat",
            r"cd C:\ProgramData\Orbit && run.bat",
            r"{C:\ProgramData\Orbit}",
            r"C:\ProgramData\Orbit+C:\x",
            "file:///C:/ProgramData/Orbit/run.bat",
            "URL=file:///C:/ProgramData/%4Frbit/a%20b/run.bat",
            "FILE:///c:/programdata/orbit%2Fa.vsto|vstolocal",
        ] {
            assert!(names(yes), "{yes}");
        }
        // Any program of the person can write such a value.
        let begun = std::time::Instant::now();
        let odd = "${env:".repeat(300_000);
        assert!(!names(&odd) && started_by(&odd, &env).is_empty());
        assert!(begun.elapsed().as_secs() < 5);
        // Too long to look at closely.
        let long = "x".repeat(40_000);
        assert!(names(&format!(r"{long} C:\ProgramData\Orbit\a.exe")));
        assert!(!names(&format!(r"{long} C:\ProgramData\Tide\a.exe")));
        let many = r"C:\a;".repeat(300);
        assert!(names(&format!(r"{many}C:\ProgramData\Orbit\a.exe")));
        assert!(!names(&many));
        let tools = |t: &str| names_folder(t, r"C:\ProgramData\Orbit Tools", &env, &usual);
        assert!(tools("file:///C:/ProgramData/Orbit%20Tools/Orbit.dll"));
        let dll = started_by("file:///C:/ProgramData/Orbit%20Tools/Orbit.dll", &env);
        assert_eq!(dll, [r"C:\ProgramData\Orbit Tools\Orbit.dll"]);
        for yes in [
            r"& $env:ProgramData\Orbit\run.ps1",
            r"& ${env:ProgramData}\Orbit\run.ps1",
            r"$ENV:programdata/Orbit/run.ps1",
            r"cd C:\ProgramData\Orbit ; .\run.ps1",
            r"\ProgramData\Orbit\svc.exe",
            r"\\?\Volume{0a1b}\ProgramData\Orbit\svc.exe",
            r"\Device\HarddiskVolume3\ProgramData\Orbit\svc.sys",
            r"\\localhost\C$\ProgramData\Orbit\svc.exe",
            r"start \\127.0.0.1\c$\ProgramData\Orbit",
        ] {
            assert!(names(yes), "{yes}");
        }
        // The last part alone can be anyone's.
        let cache = |t: &str| names_folder(t, r"C:\ProgramData\Orbit\Cache", &env, &usual);
        assert!(!cache(&format!(r"{long} C:\ProgramData\Tide\Cache\a")));
        assert!(cache(&format!(r"{long} C:\ProgramData\Orbit\Cache\a")));
        assert_eq!(
            started_by(r"& $env:ProgramData\Orbit\run.ps1", &env),
            [r"C:\ProgramData\Orbit\run.ps1"]
        );
        for no in [
            "",
            r"D:\Old\ProgramData\Orbit\a.exe",
            r"$env:ProgramData2\Orbit\a.exe",
            r"$Orbit\a.exe",
            r"\\pc\share$\ProgramData2\Orbit",
            r"C:\ProgramData\Orbit Tools\a.exe",
            r"C:\ProgramData\Orbital\a.exe",
            r"C:\ProgramData\Orbit-2\a.exe",
            r"C:\ProgramData\Orbit.old",
            r"D:\ProgramData\Orbit\a.exe",
        ] {
            assert!(!names(no), "{no}");
        }
    }

    #[test]
    fn texts_that_can_mean_a_folder() {
        let usual = |p: &str| p.to_string();
        let there = |p: &str| p == r"c:\programdata\orbit tools";
        let can = |t: &str| can_mean_folder(t, r"C:\ProgramData\Orbit", &env, &usual, &there);
        for yes in [
            r"Join-Path $env:ProgramData 'Orbit\run.ps1'",
            r"[Environment]::GetFolderPath('CommonApplicationData') + '\Orbit\run.ps1'",
            r#"Run s.ExpandEnvironmentStrings("%ProgramData%") & "\Orbit\run.exe""#,
            r"cd /d %ProgramData% && Orbit\run.bat",
            r"start /d C:\ProgramData\Orbit bin\run.exe",
            // & C:\ProgramData\Orbit\a.ps1
            "powershell -NoP -enc JgAgAEMAOgBcAFAAcgBvAGcAcgBhAG0ARABhAHQAYQBcAE8AcgBiAGkAdABcAGEALgBwAHMAMQA=",
        ] {
            assert!(can(yes), "{yes}");
        }
        for no in [
            "",
            r"C:\ProgramData\Tide\a.exe",
            r"C:\ProgramData\Tide\Orbit\a.exe",
            r"C:\ProgramData\Orbit Tools\a.exe",
            r"C:\Orbit\a.exe",
            "powershell -File a.ps1",
            "powershell -enc !!",
        ] {
            assert!(!can(no), "{no}");
        }
        let cache =
            |t: &str| can_mean_folder(t, r"C:\ProgramData\Orbit\Cache", &env, &usual, &there);
        assert!(cache(r"cd %ProgramData%\Orbit && Cache\run.bat"));
        assert!(!cache(r"C:\ProgramData\Tide\Cache\a.exe"));
        assert!(!cache(r"C:\ProgramData\Orbit\bin\Cache\a.exe"));
    }

    #[test]
    fn programs_of_a_task() {
        let task = |inner: &str| {
            format!("<Task><Actions Context=\"Author\"><Exec>{inner}</Exec></Actions></Task>")
        };
        let find = |inner: &str| started_by_task(&task(inner), &env);
        assert_eq!(
            find(r"<Command>cmd.exe</Command><Arguments>/c C:\Orbit\a.bat x</Arguments>"),
            [r"C:\Orbit\a.bat"]
        );
        assert_eq!(
            find(r#"<Command>&quot;C:\R&amp;D\svc&#46;exe&quot;</Command>"#),
            [r"C:\R&D\svc.exe"]
        );
        assert_eq!(
            find(
                r"<Command>tool.exe</Command><WorkingDirectory>%ProgramData%\Orbit</WorkingDirectory>"
            ),
            [
                r"C:\ProgramData\Orbit\tool.exe",
                r"C:\ProgramData\Orbit",
                r"C:\ProgramData\Orbit\any.exe"
            ]
        );
        assert_eq!(
            find(r"<Command>C:\ProgramData\Orbit\svc</Command>"),
            [r"C:\ProgramData\Orbit\svc"]
        );
        let two = format!(
            "{}{}",
            task(r"<Command>C:\a.exe</Command>"),
            task(r"<Command>C:\b.exe</Command>")
        );
        assert_eq!(started_by_task(&two, &env), [r"C:\a.exe", r"C:\b.exe"]);
        assert!(started_by_task("<Exec><Command>C:\\a.exe", &env).is_empty());
        assert_eq!(
            plain("a &nope; &#x41;&#xD800; & b"),
            "a &nope; A&#xD800; & b"
        );
    }

    #[test]
    fn a_folder_that_a_command_goes_to_first() {
        for text in [
            r"/c cd /d C:\ProgramData\Orbit && run.cmd",
            r"/c cd C:\ProgramData\Orbit&run.cmd",
            r"/c pushd %ProgramData%\Orbit & node server.js",
            r"-Command Set-Location C:\ProgramData\Orbit; .\run.ps1",
            r"-Command cd 'C:\ProgramData\Orbit'; .\run.ps1",
        ] {
            let all = started_by(text, &env);
            let is_it = |p: &String| p == r"C:\ProgramData\Orbit";
            assert!(all.iter().any(is_it), "{text}: {all:?}");
        }
        // One without such a mark is no more than it was.
        let all = started_by(r"C:\Program Files\Orbit\orbit.exe -k", &env);
        assert_eq!(all, [r"C:\Program Files\Orbit\orbit.exe"]);
    }

    #[test]
    fn what_a_task_gives_to_a_class_counts() {
        let xml = r"<ComHandler><ClassId>{0}</ClassId><Data>C:\ProgramData\Orbit\plug.dll</Data></ComHandler>";
        let plug = r"C:\ProgramData\Orbit\plug.dll";
        assert_eq!(texts_of_task(xml), [plug]);
        assert_eq!(started_by_task(xml, &env), [plug]);
    }
}
