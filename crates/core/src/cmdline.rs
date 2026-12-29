//! Finds the file a command line runs, the way Windows would, without guessing.
//!
//! Anything ambiguous returns [`CmdTarget::CantTell`], which never becomes a finding.

use crate::paths::{expand_env, file_name, is_judgeable};
use crate::system::PathState;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CmdTarget {
    /// A full path to the file the command runs.
    Path(String),
    /// `msiexec /x {GUID}`: the product code, upper case with braces.
    MsiProduct(String),
    CantTell,
}

const RUNNABLE: [&str; 6] = [".exe", ".dll", ".bat", ".cmd", ".com", ".lnk"];

fn has_runnable_ext(s: &str) -> bool {
    let l = s.to_lowercase();
    RUNNABLE.iter().any(|e| l.ends_with(e))
}

/// Longer than this no path to a program is. Windows would try every space in it.
const LONGEST_PATH: usize = 1024;
/// No program has as many spaces in its path.
const MOST_SPACES: usize = 100;
/// More than Windows takes as a command.
const LONGEST: usize = 32_767;

/// What Windows adds to a program's name that has no ending, in its order.
const ADDED: [&str; 6] = [".exe", ".com", ".bat", ".cmd", ".lnk", ".pif"];

/// Splits off the program part of a command line. Returns the program and the rest.
/// `None` when it can be one of several, and nothing says which. `bare` when a program can
/// be named without its ending: `C:\Tools\sync run now.bat` starts `sync.exe`.
fn split_program(
    cmd: &str,
    bare: bool,
    exists: &dyn Fn(&str) -> PathState,
) -> Option<(String, String)> {
    let cmd = cmd.trim();
    if cmd.len() > LONGEST {
        return None;
    }
    if let Some(rest) = cmd.strip_prefix('"') {
        let end = rest.find('"')?;
        return Some((rest[..end].to_string(), rest[end + 1..].trim().to_string()));
    }
    let whole = cmd;
    let both = |end: usize| Some((whole[..end].to_string(), whole[end..].trim().to_string()));
    // Windows ends a program's name at a tab too.
    let cmd = &*cmd.replace('\t', " ");
    // Unquoted: like CreateProcess, try "C:\Program", "C:\Program Files\App\app.exe", ...
    // A second path, or something in quotes, is an argument.
    let first = cmd.find(' ').unwrap_or(cmd.len());
    let next = cmd[first..].find([':', '"']).map(|i| i + first);
    let last = match next {
        Some(i) => cmd[..i].rfind(' ').unwrap_or(first),
        None => cmd.len(),
    };
    let spaces = cmd.match_indices(' ').map(|(i, _)| i);
    let ends = spaces.filter(|i| *i < last).chain([last]);
    // `C:\Program Files\Orbit\orbit.exe" -tray`: the first quote is missing, and what Windows
    // makes of it depends on who asks.
    let stray = next.is_some_and(|i| {
        cmd[i..].starts_with('"') && !cmd[..i].ends_with([' ', '=', ':', ',', '\'', '('])
    });
    let mut seen = 0;
    let mut runnable = Vec::new();
    for end in ends.take_while(|e| *e <= LONGEST_PATH) {
        let candidate = &cmd[..end];
        if candidate.ends_with(' ') {
            continue;
        }
        seen += 1;
        if seen > MOST_SPACES {
            return None;
        }
        let runs = has_runnable_ext(candidate);
        if bare && !runs && is_judgeable(candidate) {
            match ending_of(candidate, &ADDED, exists) {
                PathState::Exists => return both(end),
                PathState::Unreadable => return None,
                PathState::Missing => {}
            }
        }
        match exists(candidate) {
            PathState::Exists if runs => return both(end),
            // "C:\Program Files\Orbit" can be a folder here, next to the one that is meant,
            // "C:\Program Files\Orbit Networks\app.exe".
            PathState::Exists => {
                let mut longer = cmd.match_indices(' ').map(|(i, _)| i).chain([cmd.len()]);
                let longer = longer.find(|i| {
                    (end + 1..=last.min(LONGEST_PATH)).contains(i) && has_runnable_ext(&cmd[..*i])
                });
                return match longer {
                    Some(i) => (exists(&cmd[..i]) == PathState::Exists).then(|| both(i))?,
                    None => both(end),
                };
            }
            // Also one whose name says nothing: Windows would start it before it looks further.
            PathState::Unreadable => return None,
            _ if runs => runnable.push(end),
            _ => {}
        }
    }
    // `C:\Orbit.com Tools\orbit -k`: what looks like a program can be the beginning of a
    // folder's name, when that folder is there.
    let in_a_folder = |one: usize| {
        let more = cmd[one..last.max(one)].find('\\');
        more.is_some_and(|i| exists(&cmd[..one + i]) != PathState::Missing)
    };
    match runnable[..] {
        [one, ..] if in_a_folder(one) => None,
        [one] => both(one),
        // `msiexec /x ...`: a name without a folder ends at the first space.
        [] if !cmd[..first].contains(['\\', '/', ':']) => both(first),
        // Without a space in it there is nothing to choose.
        [] if stray => None,
        [] if seen == 1 && last <= LONGEST_PATH => both(last),
        // `C:\Orbit\app.exe /open notes.exe`: a folder can't be meant by what follows.
        [one, ..] if !cmd[one..runnable[runnable.len() - 1]].contains('\\') => both(one),
        _ => None,
    }
}

