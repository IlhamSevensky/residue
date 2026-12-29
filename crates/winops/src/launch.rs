//! Starts an app's own uninstaller and waits until it is really done.
//!
//! Many uninstallers copy themselves elsewhere, start the copy and end, so the
//! first process says little. Two things are followed: a job, which Windows
//! keeps for everything the uninstaller starts, and the family tree of processes,
//! for uninstallers that run as administrator and can't join the job.
//!
//! Residue never ends an uninstaller: one that stops halfway leaves a broken app.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use residue_core::cmdline;
use residue_core::paths::{file_name, is_within};
use residue_core::system::PathState;
use residue_quarantine::OpError;
use windows::core::{HSTRING, PCWSTR, PWSTR};
use windows::Management::Deployment::PackageManager;
use windows::Win32::Foundation::*;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::JobObjects::*;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::{
    ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWNORMAL};

use crate::account::folder;
use crate::rights::Start;
use crate::{code, from_win, wide, Handle};

const TICK: Duration = Duration::from_millis(250);
/// How long a program that is not part of the uninstaller, such as a browser it
/// opened for a survey, is still waited for once everything else has ended.
const STRANGERS: Duration = Duration::from_secs(10);

/// How the wait ended. Whether the app is gone is for the installed apps to say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    /// Everything it started has ended. The code is the first process's.
    Finished { code: Option<u32> },
    /// The user said no to Windows' administrator question.
    NotAllowed,
    /// The user stopped waiting; it runs on.
    LeftRunning,
}

/// What the caller knows and wants while it waits.
pub struct Follow<'a> {
    /// The app's own folder, to tell its programs from strangers.
    pub app_dir: Option<&'a str>,
    /// Whether the user stopped waiting.
    pub stop: &'a dyn Fn() -> bool,
    /// Whether to start it with the desktop's rights even when Residue has more: for
    /// apps that one person installed for themselves.
    pub normal: bool,
}

/// Runs the command an app registered. The program is looked up first, so that a
/// path with spaces and no quotes can't start something else, such as
/// `C:\Program.exe`.
pub fn command(line: &str, follow: &Follow) -> Result<Ended, OpError> {
    let (program, args) = parts(line)?;
    let ours = !follow.normal && may_have_ours(&program, &args);
    // Many copy themselves there and go on from the copy.
    // Without one Windows asks for an administrator, as it does for other programs: any account
    // can take the name of Residue's folder in ProgramData before Residue has made it.
    let room = ours.then(Room::new).and_then(Result::ok);
    let started = start(&program, &args, room.as_ref())?;
    match started {
        Started::Here(first) => {
            let ended = wait(first, follow, room.as_ref());
            if ended == Ended::LeftRunning {
                // It still needs its files. A later one deletes them.
                std::mem::forget(room);
            }
            Ok(ended)
        }
        // Windows doesn't say which program does it, so nobody can wait for it.
        Started::Elsewhere => Ok(Ended::LeftRunning),
        Started::NotAllowed => Ok(Ended::NotAllowed),
    }
}

/// Whether an uninstaller that wants an administrator may have Residue's own rights, without
/// another question from Windows.
fn may_have_ours(program: &str, args: &str) -> bool {
    // Windows Installer looks for a product among the person's own ones first, and any
    // program can put one there under the same code. It asks by itself when a product for
    // everyone goes.
    let is_msi = file_name(program).eq_ignore_ascii_case("msiexec.exe");
    // Its line in Installed apps is an administrator's, but the program may lie where
    // anyone can put another one.
    !is_msi
        && !runs_others(program, args)
        && is_only_for_admins(program, args)
        && wants_admin(program)
}

