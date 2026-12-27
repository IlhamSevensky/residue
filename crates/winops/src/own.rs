//! Residue's own program on this PC: putting it in its folder, replacing it with a
//! newer one, and taking it out again.
//!
//! The folder can only be changed by administrators, because Residue itself runs as
//! administrator from there. It may be on any drive that can keep such a rule.

use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use residue_core::acl;
use residue_core::channel::Channel;
use residue_core::paths::{file_name, is_judgeable, is_within, normalize, parent};
use residue_core::release::{self, Packed};
use residue_core::time::nanos;
use residue_core::{Hive, RegView};
use residue_quarantine::OpError;
use windows::core::{Interface, BOOL, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::{
    LoadLibraryExW, SetDefaultDllDirectories, SetDllDirectoryW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible, PostMessageW,
    WM_CLOSE,
};

use crate::account::{folder, with_usual_rights};
use crate::life::Mark;
use crate::{from_win, fsops, inuse, machine, recorder, regops, wide};

/// Room for the program twice (the old one stays until the new one is in place) and
/// a little for Windows.
const SPARE: u64 = 4 * 1024 * 1024;

fn refuse<T>(why: impl Into<String>) -> Result<T, OpError> {
    Err(OpError::Refused(why.into()))
}

fn name() -> &'static str {
    Channel::current().app_name()
}

fn exe_name() -> &'static str {
    Channel::current().exe_name()
}

/// The programs in Residue's folder: Residue, and the service that records apps.
fn programs() -> [&'static str; 2] {
    [exe_name(), Channel::current().recorder_name()]
}

/// The line in Installed apps.
pub fn entry_key() -> String {
    format!(
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{}",
        name()
    )
}

/// What every Residue does first. `alone` for the administrator helper, which needs
/// nothing from anywhere but Windows.
pub fn start_safely(alone: bool) {
    load_only_windows_own(alone);
    // What Residue remembers is in the person's own folders.
    residue_core::keep::change_with(|change| {
        let _ = with_usual_rights(|| {
            change();
            Ok(())
        });
    });
}

/// Windows loads program parts (DLLs) that lie next to a program before its own.
/// Residue is one file, so a DLL next to it isn't Residue's: from here on Windows'
/// own come first. What the program is linked to is loaded before this runs; the
/// build tells Windows to look only in System32 for those.
fn load_only_windows_own(alone: bool) {
    #[repr(C)]
    struct ImageLoad(u32);
    const NO_REMOTE: u32 = 1;
    const PREFER_SYSTEM32: u32 = 4;
    let policy = ImageLoad(NO_REMOTE | PREFER_SYSTEM32);
    // SAFETY: the policy is a live structure of the size that is passed; the other
    // calls only change how this process looks for DLLs.
    unsafe {
        let _ = SetDllDirectoryW(windows::core::w!(""));
        let _ = SetProcessMitigationPolicy(
            ProcessImageLoadPolicy,
            (&raw const policy).cast(),
            size_of::<ImageLoad>(),
        );
        if alone {
            let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
        }
    }
}