/// Whether there is a program of this name with one of the endings.
fn ending_of(name: &str, endings: &[&str], exists: &dyn Fn(&str) -> PathState) -> PathState {
    let all = endings.iter().map(|e| exists(&format!("{name}{e}")));
    all.into_iter()
        .find(|s| *s != PathState::Missing)
        .unwrap_or(PathState::Missing)
}

/// The file that Windows starts for a program's name that may lack its ending. `None` when
/// that can't be told.
fn with_ending(
    program: String,
    endings: &[&str],
    exists: &dyn Fn(&str) -> PathState,
) -> Option<String> {
    if has_runnable_ext(&program) || !is_judgeable(&program) {
        return Some(program);
    }
    if exists(&program) != PathState::Missing {
        return Some(program);
    }
    for e in endings {
        let whole = format!("{program}{e}");
        match exists(&whole) {
            PathState::Exists => return Some(whole),
            PathState::Unreadable => return None,
            PathState::Missing => {}
        }
    }
    Some(program)
}

/// The part that `rundll32` calls into: up to the comma, or to the space without one.
fn part_of_rundll(args: &str, exists: &dyn Fn(&str) -> PathState) -> Option<String> {
    let args = args.trim();
    let part = match args.strip_prefix('"') {
        Some(rest) => rest.split('"').next()?.to_string(),
        None => {
            let whole = args.split(',').next()?.trim();
            split_program(whole, false, exists)?.0
        }
    };
    with_ending(part, &[".dll"], exists)
}

/// The program and the arguments of a command line, with variables filled in.
/// The program is taken the way Windows would, but without trying `C:\Program.exe`
/// for `C:\Program Files\...` when the longer path is meant.
pub fn split(
    cmd: &str,
    env: &dyn Fn(&str) -> Option<String>,
    exists: &dyn Fn(&str) -> PathState,
) -> Option<(String, String)> {
    let expanded = expand_env(cmd.trim(), env);
    let (program, args) = split_program(&expanded, false, exists)?;
    let program = program.trim().to_string();
    (!program.is_empty() && !program.contains('%')).then_some((program, args))
}

/// The product that `msiexec` is told to install or uninstall. A code can also be a part of
/// a file's path, which says nothing about a product.
fn product_in(args: &str) -> Option<String> {
    const SWITCHES: [&str; 5] = ["x", "i", "uninstall", "package", "f"];
    let lower = args.to_lowercase();
    lower.match_indices('{').find_map(|(start, _)| {
        // All offsets are into `lower`; `to_lowercase` can change a string's byte length, so
        // reading the code from `args` at these offsets could land mid-character.
        let code = lower.get(start..start + 38).filter(|c| c.ends_with('}'))?;
        let after = lower[start + 38..].chars().next();
        // No switch is longer, and any program can write a text with thousands of these.
        let from = (start.saturating_sub(40)..=start).find(|i| lower.is_char_boundary(*i))?;
        let before = lower[from..start].trim_end_matches(['"', ' ']);
        let switch = before.rsplit([' ', '/', '-']).next()?;
        let marked = before[..before.len() - switch.len()].ends_with(['/', '-']);
        let is_one = marked && (SWITCHES.contains(&switch) || is_repair(switch));
        (is_one && after.is_none_or(|c| c == ' ' || c == '"')).then(|| code.to_uppercase())
    })
}

/// `/fomus`: repair, and what to look at.
fn is_repair(switch: &str) -> bool {
    let how = switch.strip_prefix('f');
    how.is_some_and(|h| h.chars().all(|c| "pocedamusv".contains(c)))
}