/// Whether the program itself says that it is made for an administrator. The person's own
/// settings can say so of any program, and Windows guesses it from names.
fn wants_admin(program: &str) -> bool {
    const MANIFEST: PCWSTR = PCWSTR(24 as _);
    let name = wide(program);
    let how = LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE;
    let mut found = Vec::new();
    // SAFETY: the file is only read, not run; what is in it lives until it is let go of, and
    // is copied before.
    unsafe {
        let Ok(file) = LoadLibraryExW(PCWSTR(name.as_ptr()), None, how) else {
            return false;
        };
        let first = FindResourceW(Some(file), PCWSTR(1 as _), MANIFEST);
        if !first.is_invalid() {
            let size = SizeofResource(Some(file), first) as usize;
            if let Ok(there) = LoadResource(Some(file), first) {
                let at = LockResource(there).cast::<u8>();
                if !at.is_null() && size < 1 << 20 {
                    found = std::slice::from_raw_parts(at, size).to_vec();
                }
            }
        }
        let _ = FreeLibrary(file);
    }
    level_wants_admin(&String::from_utf8_lossy(&found))
}

/// Reads `<requestedExecutionLevel level="requireAdministrator" .../>`.
fn level_wants_admin(manifest: &str) -> bool {
    let mut rest = manifest;
    while let Some((before, after)) = rest.split_once("<!--") {
        // One that is written out of use says nothing.
        if before.contains("requestedExecutionLevel") {
            break;
        }
        rest = after.split_once("-->").map_or("", |(_, r)| r);
    }
    let Some((_, after)) = rest.split_once("requestedExecutionLevel") else {
        return false;
    };
    let tag = after.split('>').next().unwrap_or_default();
    ["requireAdministrator", "highestAvailable"]
        .iter()
        .any(|l| tag.contains(&format!("\"{l}\"")) || tag.contains(&format!("'{l}'")))
}

/// Whether the program is there to run what others wrote: a script, one of Windows' own
/// tools, or a language. Those also read what the person's programs can write, such as the
/// command prompt's `AutoRun` and the profile of PowerShell. Windows starts them with the
/// usual rights too.
fn runs_others(program: &str, args: &str) -> bool {
    const LANGUAGES: [&str; 22] = [
        "cmd",
        "powershell",
        "pwsh",
        "wscript",
        "cscript",
        "mshta",
        "python",
        "pythonw",
        "py",
        "java",
        "javaw",
        "node",
        "perl",
        "ruby",
        "dotnet",
        "php",
        "lua",
        "luajit",
        "tclsh",
        "wish",
        "deno",
        "bun",
    ];
    const SCRIPTS: [&str; 16] = [
        ".bat", ".cmd", ".ps1", ".vbs", ".vbe", ".js", ".jse", ".wsf", ".hta", ".py", ".pyw",
        ".jar", ".pl", ".rb", ".lnk", ".ahk",
    ];
    let lower = program.to_lowercase();
    let windows = folder("SystemRoot").unwrap_or_default();
    let Some(name) = file_name(&lower).strip_suffix(".exe") else {
        return true;
    };
    let given = args.to_lowercase();
    let script = |e: &&str| {
        given.match_indices(*e).any(|(at, _)| {
            let next = given[at + e.len()..].chars().next();
            next.is_none_or(|c| !c.is_alphanumeric())
        })
    };
    // `python3.12`
    let plain = name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    LANGUAGES.contains(&plain)
        || SCRIPTS.iter().any(script)
        || ["System32", "SysWOW64"]
            .iter()
            .any(|d| is_within(program, &format!(r"{windows}\{d}")))
}

/// Uninstalls a Windows Installer product, with its own windows. It may ask for
/// a restart but not do one.
pub fn msi(product: &str, follow: &Follow) -> Result<Ended, OpError> {
    let plain = product.len() == 38
        && product
            .chars()
            .all(|c| c.is_ascii_hexdigit() || matches!(c, '{' | '}' | '-'));
    if !plain {
        return Err(OpError::Refused("Not a Windows Installer product.".into()));
    }
    command(&format!("msiexec.exe /x {product} /norestart"), follow)
}