/// Loads one of Windows' own DLLs, for code that expects it to be there already.
pub fn load_from_windows(name: &str) {
    let w = wide(name);
    // SAFETY: a zero-terminated name; the DLL stays for as long as the program runs.
    let _ = unsafe { LoadLibraryExW(PCWSTR(w.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32) };
}

/// Whether another graphics library lies next to this program. Where Windows' own OpenGL
/// can't be used, the toolkit would take that one, whoever put it there.
pub fn has_stray_graphics() -> bool {
    let me = std::env::current_exe().unwrap_or_default();
    me.parent().is_some_and(stray_graphics_in)
}

fn stray_graphics_in(folder: &Path) -> bool {
    ["libEGL.dll", "atioglxx.dll"]
        .iter()
        .any(|n| fs::symlink_metadata(folder.join(n)).is_ok())
}

/// A program file that nobody can write to, rename or replace while this exists.
pub struct Held {
    file: fs::File,
    path: PathBuf,
}

impl Held {
    pub fn open(path: &Path) -> Result<Self, OpError> {
        use std::os::windows::fs::OpenOptionsExt;
        let file = fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .open(path)
            .map_err(fsops::io)?;
        Ok(Held {
            file,
            path: path.to_path_buf(),
        })
    }

    /// The running program's own file.
    pub fn own() -> Result<Self, OpError> {
        Self::open(&std::env::current_exe().map_err(fsops::io)?)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Whether the file says that it is a setup.
    pub fn is_setup(&mut self) -> bool {
        let mut end = vec![0u8; release::ENDING];
        let from_end = SeekFrom::End(-(release::ENDING as i64));
        self.file.seek(from_end).is_ok()
            && self.file.read_exact(&mut end).is_ok()
            && release::is_setup(&end)
    }

    pub fn bytes(&mut self) -> Result<Vec<u8>, OpError> {
        let size = self.file.metadata().map_err(fsops::io)?.len();
        if size > release::MAX_SETUP {
            return refuse("The file is too big to be Residue.");
        }
        let mut out = Vec::with_capacity(size as usize);
        self.file.seek(SeekFrom::Start(0)).map_err(fsops::io)?;
        self.file.read_to_end(&mut out).map_err(fsops::io)?;
        Ok(out)
    }
}

/// The programs inside a setup file, which has to be whole.
pub fn programs_of(setup: &[u8]) -> Result<Packed<'_>, OpError> {
    release::unpack(setup)
        .ok_or_else(|| OpError::Refused("This setup file is damaged. Download it again.".into()))
}

/// An installed Residue, from Installed apps. Only administrators can write there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub dir: String,
    pub version: String,
}

impl Installed {
    pub fn exe(&self) -> PathBuf {
        Path::new(&self.dir).join(exe_name())
    }

    /// False when its drive isn't connected, or someone deleted the folder.
    pub fn is_there(&self) -> bool {
        Path::new(&self.dir).is_dir()
    }

    /// Whether the drive itself is there.
    pub fn drive_is_there(&self) -> bool {
        self.dir.get(..3).is_some_and(|d| Path::new(d).exists())
    }

    /// Whether this very program is the installed one.
    pub fn is_this(&self) -> bool {
        let me = std::env::current_exe().unwrap_or_default();
        normalize(&me.to_string_lossy()) == normalize(&self.exe().to_string_lossy())
    }
}

pub fn installed() -> Option<Installed> {
    let key = entry_key();
    let dir = regops::read_text(&key, "InstallLocation").ok()?;
    let dir = dir.trim_end_matches('\\').to_string();
    is_judgeable(&dir).then(|| Installed {
        version: regops::read_text(&key, "DisplayVersion").unwrap_or_default(),
        dir,
    })
}

/// Where Residue is installed unless someone chooses another place.
pub fn usual_place() -> String {
    let base = folder("ProgramFiles").unwrap_or_else(|| r"C:\Program Files".into());
    format!(r"{base}\{}", name())
}

/// A folder that Residue can be installed in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub dir: String,
    pub free: Option<u64>,
    /// Why it isn't the folder that was chosen.
    pub note: Option<String>,
}