/// Resolves the file a command line runs.
///
/// `env` expands `%VAR%`; `exists` answers for unquoted paths with spaces.
pub fn resolve(
    cmd: &str,
    env: &dyn Fn(&str) -> Option<String>,
    exists: &dyn Fn(&str) -> PathState,
) -> CmdTarget {
    let expanded = expand_env(cmd.trim(), env);
    if expanded.is_empty() {
        return CmdTarget::CantTell;
    }
    let Some((program, args)) = split_program(&expanded, true, exists) else {
        return CmdTarget::CantTell;
    };
    // An unknown variable left in the program path can't be judged; placeholders
    // in the arguments (such as "%1" for the file to open) are fine.
    if program.contains('%') {
        return CmdTarget::CantTell;
    }
    // DisplayIcon style "path,0"
    let program = match program.rsplit_once(',') {
        Some((p, idx))
            if idx
                .trim()
                .trim_start_matches('-')
                .chars()
                .all(|c| c.is_ascii_digit())
                && has_runnable_ext(p) =>
        {
            p.to_string()
        }
        _ => program,
    };
    let name = file_name(&program).to_lowercase();
    match name.as_str() {
        "msiexec" | "msiexec.exe" => {
            return product_in(&args)
                .map(CmdTarget::MsiProduct)
                .unwrap_or(CmdTarget::CantTell);
        }
        "rundll32" | "rundll32.exe" => {
            return part_of_rundll(&args, exists)
                .filter(|dll| is_judgeable(dll))
                .map_or(CmdTarget::CantTell, CmdTarget::Path);
        }
        // Command interpreters run something we cannot see for sure.
        "cmd" | "cmd.exe" | "powershell" | "powershell.exe" | "pwsh" | "pwsh.exe"
        | "wscript.exe" | "cscript.exe" | "mshta.exe" | "explorer.exe" => {
            return CmdTarget::CantTell;
        }
        _ => {}
    }
    // A bare name is found through PATH; we do not guess.
    match with_ending(program, &ADDED, exists).filter(|p| is_judgeable(p)) {
        Some(p) => CmdTarget::Path(p),
        None => CmdTarget::CantTell,
    }
}