/// Opens a launcher's own page. It asks the user and does the rest; its process
/// stays open afterwards, so there is nothing to wait for here.
pub fn open(address: &str) -> Result<(), OpError> {
    let known = ["steam://uninstall/", "com.epicgames.launcher://"];
    let safe = address
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || ":/.-_?=&%".contains(c));
    if !safe || !known.iter().any(|k| address.starts_with(k)) {
        return Err(OpError::Refused("Not a launcher's address.".into()));
    }
    crate::rights::open(address)
}

/// Starts a launcher's registered command without waiting for the launcher.
pub fn start_only(line: &str) -> Result<bool, OpError> {
    let (program, args) = parts(line)?;
    Ok(!matches!(
        start(&program, &args, None)?,
        Started::NotAllowed
    ))
}

/// Removes a Store app for the current user. Windows closes it when it runs and
/// deletes its data.
pub fn package(full_name: &str) -> Result<(), OpError> {
    let gone = || -> windows::core::Result<Option<String>> {
        let r = PackageManager::new()?
            .RemovePackageAsync(&HSTRING::from(full_name))?
            .join()?;
        Ok(r.ExtendedErrorCode()?.is_err().then(|| {
            r.ErrorText()
                .map(|t| t.to_string_lossy())
                .unwrap_or_default()
        }))
    };
    match gone() {
        Ok(None) => Ok(()),
        Ok(Some(why)) => Err(OpError::Io(format!("Windows reported: {}", why.trim()))),
        Err(e) => Err(from_win(e)),
    }
}

/// The program's full path and its arguments.
fn parts(line: &str) -> Result<(String, String), OpError> {
    let exists = |p: &str| {
        if Path::new(p).is_file() {
            PathState::Exists
        } else {
            PathState::Missing
        }
    };
    // Windows' own answer first: the person's programs can change the variables.
    let env = |n: &str| folder(n).or_else(|| std::env::var(n).ok());
    let (program, args) = cmdline::split(line, &env, &exists)
        .ok_or_else(|| OpError::Refused("Its uninstall command can't be read.".into()))?;
    if residue_core::paths::is_judgeable(&program) {
        return if Path::new(&program).is_file() {
            Ok((program, args))
        } else {
            Err(OpError::Refused("Its uninstaller no longer exists.".into()))
        };
    }
    // A bare name such as MsiExec.exe: only Windows' own programs. Windows itself
    // would also look next to Residue, where anyone could have put a file.
    let bare = !program.contains(['\\', '/', ':']);
    let windows = folder("SystemRoot").unwrap_or_default();
    let name = if program.to_lowercase().ends_with(".exe") {
        program.clone()
    } else {
        format!("{program}.exe")
    };
    ["System32", "", r"System32\WindowsPowerShell\v1.0"]
        .iter()
        .map(|d| Path::new(&windows).join(d).join(&name))
        .find(|p| bare && p.is_file())
        .map(|p| (p.to_string_lossy().into_owned(), args))
        .ok_or_else(|| OpError::Refused(format!("Can't find {program}.")))
}

/// What became of a program that was to start.
enum Started {
    Here(First),
    /// Windows handed it to a program that already runs.
    Elsewhere,
    /// The user said no to Windows' administrator question.
    NotAllowed,
}

struct First {
    process: Handle,
    pid: u32,
    job: Option<Handle>,
}

/// Whether only an administrator can change this program and the files that its arguments
/// name. When in doubt it is no: Windows then asks, and shows which file it is.
fn is_only_for_admins(program: &str, args: &str) -> bool {
    let sure = |p: &str| crate::own::only_admins_change(Path::new(p));
    let there = |p: &str| Path::new(p).exists();
    cmdline::files_in(args, &there).is_some_and(|all| all.iter().all(|p| sure(p))) && sure(program)
}