/// Turns a chosen folder into the one that Residue will be in: its own folder inside
/// it. When other programs could swap that folder, it becomes one at the top of the
/// same drive instead. An error says in plain words why this drive or folder can't
/// be used.
pub fn place_in(chosen: &str) -> Result<Place, OpError> {
    let chosen = chosen.trim().replace('/', r"\");
    if !is_judgeable(&chosen) {
        return refuse("Choose a folder on one of this PC's own drives.");
    }
    let drive = chosen[..3].to_uppercase();
    good_drive(&drive)?;
    let last = file_name(&chosen);
    let dir = if chosen.len() > 3 && last.eq_ignore_ascii_case(name()) {
        chosen.trim_end_matches('\\').to_string()
    } else {
        format!(r"{}\{}", chosen.trim_end_matches('\\'), name())
    };
    if folder("SystemRoot").is_some_and(|w| is_within(&dir, &w)) {
        return refuse("Residue can't be installed in Windows' own folder.");
    }
    let up = parent(&dir).unwrap_or_else(|| drive.clone());
    if !Path::new(&up).is_dir() {
        return refuse(format!("The folder {up} doesn't exist."));
    }
    let free = free_space(&drive);
    if safe_above(&dir) {
        is_free(&dir)?;
        return Ok(Place {
            dir,
            free,
            note: None,
        });
    }
    let top = format!("{drive}{}", name());
    if !safe_above(&top) {
        return refuse(format!(
            "Other programs can change the top folder of drive {}, so Residue wouldn't be safe there. Choose another drive.",
            &drive[..1]
        ));
    }
    is_free(&top)?;
    let note = format!("Other programs can change {up}, so Residue goes in {top} instead.");
    Ok(Place {
        dir: top,
        free,
        note: Some(note),
    })
}

fn good_drive(drive: &str) -> Result<(), OpError> {
    let letter = &drive[..1];
    let root = wide(drive);
    // DRIVE_NO_ROOT_DIR, DRIVE_REMOVABLE, DRIVE_FIXED, DRIVE_REMOTE.
    // SAFETY: the text is zero-terminated and outlives the call.
    match unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) } {
        3 => {}
        0 | 1 => return refuse(format!("Drive {letter} isn't connected.")),
        2 => {
            return refuse(format!(
                "Drive {letter} can be unplugged, and other PCs could change Residue on it. Choose a drive inside this PC."
            ))
        }
        4 => {
            return refuse(format!(
                "Drive {letter} is on the network, where others could change Residue. Choose a drive inside this PC."
            ))
        }
        _ => return refuse(format!("Residue can't be installed on drive {letter}.")),
    }
    const PERSISTENT_ACLS: u32 = 8;
    let (mut flags, mut system) = (0u32, [0u16; 64]);
    // SAFETY: live out pointers, and a zero-terminated path.
    unsafe {
        GetVolumeInformationW(
            PCWSTR(root.as_ptr()),
            None,
            None,
            None,
            Some(&mut flags),
            Some(&mut system),
        )
    }
    .map_err(|_| OpError::Refused(format!("Drive {letter} can't be read.")))?;
    if flags & PERSISTENT_ACLS == 0 {
        return refuse(format!(
            "Drive {letter} is formatted as {}, which can't keep other programs from changing Residue. Choose a drive formatted as NTFS.",
            crate::from_wide(&system)
        ));
    }
    Ok(())
}

/// Free space for this person on a drive, as `D:\`.
pub fn free_space(drive: &str) -> Option<u64> {
    let root = wide(drive);
    let mut free = 0u64;
    // SAFETY: a zero-terminated path and a live out pointer.
    unsafe { GetDiskFreeSpaceExW(PCWSTR(root.as_ptr()), Some(&mut free), None, None) }.ok()?;
    Some(free)
}

/// Whether nobody but administrators can swap `dir` or a folder above it, and no
/// folder above it is a link.
fn safe_above(dir: &str) -> bool {
    let mut at = dir.to_string();
    while let Some(up) = parent(&at) {
        let path = Path::new(&up);
        let real = fsops::hold_folder(path).is_ok();
        let sddl = machine::path_sddl(path).unwrap_or_default();
        if !real || acl::others_can_swap(&sddl, up.len() <= 3) {
            return false;
        }
        at = up;
    }
    true
}

/// Whether the folder is missing, empty, or holds only what setup puts there.
fn is_free(dir: &str) -> Result<(), OpError> {
    let Ok(entries) = fs::read_dir(dir) else {
        return match fs::symlink_metadata(dir) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            _ => refuse(format!("{dir} can't be used. Choose another folder.")),
        };
    };
    let other = |e: std::io::Result<fs::DirEntry>| {
        !e.is_ok_and(|e| is_ours(&e.file_name().to_string_lossy()))
    };
    if entries.into_iter().any(other) {
        return refuse(format!(
            "There are other files in {dir}. Choose another folder."
        ));
    }
    Ok(())
}

/// The names setup uses in the program's folder.
fn is_ours(file: &str) -> bool {
    let n = file.to_lowercase();
    let part =
        |exe: &str| n == exe || n == format!("{exe}.new") || n.starts_with(&format!("{exe}.old-"));
    n == UPDATE || programs().iter().any(|p| part(p))
}

