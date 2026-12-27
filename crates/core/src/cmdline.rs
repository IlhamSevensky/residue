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

/// Splits off the program part of a command line. Returns the program and the rest.
fn split_program(cmd: &str, exists: &dyn Fn(&str) -> PathState) -> Option<(String, String)> {
    let cmd = cmd.trim();
    if let Some(rest) = cmd.strip_prefix('"') {
        let end = rest.find('"')?;
        return Some((rest[..end].to_string(), rest[end + 1..].trim().to_string()));
    }
    // Unquoted: like CreateProcess, try "C:\Program", "C:\Program Files\App\app.exe", ...
    // Take the first candidate that ends with a runnable extension or exists.
    let parts: Vec<&str> = cmd.split(' ').collect();
    let there = |p: &str| exists(p) == PathState::Exists;
    let upto = |k: usize| {
        let rest = parts[k..].join(" ").trim().to_string();
        (parts[..k].join(" "), rest)
    };
    for k in 1..=parts.len() {
        let (candidate, rest) = upto(k);
        if has_runnable_ext(&candidate) {
            return Some((candidate, rest));
        }
        if !there(&candidate) {
            continue;
        }
        // "C:\Program Files\Orbit" can be a folder here, next to the one that is meant,
        // "C:\Program Files\Orbit Networks\app.exe".
        let same_path = |j: &usize| !parts[k..*j].iter().any(|p| p.contains([':', '"']));
        let mut longer = (k + 1..=parts.len()).take_while(same_path);
        return match longer.find(|j| has_runnable_ext(&upto(*j).0)) {
            Some(j) => Some(upto(j)).filter(|(p, _)| there(p)),
            None => Some((candidate, rest)),
        };
    }
    if parts.len() == 1 {
        return Some((cmd.to_string(), String::new()));
    }
    None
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
    let (program, args) = split_program(&expanded, exists)?;
    let program = program.trim().to_string();
    (!program.is_empty() && !program.contains('%')).then_some((program, args))
}

fn guid_in(s: &str) -> Option<String> {
    let start = s.find('{')?;
    let end = s[start..].find('}')? + start;
    let g = &s[start..=end];
    (g.len() == 38).then(|| g.to_uppercase())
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
    let Some((program, args)) = split_program(&expanded, exists) else {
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
            return guid_in(&args)
                .map(CmdTarget::MsiProduct)
                .unwrap_or(CmdTarget::CantTell);
        }
        "rundll32" | "rundll32.exe" => {
            let dll = args.trim().trim_start_matches('"');
            let dll = dll.split([',', '"']).next().unwrap_or("").trim();
            return if is_judgeable(dll) {
                CmdTarget::Path(dll.to_string())
            } else {
                CmdTarget::CantTell
            };
        }
        // Command interpreters run something we cannot see for sure.
        "cmd" | "cmd.exe" | "powershell" | "powershell.exe" | "pwsh" | "pwsh.exe"
        | "wscript.exe" | "cscript.exe" | "mshta.exe" | "explorer.exe" => {
            return CmdTarget::CantTell;
        }
        _ => {}
    }
    if is_judgeable(&program) {
        CmdTarget::Path(program)
    } else {
        // A bare name is found through PATH; we do not guess.
        CmdTarget::CantTell
    }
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
}