/// A folder for temporary files that only administrators can change, for one uninstaller. In
/// the person's own any program could change what it puts there and runs.
struct Room(PathBuf);

impl Room {
    fn new() -> Result<Self, OpError> {
        let up = crate::machine::uninstallers()?;
        // What an earlier one was still using.
        const DAY: Duration = Duration::from_secs(24 * 3600);
        for old in std::fs::read_dir(&up).into_iter().flatten().flatten() {
            let made = old.metadata().and_then(|m| m.modified()).ok();
            let age = made.and_then(|t| t.elapsed().ok());
            if age.is_some_and(|a| a > DAY) {
                let _ = crate::fsops::delete_tree(&old.path());
            }
        }
        let dir = up.join(format!("{:x}", residue_core::time::nanos()));
        crate::machine::make_private(&dir, crate::machine::ADMINS)?;
        Ok(Room(dir))
    }

    fn variables(&self) -> Vec<u16> {
        let dir = self.0.to_string_lossy();
        crate::environment::own_with(&[("TEMP", &dir), ("TMP", &dir)])
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        // What is still in use goes the next time.
        let _ = crate::fsops::delete_tree(&self.0);
    }
}

/// Starts it with the desktop's rights, as Settings would. One that says that it wants an
/// administrator gets Residue's rights when it may have them, with a `room` of its own, and
/// otherwise Windows asks.
fn start(program: &str, args: &str, room: Option<&Room>) -> Result<Started, OpError> {
    let line = format!("\"{program}\" {args}");
    match crate::rights::suspended(program, line.trim_end(), &[], false)? {
        Start::Waits(info) => return Ok(Started::Here(follow_in_job(&info))),
        Start::WantsAdmin if room.is_none() => {
            return match crate::rights::open_setup(Path::new(program), Some(args)) {
                Ok(p) if p.pid == 0 => Ok(Started::Elsewhere),
                Ok(p) => First::of(p).map(Started::Here),
                Err(OpError::Refused(_)) => Ok(Started::NotAllowed),
                Err(e) => Err(e),
            };
        }
        Start::WantsAdmin | Start::AsWeAre => {}
    }
    let exe = wide(program);
    let mut line = wide(format!("\"{program}\" {args}").trim_end());
    // Not the app's folder: a program's current folder can't be deleted.
    let cwd = wide(folder("SystemRoot").unwrap_or_else(|| r"C:\".into()));
    let setup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    let mut info = PROCESS_INFORMATION::default();
    let variables = room.map(Room::variables);
    // SAFETY: every string is zero-terminated and outlives the call, `line` is writable, and
    // the variables are the kind of block that the flag promises. The process is put in the job before it runs.
    unsafe {
        let made = CreateProcessW(
            PCWSTR(exe.as_ptr()),
            Some(PWSTR(line.as_mut_ptr())),
            None,
            None,
            false,
            CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT,
            variables.as_ref().map(|v| v.as_ptr().cast()),
            PCWSTR(cwd.as_ptr()),
            &setup,
            &mut info,
        );
        match made {
            Ok(()) => {}
            Err(e) if code(&e) == ERROR_ELEVATION_REQUIRED.0 => {
                return shell("runas", program, args).map(|p| match p {
                    Some(process) => Started::Here(First {
                        pid: GetProcessId(process.0),
                        process,
                        job: None,
                    }),
                    None => Started::NotAllowed,
                });
            }
            Err(e) => return Err(from_win(e)),
        }
    }
    Ok(Started::Here(follow_in_job(&info)))
}

impl First {
    /// A program that Windows started after a question.
    fn of(p: crate::setup::Program) -> Result<Self, OpError> {
        let rights = PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION;
        // SAFETY: only asks for the right to look at it and to wait for it.
        let process = unsafe { OpenProcess(rights, false, p.pid) }.map_err(from_win)?;
        Ok(First {
            process: Handle(process),
            pid: p.pid,
            job: None,
        })
    }
}

/// Puts a program that waits to start in a job of its own, and lets it run.
fn follow_in_job(info: &PROCESS_INFORMATION) -> First {
    let (process, thread) = (Handle(info.hProcess), Handle(info.hThread));
    // SAFETY: live handles of a process that hasn't run yet.
    unsafe {
        let job = CreateJobObjectW(None, None)
            .ok()
            .map(Handle)
            .filter(|j| AssignProcessToJobObject(j.0, process.0).is_ok());
        ResumeThread(thread.0);
        First {
            pid: info.dwProcessId,
            process,
            job,
        }
    }
}

/// What the shell is asked to start or open.
pub(crate) struct Shell<'a> {
    /// `None` does what a double-click does.
    pub verb: Option<&'a str>,
    pub file: &'a OsStr,
    pub args: &'a str,
    pub dir: Option<&'a Path>,
    pub hidden: bool,
}

impl Shell<'_> {
    /// `None` when the user says no to one of Windows' questions. The handle is empty
    /// when a program that already runs opened the file.
    pub fn start(&self) -> Result<Option<Handle>, OpError> {
        let text = |t: Option<&OsStr>| t.map(wide);
        let at = |t: &Option<Vec<u16>>| t.as_ref().map_or(PCWSTR::null(), |t| PCWSTR(t.as_ptr()));
        let verb = text(self.verb.map(OsStr::new));
        let file = text(Some(self.file));
        let args = text(Some(OsStr::new(self.args)));
        let dir = text(self.dir.map(Path::as_os_str));
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
            lpVerb: at(&verb),
            lpFile: at(&file),
            lpParameters: at(&args),
            lpDirectory: at(&dir),
            nShow: if self.hidden { SW_HIDE } else { SW_SHOWNORMAL }.0,
            ..Default::default()
        };
        // SAFETY: every string is zero-terminated and outlives the call.
        match unsafe { ShellExecuteExW(&mut info) } {
            Ok(()) => Ok(Some(Handle(info.hProcess))),
            Err(e) if code(&e) == ERROR_CANCELLED.0 => Ok(None),
            Err(e) => Err(from_win(e)),
        }
    }
}