/// Where a new version is downloaded to, inside the program's folder.
pub const UPDATE: &str = "update";

/// What is going on, with how far it is.
pub type Say<'a> = &'a dyn Fn(f32, &str);

pub struct Install<'a> {
    pub dir: &'a str,
    pub programs: Packed<'a>,
    /// As shown in Installed apps.
    pub version: &'a str,
    pub desktop: bool,
    /// Whether apps are recorded on their own from now on. `None` leaves it as it is.
    pub record: Option<bool>,
    /// Programs that may keep running: the setup, and a Residue that is updating.
    pub spare: &'a [u32],
    /// Asked until the new program goes in place; from there on it is quicker to
    /// finish than to go back.
    pub stop: &'a dyn Fn() -> bool,
}

/// Steps back in reverse order unless everything worked.
struct Undo<'a>(Vec<Box<dyn FnOnce() + 'a>>);

impl<'a> Undo<'a> {
    fn add(&mut self, f: impl FnOnce() + 'a) {
        self.0.push(Box::new(f));
    }
}

impl Drop for Undo<'_> {
    fn drop(&mut self) {
        while let Some(f) = self.0.pop() {
            f();
        }
    }
}

/// Debug builds fail at the step named in `RESIDUE_FAIL_AT`, so tests can look at
/// what is put back. Release builds have none of this.
fn fail_for_test(step: &str) -> Result<(), OpError> {
    #[cfg(debug_assertions)]
    if std::env::var("RESIDUE_FAIL_AT").is_ok_and(|at| at == step) {
        return Err(OpError::Io(format!("Test: failed at {step}.")));
    }
    let _ = step;
    Ok(())
}

/// Installs, or replaces an older version in the same folder. When something fails,
/// everything is as it was before. Only the recorder is no reason to go back: what went
/// wrong with it is returned.
pub fn install(i: &Install, say: Say) -> Result<Option<OpError>, OpError> {
    say(0.05, "Checking the folder…");
    let drive = i.dir.get(..3).unwrap_or_default();
    good_drive(drive)?;
    if !safe_above(i.dir) {
        return refuse(format!(
            "Other programs can change the folder above {}.",
            i.dir
        ));
    }
    let size = i.programs.program.len() + i.programs.recorder.len();
    let need = size as u64 + SPARE;
    if free_space(drive).is_some_and(|free| free < need) {
        return refuse(format!(
            "There isn't enough space on drive {}. Setup needs {} MB.",
            &drive[..1],
            need.div_ceil(1024 * 1024)
        ));
    }
    let mut undo = Undo(Vec::new());
    let dir = Path::new(i.dir);
    let exe = dir.join(exe_name());
    if fsops::present(dir)? {
        is_free(i.dir)?;
        if !machine::is_locked_folder(dir) {
            // Not made by setup: someone may still hold it open with the right to
            // change it. An empty one is replaced by a new one.
            fs::remove_dir(dir).map_err(|_| {
                OpError::Refused(format!(
                    "There are other files in {}. Choose another folder.",
                    i.dir
                ))
            })?;
        }
    }
    if !fsops::present(dir)? {
        undo.add(move || drop(fs::remove_dir(dir)));
    }
    machine::lock_down(dir)?;
    fail_for_test("folder")?;

    say(0.15, "Closing Residue…");
    close(i.dir, i.spare, i.stop)?;

    say(0.3, "Copying the program…");
    sweep(dir);
    let files = programs()
        .into_iter()
        .zip([i.programs.program, i.programs.recorder]);
    for (name, bytes) in files {
        let new = dir.join(format!("{name}.new"));
        {
            let new = new.clone();
            undo.add(move || drop(fs::remove_file(new)));
        }
        let mut out = fs::File::create(&new).map_err(fsops::io)?;
        out.write_all(bytes)
            .and_then(|()| out.sync_all())
            .map_err(fsops::io)?;
        drop(out);
        if fs::read(&new).map_err(fsops::io)? != bytes {
            return Err(OpError::Io("The copy is not the same.".into()));
        }
    }
    fail_for_test("copy")?;
    if (i.stop)() {
        return refuse("Stopped. Nothing was changed.");
    }

    say(0.6, "Putting the program in place…");
    let records = recorder::state() != recorder::State::Off;
    if records && recorder::pause()? {
        undo.add(|| drop(recorder::start()));
    }
    let mut replaced = Vec::new();
    for name in programs() {
        let exe = dir.join(name);
        let new = dir.join(format!("{name}.new"));
        if fsops::present(&exe)? {
            let old = dir.join(format!("{name}.old-{:x}", nanos()));
            {
                let (exe, old) = (exe.clone(), old.clone());
                undo.add(move || {
                    if old.exists() {
                        let _ = fs::rename(old, exe);
                    }
                });
            }
            replace(&new, &exe, &old)?;
            replaced.push(old);
        } else {
            fs::rename(&new, &exe).map_err(fsops::io)?;
            undo.add(move || drop(fs::remove_file(exe)));
        }
    }
    fail_for_test("placed")?;

    say(0.75, "Adding Residue to Installed apps…");
    let saved = regops::snapshot(Hive::LocalMachine, RegView::Native64, &entry_key()).ok();
    undo.add(move || {
        let _ = forget_entry();
        if let Some(k) = saved {
            let (hive, view) = (Hive::LocalMachine, RegView::Native64);
            let _ = regops::restore_key(hive, view, &entry_key(), &k, false);
        }
    });
    write_entry(i, &exe)?;
    fail_for_test("entry")?;

    say(0.9, "Adding Residue to the Start menu…");
    for (link, wanted) in links() {
        let there = fs::read(&link).ok();
        if there.is_none() && !(wanted || i.desktop) {
            continue;
        }
        {
            let link = link.clone();
            undo.add(move || match there {
                Some(b) => drop(fs::write(link, b)),
                None => drop(fs::remove_file(link)),
            });
        }
        make_link(&link, &exe)?;
    }
    fail_for_test("links")?;
    undo.0.clear();
    // Gone at once unless it still runs; then when Windows restarts.
    for old in replaced {
        if old.exists() && fs::remove_file(&old).is_err() {
            at_restart(&old);
        }
    }
    let wanted = i.record.unwrap_or(records);
    if wanted {
        say(0.95, "Starting the recorder…");
    }
    let trouble = match wanted {
        true => recorder::turn_on(i.dir),
        false if records => recorder::turn_off(false),
        false => Ok(()),
    };
    say(1.0, "Done");
    Ok(trouble.err())
}