/// The files that arguments name by a full path. `None` when they can name one that
/// can't be told from here: with a variable, on the network, below no drive, or one that isn't
/// there.
pub fn files_in(args: &str, exists: &dyn Fn(&str) -> bool) -> Option<Vec<String>> {
    if args.contains('%') || args.contains(":/") || args.contains(r"\\") {
        return None;
    }
    let mut found = Vec::new();
    // What is left over once the paths that are there are taken out.
    let mut others = String::new();
    let mut left = args;
    while let Some(at) = left.find(r":\") {
        let (before, rest) = left.split_at_checked(at.checked_sub(1)?)?;
        others.push_str(before);
        let path = {
            let whole = rest.split('"').next()?.trim_end();
            // Without quotes nothing says where the path ends.
            let ends: Vec<usize> = whole.match_indices([' ', ',']).map(|(i, _)| i).collect();
            std::iter::once(whole.len())
                .chain(ends.into_iter().rev())
                .map(|end| &whole[..end])
                .find(|p| !p.is_empty() && exists(p))?
        };
        found.push(path.to_string());
        left = &rest[path.len()..];
    }
    others.push_str(left);
    // `C:orbit.dll` is below the folder that a program is in on that drive.
    let on_drive = |(i, _)| {
        let mut before = others[..i].chars().rev();
        before.next().is_some_and(|c| c.is_ascii_alphabetic())
            && before
                .next()
                .is_none_or(|c| c == '"' || c == '=' || c.is_whitespace())
    };
    // `/Users/Ann/a.dll` is on the drive that the program is on. `/s /q` are options.
    let mut words = others.split(|c: char| c.is_whitespace() || c == '"');
    let is_path = |w: &str| w.contains("//") || w.matches('/').count() > 1;
    let elsewhere = others.contains('\\') || others.contains("../") || words.any(is_path);
    (!elsewhere && !others.match_indices(':').any(on_drive)).then_some(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(n: &str) -> Option<String> {
        match n.to_lowercase().as_str() {
            "programfiles" => Some(r"C:\Program Files".into()),
            "systemroot" => Some(r"C:\Windows".into()),
            _ => None,
        }
    }
    fn none(_: &str) -> PathState {
        PathState::Missing
    }

    /// Windows adds the ending itself, before it takes more of the text as the name.
    #[test]
    fn a_program_named_without_its_ending() {
        for (there, cmd) in [
            (r"C:\Tools\sync.exe", r"C:\Tools\sync run now.bat"),
            (r"C:\Orbit App\svc.exe", r"C:\Orbit App\svc run plugin.dll"),
            (r"C:\Tools\keys.exe", r"C:\Tools\keys all.lnk"),
            (r"C:\Tools\sync.exe", r"C:\Tools\sync -d work\now.cmd"),
            (r"C:\Tools\sync.exe", r"C:\Tools\sync a.exe b.exe"),
            (
                r"C:\Orbit App\tab.exe",
                "C:\\Orbit App\\tab.exe\t/log:C:\\x",
            ),
        ] {
            let exists = |p: &str| match p.eq_ignore_ascii_case(there) {
                true => PathState::Exists,
                false => PathState::Missing,
            };
            let said = resolve(cmd, &env, &exists);
            assert_eq!(said, CmdTarget::Path(there.into()), "{cmd}");
            let closed = |p: &str| match exists(p) {
                PathState::Exists => PathState::Unreadable,
                other => other,
            };
            let said = resolve(cmd, &env, &closed);
            assert!(said == CmdTarget::CantTell || cmd.contains('\t'), "{cmd}");
        }
        // Nothing is started from the top of the drive in place of the longer path.
        let planted = |p: &str| match p {
            r"C:\Program.exe" => PathState::Exists,
            _ => PathState::Missing,
        };
        let said = split(r"C:\Program Files\Orbit\remove.exe /x", &env, &planted);
        assert_eq!(said.unwrap().0, r"C:\Program Files\Orbit\remove.exe");
    }

    #[test]
    fn quoted() {
        assert_eq!(
            resolve(r#""C:\Program Files\App\app.exe" --tray"#, &env, &none),
            CmdTarget::Path(r"C:\Program Files\App\app.exe".into())
        );
    }

    #[test]
    fn programs_and_arguments() {
        let both = |c: &str| split(c, &env, &none).unwrap();
        let own = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(
            both(r#""C:\Apps\Q\unins000.exe" /x "a b""#),
            own(r"C:\Apps\Q\unins000.exe", r#"/x "a b""#)
        );
        assert_eq!(
            both(r"%ProgramFiles%\My App\un.exe -u"),
            own(r"C:\Program Files\My App\un.exe", "-u")
        );
        assert_eq!(both("MsiExec.exe /X{1}"), own("MsiExec.exe", "/X{1}"));
        assert_eq!(split("", &env, &none), None);
        assert_eq!(split(r"%Nope%\x.exe", &env, &none), None);
    }

    #[test]
    fn placeholders_in_arguments() {
        assert_eq!(
            resolve(r#""D:\Apps\View\view.exe" "%1""#, &env, &none),
            CmdTarget::Path(r"D:\Apps\View\view.exe".into())
        );
        assert_eq!(
            resolve(r"%NOPE%\x.exe /a", &env, &none),
            CmdTarget::CantTell
        );
    }

    #[test]
    fn unquoted_with_spaces() {
        assert_eq!(
            resolve(r"C:\Program Files\App\app.exe /background", &env, &none),
            CmdTarget::Path(r"C:\Program Files\App\app.exe".into())
        );
    }

    #[test]
    fn unquoted_next_to_a_folder_with_a_shorter_name() {
        let on = |files: &'static [&str]| {
            move |p: &str| match files.contains(&p) {
                true => PathState::Exists,
                false => PathState::Missing,
            }
        };
        const ORBIT: &str = r"C:\Program Files\Orbit";
        const APP: &str = r"C:\Program Files\Orbit Networks\app.exe";
        let line = format!("{APP} /background");
        assert_eq!(
            resolve(&line, &env, &on(&[ORBIT, APP])),
            CmdTarget::Path(APP.into())
        );
        // The program is gone and the shorter path is there: it can be either.
        assert_eq!(resolve(&line, &env, &on(&[ORBIT])), CmdTarget::CantTell);
        // A second path is an argument.
        assert_eq!(
            resolve(
                r"C:\Tools\a.scr C:\Tools\b.exe",
                &env,
                &on(&[r"C:\Tools\a.scr"])
            ),
            CmdTarget::Path(r"C:\Tools\a.scr".into())
        );
    }

    #[test]
    fn folders_that_are_named_like_a_program() {
        let on = |files: &'static [&str]| {
            move |p: &str| match files.contains(&p) {
                true => PathState::Exists,
                false => PathState::Missing,
            }
        };
        const APP: &str = r"C:\Program Files\Orbit.com Tools\orbit.exe";
        let line = format!("{APP} /background");
        assert_eq!(
            resolve(&line, &env, &on(&[APP])),
            CmdTarget::Path(APP.into())
        );
        // Both are gone, or it can't be seen: nothing says which one was meant.
        assert_eq!(resolve(&line, &env, &none), CmdTarget::CantTell);
        let closed = |_: &str| PathState::Unreadable;
        assert_eq!(resolve(&line, &env, &closed), CmdTarget::CantTell);
        // So with a program that is named without its ending.
        let folder = on(&[r"C:\Program Files\Orbit.com Tools"]);
        let short = r"C:\Program Files\Orbit.com Tools\orbit --tray";
        assert_eq!(resolve(short, &env, &folder), CmdTarget::CantTell);
        // What follows is only an argument.
        assert_eq!(
            resolve(r"C:\Orbit\orbit.exe /open more\notes", &env, &none),
            CmdTarget::Path(r"C:\Orbit\orbit.exe".into())
        );
        assert_eq!(
            resolve(r"C:\Orbit\orbit.exe /open notes.exe", &env, &none),
            CmdTarget::Path(r"C:\Orbit\orbit.exe".into())
        );
    }

    #[test]
    fn programs_without_an_ending() {
        const APP: &str = r"C:\Orbit\orbit 2.0.exe";
        const PART: &str = r"C:\Orbit\part.dll";
        let there = |p: &str| match [APP, PART].contains(&p) {
            true => PathState::Exists,
            false => PathState::Missing,
        };
        let is = |cmd: &str, want: &str| {
            let got = resolve(cmd, &env, &there);
            assert_eq!(got, CmdTarget::Path(want.into()), "{cmd}");
        };
        is(r#""C:\Orbit\orbit 2.0" /start"#, APP);
        is(r#""C:\Orbit\other" /start"#, r"C:\Orbit\other");
        is(r"rundll32 C:\Orbit\part,Start", PART);
        is(r"rundll32 C:\Orbit\part.dll Start", PART);
        is(r#"rundll32 "C:\Orbit\part.dll" Start"#, PART);
        is(r"rundll32 C:\Orbit\gone.dll,Start", r"C:\Orbit\gone.dll");
        let closed = |p: &str| match p.ends_with(".exe") {
            true => PathState::Unreadable,
            false => PathState::Missing,
        };
        assert_eq!(
            resolve(r#""C:\Orbit\orbit""#, &env, &closed),
            CmdTarget::CantTell
        );
    }

    #[test]
    fn a_very_long_command_is_told_quickly() {
        let asked = std::cell::Cell::new(0);
        let count = |_: &str| {
            asked.set(asked.get() + 1);
            PathState::Missing
        };
        let spaces = format!(r"C:\{}", "a ".repeat(16_000));
        assert_eq!(resolve(&spaces, &env, &count), CmdTarget::CantTell);
        assert!(asked.get() < 1_000);
        let long = format!(r#""C:\Orbit\orbit.exe" {}"#, "a".repeat(40_000));
        assert_eq!(resolve(&long, &env, &none), CmdTarget::CantTell);
    }

    #[test]
    fn env_vars() {
        assert_eq!(
            resolve(r"%ProgramFiles%\X\x.exe", &env, &none),
            CmdTarget::Path(r"C:\Program Files\X\x.exe".into())
        );
        assert_eq!(
            resolve(r"%Unknown%\x.exe", &env, &none),
            CmdTarget::CantTell
        );
    }

    #[test]
    fn msiexec() {
        assert_eq!(
            resolve(
                "MsiExec.exe /X{a31f09c2-1111-2222-3333-444455556666}",
                &env,
                &none
            ),
            CmdTarget::MsiProduct("{A31F09C2-1111-2222-3333-444455556666}".into())
        );
        assert_eq!(resolve("msiexec.exe /x", &env, &none), CmdTarget::CantTell);
        // `İ` grows from two bytes to three when lowercased; a character like it before the
        // code must not shift the bytes the code is read from.
        assert_eq!(
            resolve(
                "msiexec PROP=\u{130} /x {a31f09c2-1111-2222-3333-444455556666}",
                &env,
                &none
            ),
            CmdTarget::MsiProduct("{A31F09C2-1111-2222-3333-444455556666}".into())
        );
        for stray in [
            r#"C:\Program Files\Orbit\orbit.exe" -tray"#,
            r#"C:\Program Files\"Orbit"\orbit.exe"#,
        ] {
            assert_eq!(resolve(stray, &env, &none), CmdTarget::CantTell, "{stray}");
        }
        const CODE: &str = "{A31F09C2-1111-2222-3333-444455556666}";
        for args in [
            "/quiet /norestart /x \"{}\"",
            "/i{}",
            "-uninstall {} /qn",
            "/fomus {} REINSTALL=ALL",
        ] {
            let line = format!("msiexec {}", args.replace("{}", CODE));
            let want = CmdTarget::MsiProduct(CODE.into());
            assert_eq!(resolve(&line, &env, &none), want, "{line}");
        }
        // The folder that a setup unpacked itself to, a property, or half a code.
        for args in [
            r#"/x "C:\Installations\{}\orbit.msi""#,
            "/i orbit.msi PRODUCT={}",
            "/x{}{}",
            "/x {A31F09C2}",
        ] {
            let line = format!("msiexec {}", args.replace("{}", CODE));
            assert_eq!(resolve(&line, &env, &none), CmdTarget::CantTell, "{line}");
        }
    }

    #[test]
    fn rundll32() {
        assert_eq!(
            resolve(r#"rundll32.exe "C:\Tools\x.dll",Entry"#, &env, &none),
            CmdTarget::Path(r"C:\Tools\x.dll".into())
        );
    }

    #[test]
    fn display_icon_index() {
        assert_eq!(
            resolve(r"C:\App\app.exe,0", &env, &none),
            CmdTarget::Path(r"C:\App\app.exe".into())
        );
    }

    #[test]
    fn cant_tell() {
        assert_eq!(resolve("app.exe --x", &env, &none), CmdTarget::CantTell);
        assert_eq!(
            resolve(r"cmd.exe /c C:\x.bat", &env, &none),
            CmdTarget::CantTell
        );
        assert_eq!(
            resolve(r"\\server\share\x.exe", &env, &none),
            CmdTarget::CantTell
        );
        assert_eq!(resolve("", &env, &none), CmdTarget::CantTell);
    }

    #[test]
    fn files_that_arguments_name() {
        let there = |p: &str| p == r"C:\Orbit\un inst.dll" || p == r"C:\Orbit\log.txt";
        let find = |args: &str| files_in(args, &there);
        assert_eq!(
            find("/x {ABC} /norestart /l:en -log:all a.dll,Run"),
            Some(vec![])
        );
        let dll = r"C:\Orbit\un inst.dll".to_string();
        assert_eq!(
            find(r"C:\Orbit\un inst.dll,Remove 1"),
            Some(vec![dll.clone()])
        );
        let both = r#""C:\Orbit\un inst.dll" -l "C:\Orbit\log.txt""#;
        assert_eq!(find(both), Some(vec![dll, r"C:\Orbit\log.txt".into()]));
        for unsure in [
            r"C:\Gone\a.dll",
            "%TEMP%",
            r"\\pc\x",
            "C:/Orbit/log.txt",
            r":\",
            r"\Users\Ann\a.dll",
            r"..\..\Users\Ann\a.dll",
            "-p ../a.dll",
            r#"-l "C:\Orbit\log.txt" D:a.dll"#,
            r"/f=\Users\Ann\a.dll",
            "/Users/Ann/a.dll",
            "-p=/Users/Ann/a.dll",
            "/s /Users/Ann/a.reg",
            "//pc/share/a.dll",
        ] {
            assert_eq!(find(unsure), None, "{unsure}");
        }
        assert_eq!(find("/s /q /log"), Some(Vec::new()));
    }

    #[test]
    fn a_text_full_of_codes_is_read_quickly() {
        let env = |n: &str| (n == "BIG").then(|| "x".repeat(30_000));
        let there = |_: &str| PathState::Exists;
        let since = std::time::Instant::now();
        let many = format!("msiexec {}", "{}".repeat(16_000));
        assert_eq!(resolve(&many, &env, &there), CmdTarget::CantTell);
        // Any program can set a variable of the person's.
        let many = format!("msiexec {}", "%BIG%".repeat(6_000));
        assert_eq!(resolve(&many, &env, &there), CmdTarget::CantTell);
        assert!(since.elapsed().as_secs() < 2, "{:?}", since.elapsed());
        assert!(crate::paths::expand_env(&many, &env).len() < 1_000_000);
    }
}