/// Lets the shell start or open something in a window. `None` when the user says no.
pub(crate) fn shell(verb: &str, file: &str, args: &str) -> Result<Option<Handle>, OpError> {
    let what = Shell {
        verb: Some(verb),
        file: OsStr::new(file),
        args,
        dir: None,
        hidden: false,
    };
    what.start()
}

/// One running process: who started it and what it is.
struct Process {
    pid: u32,
    parent: u32,
    name: String,
}

fn processes() -> Vec<Process> {
    let mut out = Vec::new();
    // SAFETY: plain snapshot calls with a correctly sized entry.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).map(Handle) else {
            return out;
        };
        let mut e = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snap.0, &mut e).is_ok();
        while more {
            out.push(Process {
                pid: e.th32ProcessID,
                parent: e.th32ParentProcessID,
                name: crate::from_wide(&e.szExeFile),
            });
            more = Process32NextW(snap.0, &mut e).is_ok();
        }
    }
    out
}

/// A process's program file, as a full path. Works for administrators' processes too.
pub(crate) fn image_of(pid: u32) -> Option<String> {
    about(pid).map(|(_, path)| path).filter(|p| !p.is_empty())
}

/// When a process started, and its program's full path. Works for
/// administrators' processes too, which give only this much away.
fn about(pid: u32) -> Option<(u64, String)> {
    let mut buf = vec![0u16; 32_768];
    let mut n = buf.len() as u32;
    let (mut made, mut a, mut b, mut c) = Default::default();
    // SAFETY: live out pointers; `n` holds the buffer's size.
    unsafe {
        let h = Handle(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?);
        GetProcessTimes(h.0, &mut made, &mut a, &mut b, &mut c).ok()?;
        let path =
            QueryFullProcessImageNameW(h.0, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n)
                .map(|()| String::from_utf16_lossy(&buf[..n as usize]))
                .unwrap_or_default();
        let made = (u64::from(made.dwHighDateTime) << 32) | u64::from(made.dwLowDateTime);
        Some((made, path))
    }
}