/// Puts `new` in place of `exe`, which goes on as `old`.
///
/// The old program gets a second name first and the new one then takes its place in a
/// single step, so there is a whole program under the usual name at every moment, also
/// when the power goes. Windows may refuse that step while the old program runs; then
/// the old one is renamed first, and [`sweep`] knows how to go back from there.
fn replace(new: &Path, exe: &Path, old: &Path) -> Result<(), OpError> {
    if fs::hard_link(exe, old).is_ok() {
        fail_for_test("swap")?;
        if fs::rename(new, exe).is_ok() {
            return Ok(());
        }
        fs::remove_file(old).map_err(fsops::io)?;
    }
    fs::rename(exe, old).map_err(fsops::io)?;
    fail_for_test("swap")?;
    fs::rename(new, exe).map_err(fsops::io)
}

/// Removes what an earlier update or a power cut left. What still runs stays.
pub fn sweep(dir: &Path) {
    let _ = fsops::delete_tree(&dir.join(UPDATE));
    for name in programs() {
        let exe = dir.join(name);
        let mut old: Vec<PathBuf> = Vec::new();
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().to_lowercase();
            if n.starts_with(&format!("{name}.old-")) {
                old.push(e.path());
            } else if n == format!("{name}.new") {
                let _ = fs::remove_file(e.path());
            }
        }
        // The power went between the two renames: the old program is all there is.
        if !exe.exists() {
            old.sort();
            if let Some(last) = old.pop() {
                let _ = fs::rename(last, &exe);
            }
        }
        for o in old {
            let _ = fs::remove_file(o);
        }
    }
}

