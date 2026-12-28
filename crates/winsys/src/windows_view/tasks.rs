//! Scheduled tasks through the Task Scheduler service. Without administrator
//! rights only the tasks this user may read are returned; folders that can't
//! be read are listed in the coverage.

use residue_core::system::*;
use windows::core::{Interface, BSTR, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL};
use windows::Win32::Security::Authorization::ConvertStringSidToSidW;
use windows::Win32::Security::{
    EqualSid, GetTokenInformation, LookupAccountNameW, SidTypeUser, TokenUser, PSID, SID_NAME_USE,
    TOKEN_QUERY, TOKEN_USER,
};
use windows::Win32::System::TaskScheduler::{
    IExecAction, ITaskFolder, ITaskService, TaskScheduler, TASK_ACTION_EXEC, TASK_ACTION_TYPE,
    TASK_ENUM_HIDDEN,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::System::Variant::VARIANT;

use super::com::Com;

const MAX_DEPTH: usize = 12;

pub fn read() -> Result<Read<TaskEntry>, SourceError> {
    let _com = Com::init();
    let failed =
        |e: windows::core::Error| SourceError::new(format!("Task Scheduler: {}", e.message()));
    // SAFETY: COM is on for this thread, and every argument outlives its call.
    let root = unsafe {
        let svc: ITaskService =
            crate::own_rights(|| super::inbox::create(&TaskScheduler)).map_err(failed)?;
        let none = VARIANT::default();
        svc.Connect(&none, &none, &none, &none).map_err(failed)?;
        svc.GetFolder(&BSTR::from("\\")).map_err(failed)?
    };
    let mut out = Read::default();
    folder(&root, 0, &mut out);
    Ok(out)
}

fn folder(f: &ITaskFolder, depth: usize, out: &mut Read<TaskEntry>) {
    // SAFETY: calls on a live COM object; lists count from 1.
    let (name, tasks, folders) = unsafe {
        let name = f.Path().map(|b| String::from_utf16_lossy(&b));
        let tasks = f.GetTasks(TASK_ENUM_HIDDEN.0).map(|all| {
            let n = all.Count().unwrap_or(0);
            let one = |i| (i, all.get_Item(&VARIANT::from(i)));
            (1..=n).map(one).collect::<Vec<_>>()
        });
        let folders = f.GetFolders(0).map(|all| {
            let n = all.Count().unwrap_or(0);
            let one = |i| all.get_Item(&VARIANT::from(i));
            (1..=n).map(one).collect::<Vec<_>>()
        });
        (name.unwrap_or_default(), tasks, folders)
    };
    match tasks {
        Ok(tasks) => {
            for (i, t) in tasks {
                match t.and_then(|t| entry(&t)) {
                    Ok(e) => out.items.push(e),
                    Err(e) => out.errors.push(format!("{name} task {i}: {}", e.message())),
                }
            }
        }
        Err(e) => out.errors.push(format!("{name}: {}", e.message())),
    }
    match folders {
        Ok(all) if depth >= MAX_DEPTH && !all.is_empty() => {
            out.errors
                .push(format!("{name}: too many folders in each other"));
        }
        Ok(all) => {
            for sub in all {
                match sub {
                    Ok(sub) => folder(&sub, depth + 1, out),
                    Err(e) => out
                        .errors
                        .push(format!("{name} subfolder: {}", e.message())),
                }
            }
        }
        Err(e) => out
            .errors
            .push(format!("{name} subfolders: {}", e.message())),
    }
}

fn entry(
    t: &windows::Win32::System::TaskScheduler::IRegisteredTask,
) -> windows::core::Result<TaskEntry> {
    // SAFETY: calls on live COM objects; the out pointers are live locals.
    unsafe {
        let path = String::from_utf16_lossy(&t.Path()?);
        let plan = t.Definition()?;
        let mut who = BSTR::new();
        let named = plan.Principal().and_then(|p| p.UserId(&mut who));
        let (mine, theirs) = match named {
            Ok(()) => whose(&who),
            Err(_) => (false, false),
        };
        let actions = plan.Actions()?;
        let mut count = 0i32;
        actions.Count(&mut count)?;
        let mut programs = Vec::new();
        let mut other_actions = 0;
        // Action collections are 1-based.
        for i in 1..=count {
            let a = actions.get_Item(i)?;
            let mut kind = TASK_ACTION_TYPE::default();
            a.Type(&mut kind)?;
            if kind == TASK_ACTION_EXEC {
                let exec: IExecAction = a.cast()?;
                let mut p = BSTR::new();
                exec.Path(&mut p)?;
                let mut given = BSTR::new();
                exec.Arguments(&mut given)?;
                let program = crate::short::with_long_names(String::from_utf16_lossy(&p));
                if can_go_on(&program, &String::from_utf16_lossy(&given)) {
                    other_actions += 1;
                }
                programs.push(program);
            } else {
                other_actions += 1;
            }
        }
        Ok(TaskEntry {
            path,
            programs,
            mine,
            theirs,
            other_actions,
        })
    }
}

/// `C:\Orbit\a.exe -tray` in the place for the program alone. Nobody can tell from here whether
/// it starts, and the program is there.
fn holds_options(program: &str) -> bool {
    let whole = residue_core::paths::expand_env(
        program.trim_matches('"'),
        &crate::places::variable_for_all,
    );
    let is_file = |p: &str| std::path::Path::new(p.trim_matches('"')).is_file();
    let mut spaces = whole.match_indices(' ').take(50);
    !is_file(&whole) && spaces.any(|(i, _)| is_file(&whole[..i]))
}

/// Whether what a program is given can be the rest of its name: Windows takes both as one
/// command, so `C:\Orbit` with `App\a.exe` can start a program in `C:\Orbit App`, and
/// `C:\Orbit2.5` one in `C:\Orbit2.5 App`.
fn can_go_on(program: &str, given: &str) -> bool {
    let (program, given) = (program.trim_end(), given.trim());
    if holds_options(program) {
        return true;
    }
    if program.ends_with('"') || given.is_empty() {
        return false;
    }
    let ends = given.char_indices().filter(|(_, c)| c.is_whitespace());
    let ends = ends.map(|(i, _)| i).chain([given.len()]).take(50);
    let there = |end: usize| {
        let whole = residue_core::paths::expand_env(
            &format!("{program} {}", &given[..end]),
            &crate::places::variable_for_all,
        );
        [whole.clone(), whole + ".exe"]
            .iter()
            .any(|p| std::path::Path::new(p).is_file())
    };
    !residue_core::started::has_known_ending(program) || ends.into_iter().any(there)
}

/// Whether a task's account, by name or as Windows' identifier, is the one of this program,
/// and whether it is another person's.
fn whose(who: &BSTR) -> (bool, bool) {
    if who.is_empty() {
        return (false, false);
    }
    let (mut own, mut other) = ([0u64; 16], [0u64; 16]);
    let (mut token, mut need) = (HANDLE::default(), 0);
    let mut domain = [0u16; 256];
    let (mut size, mut length) = (size_of_val(&other) as u32, domain.len() as u32);
    let mut kind = SID_NAME_USE::default();
    let mut read = PSID::default();
    // SAFETY: live buffers with their sizes and zero-terminated names; the token is closed
    // once, and a SID that Windows allocated is freed once.
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return (false, false);
        }
        let at = Some(own.as_mut_ptr().cast());
        let room = size_of_val(&own) as u32;
        let known = GetTokenInformation(token, TokenUser, at, room, &mut need);
        let _ = CloseHandle(token);
        if known.is_err() {
            return (false, false);
        }
        let me = (*own.as_ptr().cast::<TOKEN_USER>()).User.Sid;
        let name = PCWSTR(who.as_ptr());
        if ConvertStringSidToSidW(name, &mut read).is_ok() {
            let same = EqualSid(read, me).is_ok();
            LocalFree(Some(HLOCAL(read.0)));
            let person = residue_core::trace::is_person(&String::from_utf16_lossy(who));
            return (same, person && !same);
        }
        let sid = PSID(other.as_mut_ptr().cast());
        let domain = Some(PWSTR(domain.as_mut_ptr()));
        let system = PCWSTR::null();
        let found = LookupAccountNameW(
            system,
            name,
            Some(sid),
            &mut size,
            domain,
            &mut length,
            &mut kind,
        )
        .is_ok();
        let same = found && EqualSid(sid, me).is_ok();
        (same, found && !same && kind == SidTypeUser)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_program_is_given_can_be_the_rest_of_its_name() {
        assert!(can_go_on(r"C:\Orbit", r"App\a.exe"));
        assert!(can_go_on(r"C:\Orbit2.5", r"App\a.exe"));
        let room = std::env::temp_dir().join(format!("orbit.com {}", std::process::id()));
        std::fs::create_dir_all(&room).unwrap();
        std::fs::write(room.join("a.exe"), b"x").unwrap();
        let text = room.join("a.exe").to_string_lossy().into_owned();
        let (program, given) = text.rsplit_once(' ').unwrap();
        assert!(can_go_on(program, &format!("{given} -k")));
        std::fs::remove_dir_all(&room).unwrap();
        for (program, given) in [
            (r"C:\Orbit\a.exe", "-k"),
            (r"C:\Orbit", ""),
            (r#""C:\Orbit""#, "-k"),
        ] {
            assert!(!can_go_on(program, given), "{program}");
        }
    }
}