fn job_members(job: &Handle) -> Vec<u32> {
    #[repr(C)]
    struct List {
        head: JOBOBJECT_BASIC_PROCESS_ID_LIST,
        more: [usize; 255],
    }
    // SAFETY: the structure starts with the documented one and has room behind it.
    unsafe {
        let mut list: List = std::mem::zeroed();
        // More members than fit gives an error but still fills the list.
        let _ = QueryInformationJobObject(
            Some(job.0),
            JobObjectBasicProcessIdList,
            (&raw mut list).cast(),
            size_of::<List>() as u32,
            None,
        );
        let n = (list.head.NumberOfProcessIdsInList as usize).min(256);
        let first = (&raw const list.head.ProcessIdList).cast::<usize>();
        (0..n).map(|i| first.add(i).read() as u32).collect()
    }
}

fn wait(first: First, follow: &Follow, room: Option<&Room>) -> Ended {
    // Everyone ever seen in the family, by process id, with the start time that
    // tells a member from a later process that got the same number.
    let mut family: HashMap<u32, u64> = HashMap::new();
    family.insert(first.pid, about(first.pid).map_or(0, |(t, _)| t));
    // The variable can hold a short name (ANNLON~1) that no program path has.
    let temp = [
        std::env::temp_dir().to_string_lossy().into_owned(),
        residue_winsys::places::variable("TEMP").unwrap_or_default(),
        folder("LOCALAPPDATA")
            .map(|l| format!(r"{l}\Temp"))
            .unwrap_or_default(),
        room.map(|r| r.0.to_string_lossy().into_owned())
            .unwrap_or_default(),
    ];
    let windows = folder("SystemRoot").unwrap_or_default();
    let home = about(first.pid)
        .and_then(|(_, p)| residue_core::paths::parent(&p))
        .unwrap_or_default();
    let is_ours = |path: &str| {
        let shell = file_name(path).eq_ignore_ascii_case("explorer.exe");
        let here = |d: &str| !d.is_empty() && is_within(path, d);
        path.is_empty()
            || follow.app_dir.is_some_and(here)
            || here(&home)
            || temp.iter().any(|t| here(t))
            || (here(&windows) && !shell)
    };
    let mut quiet_since: Option<Instant> = None;
    let mut calm = 0;
    loop {
        let now = processes();
        if let Some(job) = &first.job {
            for pid in job_members(job) {
                family
                    .entry(pid)
                    .or_insert_with(|| about(pid).map_or(0, |(t, _)| t));
            }
        }
        // Children of children can show up in any order, so until nothing new.
        loop {
            let new: Vec<(u32, u64)> = now
                .iter()
                .filter(|p| p.pid != 0 && !family.contains_key(&p.pid))
                .filter_map(|p| {
                    let parent = *family.get(&p.parent)?;
                    let (made, _) = about(p.pid)?;
                    (made >= parent).then_some((p.pid, made))
                })
                .collect();
            if new.is_empty() {
                break;
            }
            family.extend(new);
        }
        let (mut ours, mut strangers) = (false, false);
        for p in &now {
            let Some(made) = family.get(&p.pid) else {
                continue;
            };
            let Some((t, path)) = about(p.pid) else {
                continue;
            };
            if t != *made && *made != 0 {
                continue;
            }
            // Every console program brings one of these, which ends with it.
            if p.name.eq_ignore_ascii_case("conhost.exe") {
                continue;
            }
            if p.pid == first.pid || is_ours(&path) {
                ours = true;
            } else {
                strangers = true;
            }
        }
        if ours {
            quiet_since = None;
            calm = 0;
        } else {
            let since = *quiet_since.get_or_insert_with(Instant::now);
            calm += 1;
            // Twice in a row: between two processes there can be a short gap.
            if calm >= 3 && (!strangers || since.elapsed() >= STRANGERS) {
                break;
            }
        }
        if (follow.stop)() {
            return Ended::LeftRunning;
        }
        std::thread::sleep(TICK);
    }
    let mut exit = 0u32;
    // SAFETY: a live handle and out pointer.
    let read = unsafe { GetExitCodeProcess(first.process.0, &mut exit) };
    Ended::Finished {
        code: read.ok().map(|()| exit),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Any program of the person can tell Windows Installer about a product of the same code.
    #[test]
    fn windows_installer_gets_no_rights_of_residue() {
        let system = folder("SystemRoot").unwrap() + r"\System32";
        let ours = |name: &str, args: &str| may_have_ours(&format!(r"{system}\{name}"), args);
        let code = "/x {5E51D0E0-1111-4222-8333-444455556666} /norestart";
        assert!(!ours("msiexec.exe", code) && !ours("MSIEXEC.EXE", "/x"));
    }

    /// They also read what any program of the person can write, before what they are given.
    #[test]
    fn what_runs_scripts_gets_no_rights_of_residue() {
        let files = folder("ProgramFiles").unwrap();
        let system = folder("SystemRoot").unwrap() + r"\System32";
        for (program, args) in [
            (format!(r"{system}\cmd.exe"), "/c msiexec /x orbit"),
            (
                format!(r"{system}\WindowsPowerShell\v1.0\powershell.exe"),
                "-File x",
            ),
            (format!(r"{system}\rundll32.exe"), "orbit.dll,Uninstall"),
            (format!(r"{files}\Orbit\uninstall.cmd"), "/x"),
            (format!(r"{files}\Orbit\python3.12.exe"), "-m orbit"),
            (format!(r"{files}\Orbit\tool.exe"), r#""remove.js" -q"#),
        ] {
            assert!(!may_have_ours(&program, args), "{program}");
        }
        for args in ["", "/x /log=orbit.json", "-uninst.pyx"] {
            assert!(!runs_others(&format!(r"{files}\Orbit\unins000.exe"), args));
        }
    }

    #[test]
    fn only_one_that_says_so_itself_gets_the_rights_of_residue() {
        let windows = folder("SystemRoot").unwrap();
        // Older setups put their uninstallers there.
        assert!(!may_have_ours(&format!(r"{windows}\explorer.exe"), ""));
        assert!(may_have_ours(&format!(r"{windows}\regedit.exe"), ""));
        let says = |level: &str| {
            level_wants_admin(&format!(
                "<!-- a level --><x:requestedExecutionLevel level={level} uiAccess='false'/>"
            ))
        };
        assert!(says("\"requireAdministrator\"") && says("'highestAvailable'"));
        assert!(!says("\"asInvoker\"") && !level_wants_admin(""));
        let out_of_use = "<!-- <requestedExecutionLevel level=\"requireAdministrator\"/> -->";
        assert!(!level_wants_admin(out_of_use));
    }

    /// It copies itself there and runs the copy.
    #[test]
    fn it_unpacks_itself_where_nobody_else_can_write() {
        if std::env::var("RESIDUE_PLANT_TESTS").as_deref() != Ok("1") {
            return;
        }
        let room = Room::new().unwrap();
        let dir = room.0.clone();
        assert!(crate::own::is_filled_by_admins_only(&dir).unwrap());
        let block = String::from_utf16(&room.variables()).unwrap();
        for name in ["TEMP", "TMP"] {
            let line = format!("{name}={}", dir.display());
            assert_eq!(block.split('\0').filter(|l| **l == line).count(), 1);
        }
        std::fs::write(dir.join("Au_.exe"), b"x").unwrap();
        drop(room);
        assert!(!dir.exists());
    }
}