fn at_restart(path: &Path) {
    let w = wide(path);
    // SAFETY: a zero-terminated path; no new name means "delete".
    let _ = unsafe {
        MoveFileExW(
            PCWSTR(w.as_ptr()),
            PCWSTR::null(),
            MOVEFILE_DELAY_UNTIL_REBOOT,
        )
    };
}

fn write_entry(i: &Install, exe: &Path) -> Result<(), OpError> {
    let key = entry_key();
    let exe = exe.to_string_lossy();
    let day: String = residue_core::time::rfc3339(std::time::SystemTime::now())
        .chars()
        .take(10)
        .filter(|c| *c != '-')
        .collect();
    for (n, v) in [
        ("DisplayName", name().to_string()),
        ("DisplayVersion", i.version.to_string()),
        ("Publisher", "IlhamSevensky".to_string()),
        ("DisplayIcon", format!("{exe},0")),
        ("InstallLocation", i.dir.to_string()),
        ("InstallDate", day),
        ("UninstallString", format!("\"{exe}\" --uninstall")),
        (
            "QuietUninstallString",
            format!("\"{exe}\" --uninstall --quiet"),
        ),
        ("URLInfoAbout", release::PROJECT.to_string()),
    ] {
        regops::write_text(&key, n, &v)?;
    }
    let kb = ((i.programs.program.len() + i.programs.recorder.len()) / 1024) as u32;
    for (n, v) in [("NoModify", 1), ("NoRepair", 1), ("EstimatedSize", kb)] {
        regops::write_number(&key, n, v)?;
    }
    Ok(())
}

fn forget_entry() -> Result<(), OpError> {
    let (hive, view) = (Hive::LocalMachine, RegView::Native64);
    match regops::snapshot(hive, view, &entry_key()) {
        Ok(k) => regops::remove_key(hive, view, &entry_key(), &k),
        Err(OpError::Missing) => Ok(()),
        Err(e) => Err(e),
    }
}

/// The shortcuts for everyone, and whether each is always made.
fn links() -> Vec<(PathBuf, bool)> {
    [("COMMONPROGRAMS", true), ("PUBLICDESKTOP", false)]
        .into_iter()
        .filter_map(|(f, always)| {
            Some((
                Path::new(&folder(f)?).join(format!("{}.lnk", name())),
                always,
            ))
        })
        .collect()
}

fn with_link<T>(
    f: impl FnOnce(&IShellLinkW, &IPersistFile) -> windows::core::Result<T>,
) -> Result<T, OpError> {
    // SAFETY: COM calls on this thread; every string outlives its call.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW =
            CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(from_win)?;
        let file: IPersistFile = link.cast().map_err(from_win)?;
        f(&link, &file).map_err(from_win)
    }
}

fn make_link(at: &Path, exe: &Path) -> Result<(), OpError> {
    let (at, exe) = (wide(at), wide(exe));
    let about = wide("Finds files and settings left behind by removed apps");
    // SAFETY: as in `with_link`.
    with_link(|link, file| unsafe {
        link.SetPath(PCWSTR(exe.as_ptr()))?;
        link.SetDescription(PCWSTR(about.as_ptr()))?;
        file.Save(PCWSTR(at.as_ptr()), true)
    })
}

/// The program a shortcut starts.
fn target_of(at: &Path) -> Option<String> {
    let at = wide(at);
    let mut buf = [0u16; 1024];
    // SAFETY: as in `with_link`.
    with_link(|link, file| unsafe {
        file.Load(PCWSTR(at.as_ptr()), STGM_READ)?;
        link.GetPath(&mut buf, std::ptr::null_mut(), 0)
    })
    .ok()?;
    Some(crate::from_wide(&buf))
}

/// Asks every Residue that runs from this folder to close, and waits a little.
fn close(dir: &str, spare: &[u32], stop: &dyn Fn() -> bool) -> Result<(), OpError> {
    // An update's own setup runs from its folder in there.
    let update = Path::new(dir).join(UPDATE);
    let running = || -> Vec<u32> {
        let setups = inuse::processes_inside(&update.to_string_lossy());
        windows_in(dir)
            .into_iter()
            .filter(|p| !setups.contains(p))
            .filter(|p| !spare.contains(p) && *p != std::process::id())
            .collect()
    };
    let start = Instant::now();
    loop {
        let now = running();
        if now.is_empty() {
            return Ok(());
        }
        // Another person's window can't be asked from here, and it isn't ours to end.
        if now.iter().any(|p| !is_in_this_session(*p)) {
            return refuse(
                "Residue is open in another user's session. Close it there, then try again.",
            );
        }
        if stop() {
            return refuse("Stopped. Nothing was changed.");
        }
        if start.elapsed() > Duration::from_secs(15) {
            return refuse(
                "Residue is still open. Let it finish what it is doing, close it, then try again.",
            );
        }
        ask_to_close(&now);
        std::thread::sleep(Duration::from_millis(500));
    }
}

fn is_in_this_session(pid: u32) -> bool {
    let session = |pid: u32| {
        let mut s = 0u32;
        // SAFETY: a live out pointer.
        unsafe { ProcessIdToSessionId(pid, &mut s) }
            .ok()
            .map(|()| s)
    };
    // One that has just ended belongs to nobody any more.
    let theirs = session(pid);
    theirs.is_none() || theirs == session(std::process::id())
}

/// Whether Residue runs from this folder now.
pub fn is_running_in(dir: &str) -> bool {
    !windows_in(dir).is_empty()
}

/// The Residues that run from this folder. The recorder has no window that someone could
/// have open; it is stopped by itself.
fn windows_in(dir: &str) -> Vec<u32> {
    let recorder = recorder::program_in(dir);
    let recorders = inuse::processes_inside(&recorder.to_string_lossy());
    let mut all = inuse::processes_inside(dir);
    all.retain(|p| !recorders.contains(p));
    all
}

/// Asks each window a person can close, which has a title. The one that the window
/// library keeps for itself counts as visible too: without it, a program never hears that
/// its last window has gone, and runs on.
fn ask_to_close(programs: &[u32]) {
    unsafe extern "system" fn each(w: HWND, programs: LPARAM) -> BOOL {
        // SAFETY: the pointer is to the slice below, which outlives the call.
        unsafe {
            let programs = &*(programs.0 as *const &[u32]);
            let mut pid = 0;
            GetWindowThreadProcessId(w, Some(&mut pid));
            let shown = IsWindowVisible(w).as_bool() && GetWindowTextLengthW(w) > 0;
            if programs.contains(&pid) && shown {
                let _ = PostMessageW(Some(w), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        true.into()
    }
    // SAFETY: `programs` lives until EnumWindows returns.
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw const programs as isize)) };
}

/// Asks a Residue that runs from there to close, so that [`uninstall`] can go on.
pub fn close_installed(i: &Installed, spare: &[u32]) -> Result<(), OpError> {
    close(&i.dir, spare, &|| false)
}

/// Takes out the program, its shortcuts and its line in Installed apps. The files
/// go last, when the programs that run from there have ended.
pub fn uninstall(i: &Installed, say: Say) -> Result<(), OpError> {
    say(0.5, "Removing Residue…");
    let exe = i.exe().to_string_lossy().into_owned();
    for (link, _) in links() {
        if target_of(&link).is_some_and(|t| normalize(&t) == normalize(&exe)) {
            fs::remove_file(&link).map_err(fsops::io)?;
        }
    }
    forget_entry()?;
    say(0.9, "Removing the program…");
    let dir = Path::new(&i.dir);
    if !i.is_there() {
        return Ok(());
    }
    let _held = fsops::hold_folder(dir)?;
    sweep(dir);
    // Another name first, so that a Residue installed again in the meantime isn't the
    // one that gets deleted.
    let mut last = Vec::new();
    for name in programs() {
        let exe = dir.join(name);
        if exe.exists() {
            let old = dir.join(format!("{name}.old-{:x}", nanos()));
            fs::rename(&exe, &old).map_err(fsops::io)?;
            if fs::remove_file(&old).is_err() {
                last.push(old);
            }
        }
    }
    drop(_held);
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let old = is_ours(&e.file_name().to_string_lossy()) && !last.contains(&e.path());
        if old {
            last.push(e.path());
        }
    }
    // Only when it is empty: anything else in it isn't Residue's.
    if last.is_empty() {
        let _ = fs::remove_dir(dir);
        return Ok(());
    }
    for f in &last {
        at_restart(f);
    }
    at_restart(dir);
    for f in &last {
        delete_when_free(f, Some(dir))?;
    }
    Ok(())
}

/// Starts Windows' command prompt, without a window, to delete a program as soon as
/// it has ended: a program can't delete its own file.
pub fn delete_when_free(file: &Path, dir: Option<&Path>) -> Result<(), OpError> {
    use std::os::windows::process::CommandExt;
    let system =
        Path::new(&folder("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join("System32");
    let ping = system.join("ping.exe");
    // The paths go in as variables, and inside quotes, so no character in them means
    // anything to the command prompt. A path can't hold a quote.
    let step = format!(
        "del /f /q \"%RESIDUE_FILE%\" >nul 2>nul & if not exist \"%RESIDUE_FILE%\" (rmdir \"%RESIDUE_DIR%\" >nul 2>nul & exit) & {} -n 2 127.0.0.1 >nul",
        ping.display()
    );
    std::process::Command::new(system.join("cmd.exe"))
        .raw_arg(format!(
            "/d /v:off /s /c \"for /l %i in (0,0,1) do @({step})\""
        ))
        .env("RESIDUE_FILE", file)
        .env("RESIDUE_DIR", dir.unwrap_or(Path::new(r"C:\none\none")))
        .current_dir(&system)
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn()
        .map(|_| ())
        .map_err(fsops::io)
}

/// Removes the administrators' folder and Residue's registry key. The quarantine has
/// to be empty: the caller asks first what should happen to what is in it.
pub fn forget_machine_part() -> Result<(), OpError> {
    if let Some(base) = folder("ProgramData") {
        let dir = Path::new(&base).join(Channel::current().data_dir_name());
        if fsops::present(&dir)? {
            if !machine::is_locked_folder(&dir) {
                return refuse("Residue's quarantine folder was changed by something else.");
            }
            fsops::delete_tree(&dir)?;
        }
    }
    let key = format!(r"SOFTWARE\{}", Channel::current().data_dir_name());
    let (hive, view) = (Hive::LocalMachine, RegView::Native64);
    match regops::snapshot(hive, view, &key) {
        Ok(k) => regops::remove_key(hive, view, &key, &k),
        Err(OpError::Missing) => Ok(()),
        Err(e) => Err(e),
    }
}

/// Whether there is anything for [`forget_machine_part`] to do.
pub fn has_machine_part() -> bool {
    let dir = folder("ProgramData")
        .map(|b| Path::new(&b).join(Channel::current().data_dir_name()))
        .is_some_and(|d| d.exists());
    let key = format!(r"SOFTWARE\{}", Channel::current().data_dir_name());
    dir || regops::key_exists(Hive::LocalMachine, RegView::Native64, &key).unwrap_or(true)
}

/// Tells every other Residue on this PC that this one is open, until it is dropped.
pub struct Open {
    _mark: Mark,
}

/// The number of this program's own mark.
static MINE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(MOST);

const MOST: u32 = 32;

fn mark_name(number: u32) -> String {
    format!("{} is open {number}", name())
}

/// Marks this Residue as open.
pub fn mark_open() -> Option<Open> {
    let (number, mark) = (0..MOST).find_map(|n| Some((n, Mark::take(&mark_name(n))?)))?;
    MINE.store(number, std::sync::atomic::Ordering::SeqCst);
    Some(Open { _mark: mark })
}

/// Whether another Residue is open, of anyone on this PC.
pub fn another_is_open() -> bool {
    let mine = MINE.load(std::sync::atomic::Ordering::SeqCst);
    (0..MOST).any(|n| n != mine && Mark::is_taken(&mark_name(n)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stray_graphics_library_is_noticed() {
        let dir = std::env::temp_dir().join(format!("residue-stray-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        assert!(!stray_graphics_in(&dir));
        fs::write(dir.join("LIBEGL.DLL"), b"x").unwrap();
        assert!(stray_graphics_in(&dir));
        fs::remove_dir_all(&dir).unwrap();
    }
}
