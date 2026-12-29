//! Residue's own program on this PC: putting it in its folder, replacing it with a
//! newer one, and taking it out again.
//!
//! The folder can only be changed by administrators, because Residue itself runs as
//! administrator from there. It may be on any drive that can keep such a rule.

use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use residue_core::acl;
use residue_core::channel::Channel;
use residue_core::paths::{
    file_name, is_drive_absolute, is_judgeable, is_within, normalize, parent,
};
use residue_core::release::{self, Packed};
use residue_core::system::SystemView;
use residue_core::time::nanos;
use residue_core::{Hive, RegView};
use residue_quarantine::OpError;
use windows::core::{Interface, BOOL, PCWSTR};
use windows::Wdk::System::Threading::{NtQueryInformationProcess, ProcessImageFileMapping};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, WPARAM};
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
use crate::{environment, from_win, fsops, inuse, machine, recorder, regops, wide};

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

/// What every Residue does first.
pub fn start_safely() {
    // First of all: a part of Windows that is only loaded when it is needed could come from
    // the folder of this program until then.
    load_only_windows_own();
    environment::start_over();
    // What Residue remembers is in the person's own folders.
    residue_core::keep::change_with(|change| {
        let _ = with_usual_rights(|| {
            change();
            Ok(())
        });
    });
    residue_core::app::seal_with(machine::record_seals());
    residue_core::paths::know_people(crate::account::homes_of_people());
}

/// Windows loads program parts (DLLs) that lie next to a program before its own, also those
/// that its own parts ask for. Residue is one file, so a DLL next to it isn't Residue's: from
/// here on only Windows' own folder counts. A graphics driver is loaded by its full path.
/// What the program is linked to is loaded before this runs; the build tells Windows to look
/// only there for those, and lets the others wait until they are used.
fn load_only_windows_own() {
    #[repr(C)]
    struct ImageLoad(u32);
    const NO_REMOTE: u32 = 1;
    let policy = ImageLoad(NO_REMOTE);
    // SAFETY: the policy is a live structure of the size that is passed; the other
    // calls only change how this process looks for DLLs.
    unsafe {
        let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
        let _ = SetDllDirectoryW(windows::core::w!(""));
        let _ = SetProcessMitigationPolicy(
            ProcessImageLoadPolicy,
            (&raw const policy).cast(),
            size_of::<ImageLoad>(),
        );
    }
}

/// Loads one of Windows' own DLLs, for code that expects it to be there already.
pub fn load_from_windows(name: &str) {
    let w = wide(name);
    // SAFETY: a zero-terminated name; the DLL stays for as long as the program runs.
    let _ = unsafe { LoadLibraryExW(PCWSTR(w.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32) };
}

/// Where Windows' own OpenGL can't be used, the toolkit looks for one of these next to this
/// program, whoever put it there.
const GRAPHICS: [&str; 2] = ["libEGL.dll", "atioglxx.dll"];

/// Whether nobody can give this program another graphics library. With an administrator's
/// rights, and in a folder that others can fill, empty files take the two names until the
/// program ends. False when one is there already, or when that isn't possible.
pub fn no_stray_graphics() -> bool {
    // The name that it was started by can lead through a link.
    let me = Held::own().and_then(|h| h.real_path());
    let me = me.unwrap_or_default();
    let Some(folder) = me.parent().filter(|_| is_started_by(&me)) else {
        return false;
    };
    let elevated = residue_winsys::WindowsView::new().is_elevated();
    // Nor may others be able to put another folder in the place of one above it.
    if !elevated || is_filled_by_admins_only(folder).unwrap_or(false) {
        return !stray_graphics_in(folder);
    }
    // One that is started in place of another waits until that one has let go.
    let taken = (0..10).find_map(|n| {
        if n > 0 {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        // While its own file is held, nobody can put another folder in this one's place.
        let own = Held::own().ok()?;
        take_names(own.real_path().ok()?.parent()?)
    });
    static KEPT: std::sync::Mutex<Vec<fs::File>> = std::sync::Mutex::new(Vec::new());
    let done = taken.is_some();
    if let Ok(mut kept) = KEPT.lock() {
        kept.extend(taken.into_iter().flatten());
    }
    done
}

/// Whether this is also the path that Windows knows this program by. The toolkit looks for a
/// library there.
fn is_started_by(real: &Path) -> bool {
    let me = std::env::current_exe().unwrap_or_default();
    let me = residue_winsys::short::with_long_names(me.to_string_lossy().into_owned());
    residue_core::paths::normalize(&me) == residue_core::paths::normalize(&real.to_string_lossy())
}

fn take_names(folder: &Path) -> Option<Vec<fs::File>> {
    use std::os::windows::fs::OpenOptionsExt;
    let take = |name: &&str| {
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .attributes(FILE_ATTRIBUTE_HIDDEN.0)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE.0)
            .open(folder.join(name))
            .ok()
    };
    GRAPHICS.iter().map(take).collect()
}

fn stray_graphics_in(folder: &Path) -> bool {
    GRAPHICS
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

    /// The running program's own file. Not another one that took its name since this
    /// program started: Windows lets a program that runs be renamed.
    pub fn own() -> Result<Self, OpError> {
        let held = Self::open(&std::env::current_exe().map_err(fsops::io)?)?;
        if !held.is_what_runs() {
            return refuse("Residue's own file was replaced while it was open. Close Residue, then open it again.");
        }
        Ok(held)
    }

    /// Whether this program was loaded from this very file, whatever the file is called now.
    fn is_what_runs(&self) -> bool {
        let access = FILE_EXECUTE.0 | FILE_READ_ATTRIBUTES.0 | SYNCHRONIZE.0;
        // SAFETY: live handles, and one closed by its owner; Windows compares the file with
        // the one that this process was made of, and writes nothing.
        unsafe {
            let held = HANDLE(self.file.as_raw_handle());
            let flags = FILE_FLAGS_AND_ATTRIBUTES(0);
            let Ok(mut file) = ReOpenFile(held, access, FILE_SHARE_READ, flags) else {
                return false;
            };
            let _closes = OwnedHandle::from_raw_handle(file.0);
            NtQueryInformationProcess(
                GetCurrentProcess(),
                ProcessImageFileMapping,
                std::ptr::from_mut(&mut file).cast(),
                size_of::<HANDLE>() as u32,
                std::ptr::null_mut(),
            )
            .is_ok()
        }
    }

    /// Where the file really is: no link on the way there can lead elsewhere later.
    pub fn real_path(&self) -> Result<PathBuf, OpError> {
        let real = fsops::path_of(&self.file)?;
        // On a drive of another PC Windows says something that can't be started.
        Ok(match is_drive_absolute(&real) {
            true => real.into(),
            false => self.path.clone(),
        })
    }

    /// Keeps the file as it is until this program ends.
    pub fn forever(self) {
        static KEPT: std::sync::Mutex<Vec<fs::File>> = std::sync::Mutex::new(Vec::new());
        if let Ok(mut kept) = KEPT.lock() {
            kept.push(self.file);
        }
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
        let (me, exe) = (std::env::current_exe().unwrap_or_default(), self.exe());
        // It can have been started by a short name, or through a link.
        let is_same = || Ok::<_, OpError>(fsops::identity(&me)? == fsops::identity(&exe)?);
        normalize(&me.to_string_lossy()) == normalize(&exe.to_string_lossy())
            || is_same().unwrap_or(false)
    }
}

pub fn installed() -> Option<Installed> {
    let key = entry_key();
    if is_anothers_entry() {
        return None;
    }
    let dir = regops::read_text(&key, "InstallLocation").ok()?;
    let dir = dir.trim_end_matches('\\').to_string();
    is_judgeable(&dir).then(|| Installed {
        version: regops::read_text(&key, "DisplayVersion").unwrap_or_default(),
        dir,
    })
}

/// Whether another app with the same name has the line in Installed apps.
fn is_anothers_entry() -> bool {
    let own = format!("\\{}\" --uninstall", exe_name());
    regops::read_text(&entry_key(), "UninstallString").is_ok_and(|u| !u.ends_with(&own))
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
    // The next setup would find files there that it doesn't know.
    let data = [folder("ProgramData"), folder("LOCALAPPDATA")];
    if data
        .iter()
        .flatten()
        .any(|d| is_within(&dir, &format!(r"{d}\{}", name())))
    {
        return refuse("Residue keeps its data there. Choose another folder.");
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
    let kind = unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) };
    let unplugs = letter
        .chars()
        .next()
        .is_some_and(residue_winsys::drives::is_outside);
    match kind {
        // Windows calls a disk in a USB case fixed too.
        3 if !unplugs => {}
        0 | 1 => return refuse(format!("Drive {letter} isn't connected.")),
        2 | 3 => {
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
/// folder above it is a link. An error means that Windows doesn't say now.
pub fn is_safe_above(dir: &str) -> Result<bool, OpError> {
    is_safe_above_but(dir, None)
}

/// The same, where one account counts as little as an administrator.
pub(crate) fn is_safe_above_but(dir: &str, own: Option<&str>) -> Result<bool, OpError> {
    let mut at = dir.to_string();
    while let Some(up) = parent(&at) {
        let sddl = fsops::sddl_of_real(Path::new(&up), true)?;
        if sddl.is_none_or(|s| acl::others_can_swap_but(&s, up.len() <= 3, own)) {
            return Ok(false);
        }
        at = up;
    }
    Ok(true)
}

/// The same, where not knowing is reason enough to stay away.
fn safe_above(dir: &str) -> bool {
    is_safe_above(dir).unwrap_or(false)
}

fn only_admins_replace(file: &Path) -> bool {
    others_replace(file, None).is_ok_and(|others| !others)
}

/// Whether anyone but administrators, and but `own`, can change this file or folder, or put
/// another one in its place. An error means that Windows doesn't say now.
pub(crate) fn others_replace(file: &Path, own: Option<&str>) -> Result<bool, OpError> {
    let text = file.to_string_lossy();
    if !is_judgeable(&text) {
        return Ok(true);
    }
    let there = fs::symlink_metadata(file).map_err(fsops::io)?;
    let sddl = fsops::sddl_of_real(file, there.is_dir())?;
    Ok(sddl.is_none_or(|s| acl::others_can_write_but(&s, own)) || !is_safe_above_but(&text, own)?)
}

/// Whether only administrators can put something in this folder, or another folder in its
/// place.
pub fn is_filled_by_admins_only(folder: &Path) -> Result<bool, OpError> {
    Ok(!others_fill(folder, None)? && free_name_on(folder, None)?.is_none())
}

/// The highest file or folder on the way to `path` whose name others than administrators, and
/// than `own`, can take as long as nothing has it. Its permissions don't say who made what has
/// the name now: any program can move something of an administrator's there, out of a place
/// where it may, and close it then. Folders of Windows and of Residue are where they belong.
pub(crate) fn free_name_on(path: &Path, own: Option<&str>) -> Result<Option<PathBuf>, OpError> {
    const WINDOWS: [&str; 5] = [
        "SystemRoot",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramData",
        "PUBLIC",
    ];
    let mut known: Vec<String> = WINDOWS.iter().filter_map(|n| folder(n)).collect();
    // Of the last one it is the folder that all profiles are in.
    known.extend(known.last().and_then(|p| parent(p)));
    let known: Vec<String> = known.iter().map(|p| normalize(p)).collect();
    let mut found = None;
    for at in path.ancestors() {
        let Some(up) = at.parent() else { break };
        let name = normalize(&at.to_string_lossy());
        if known.contains(&name) || at != path && machine::is_known(at) {
            break;
        }
        match fsops::sddl_of_real(up, true) {
            Ok(sddl) => {
                if sddl.is_none_or(|s| acl::others_can_write_but(&s, own)) {
                    found = Some(at.to_path_buf());
                }
            }
            // Whoever can take a name above it decides about this one too.
            Err(OpError::Missing) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(found)
}

/// Whether only administrators and the account that Residue runs in can.
pub fn is_filled_by_us_only(folder: &Path) -> bool {
    let me = crate::account::own_sid();
    me.is_ok_and(|me| others_fill(folder, Some(&me)).is_ok_and(|others| !others))
}

/// Whether anyone else can, where `own` counts as little as an administrator.
pub(crate) fn others_fill(folder: &Path, own: Option<&str>) -> Result<bool, OpError> {
    let Some(sddl) = fsops::sddl_of_real(folder, true)? else {
        return Ok(true);
    };
    let inside = folder.join("x");
    Ok(
        acl::others_can_write_but(&sddl, own)
            || !is_safe_above_but(&inside.to_string_lossy(), own)?,
    )
}

/// The same, and nobody else can put a part of a program next to it, or could have made its
/// folder.
pub(crate) fn only_admins_change(file: &Path) -> bool {
    only_admins_replace(file)
        && free_name_on(file, None).is_ok_and(|n| n.is_none())
        && file.parent().is_some_and(is_locked)
}

fn is_locked(path: &Path) -> bool {
    machine::path_sddl(path).is_ok_and(|s| !acl::others_can_write(&s))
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
    n == UPDATE || n == BUSY || programs().iter().any(|p| part(p))
}

/// Held as long as something changes the program's folder.
const BUSY: &str = "setup.lock";

/// Holds the program's folder: two setups at once would write over each other's files. The first one goes on.
pub fn only_one(dir: &Path) -> Result<fs::File, OpError> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::{
        DELETE, FILE_FLAG_DELETE_ON_CLOSE, FILE_GENERIC_WRITE,
    };
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .access_mode(FILE_GENERIC_WRITE.0 | DELETE.0)
        .share_mode(0)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE.0)
        .open(dir.join(BUSY));
    file.map_err(|e| match fsops::io(e) {
        OpError::InUse(_) => OpError::Refused(
            "Residue is being installed or removed already. Let that finish, then try again."
                .into(),
        ),
        e => e,
    })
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
    /// Whether what is installed now may be replaced.
    pub may_replace: &'a dyn Fn() -> Result<(), OpError>,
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

/// What another program could do right after the folder above was looked at. Release builds have
/// none of this either.
fn swap_for_test(dir: &Path) {
    #[cfg(debug_assertions)]
    if let (Some(to), Some(up)) = (std::env::var_os("RESIDUE_SWAP_ABOVE"), dir.parent()) {
        let _ = fs::remove_dir(up);
        let cmd = folder("SystemRoot").unwrap_or_default() + r"\System32\cmd.exe";
        let link = std::process::Command::new(cmd)
            .args(["/c", "mklink", "/J"])
            .args([up.as_os_str(), &to])
            .status();
        assert!(link.is_ok_and(|s| s.success()));
    }
    let _ = dir;
}

/// Installs, or replaces an older version in the same folder. When something fails,
/// everything is as it was before. Only the recorder is no reason to go back: what went
/// wrong with it is returned.
pub fn install(i: &Install, say: Say) -> Result<Option<OpError>, OpError> {
    say(0.05, "Checking the folder…");
    let drive = i.dir.get(..3).unwrap_or_default();
    good_drive(drive)?;
    if is_anothers_entry() {
        return refuse("Another app called Residue is installed. Remove that one first.");
    }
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
    // Held until the end, also while things are put back.
    let links = links()?;
    // The folder itself goes last, once the lock in it is let go of.
    let mut undo_folder = Undo(Vec::new());
    // Let go of after everything else is put back.
    let _busy;
    let mut undo = Undo(Vec::new());
    let dir = Path::new(i.dir);
    let exe = dir.join(exe_name());
    if fsops::present(dir)? {
        is_free(i.dir)?;
        if !machine::is_known(dir) {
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
        undo_folder.add(move || drop(fs::remove_dir(dir)));
    }
    swap_for_test(dir);
    if machine::make_locked(dir)? {
        // Its line in Installed apps comes last. Without this, nobody would know the folder again
        // when the power goes before that.
        machine::remember(dir)?;
        undo_folder.add(move || machine::forget_folder(dir));
    } else if !machine::is_known(dir) {
        return refuse("Residue's own folder was changed by something else.");
    }
    _busy = only_one(dir)?;
    // An empty folder above it can have become a link since. Now that this one is in it, it can't.
    if !safe_above(i.dir) {
        return refuse(format!(
            "Other programs can change the folder above {}.",
            i.dir
        ));
    }
    (i.may_replace)()?;
    fail_for_test("folder")?;

    say(0.15, "Closing Residue…");
    close(i.dir, i.spare, i.stop)?;

    say(0.3, "Copying the program…");
    sweep_now(dir);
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
    machine::forget_folder(dir);

    say(0.9, "Adding Residue to the Start menu…");
    for link in &links {
        let there = fs::read(&link.at).ok();
        let is_new = there.is_none();
        if is_new && !(link.always || i.desktop) || is_anothers(&link.at, &exe) {
            continue;
        }
        undo.add(|| match there {
            Some(b) => drop(fs::write(&link.at, b)),
            None => drop(fs::remove_file(&link.at)),
        });
        match make_link(&link.at, &exe) {
            // It leads to the same place as before, so an update can do without.
            Err(_) if !is_new => {}
            made => made?,
        }
    }
    fail_for_test("links")?;
    undo.0.clear();
    undo_folder.0.clear();
    // Gone at once unless it still runs; then when Windows restarts.
    for old in replaced {
        if old.exists() && fs::remove_file(&old).is_err() {
            fsops::delete_at_restart(&old);
        }
    }
    let wanted = i.record.unwrap_or(records);
    if wanted {
        say(0.95, "Starting the recorder…");
    }
    let trouble = match wanted {
        true => recorder::turn_on(i.dir),
        false if records => recorder::turn_off(false),
        false => {
            recorder::sweep(i.dir);
            Ok(())
        }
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

/// Removes what an earlier update or a power cut left. What still runs stays, and so does
/// everything while a setup is at work there.
pub fn sweep(dir: &Path) {
    if only_one(dir).is_ok() {
        sweep_now(dir);
    }
}

fn sweep_now(dir: &Path) {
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
        (machine::FOLDER_ID, fsops::identity(Path::new(i.dir))?),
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

/// A shortcut for everyone. Its folder is held, so that nobody can lead it elsewhere.
struct Link {
    at: PathBuf,
    always: bool,
    _held: crate::Handle,
}

/// Whether there is a shortcut that starts something else, which is there: that of another app
/// with the same name.
fn is_anothers(link: &Path, exe: &Path) -> bool {
    let Ok([to, ..]) = target_of(link) else {
        return false;
    };
    normalize(&to) != normalize(&exe.to_string_lossy()) && Path::new(&to).exists()
}

/// The shortcuts for everyone. One whose folder is a link or isn't there is left out: a
/// shortcut isn't worth a write in some other place.
fn links() -> Result<Vec<Link>, OpError> {
    let mut all = Vec::new();
    for (f, always) in [("COMMONPROGRAMS", true), ("PUBLICDESKTOP", false)] {
        match folder(f).map(|dir| when_free(|| link_in(Path::new(&dir), always))) {
            Some(Ok(link)) => all.push(link),
            // It holds a shortcut, which must not be forgotten.
            Some(Err(e @ OpError::InUse(_))) => return Err(e),
            _ => {}
        }
    }
    Ok(all)
}

fn link_in(dir: &Path, always: bool) -> Result<Link, OpError> {
    Ok(Link {
        _held: fsops::hold_folder(dir)?,
        at: dir.join(format!("{}.lnk", name())),
        always,
    })
}

fn with_link<T>(
    f: impl FnOnce(&IShellLinkW, &IPersistFile) -> windows::core::Result<T>,
) -> Result<T, OpError> {
    // SAFETY: COM calls on this thread; every string outlives its call.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW =
            residue_winsys::own_rights(|| residue_winsys::create_inbox(&ShellLink))
                .map_err(from_win)?;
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

/// What a shortcut starts: the program, what it is given, and the folder it starts in.
pub(crate) fn target_of(at: &Path) -> Result<[String; 3], OpError> {
    let bytes = residue_winsys::link::bytes_of(at).map_err(fsops::io)?;
    // Windows cuts a longer text off without a word.
    const LONGEST: usize = 0x8000;
    let mut all = [const { Vec::new() }; 3].map(|mut b: Vec<u16>| {
        b.resize(LONGEST, 0);
        b
    });
    let [path, given, dir] = &mut all;
    // SAFETY: COM calls on this thread, with buffers of their own size.
    let read = unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        residue_winsys::link::ask(&bytes, |link| {
            link.GetPath(path, std::ptr::null_mut(), 0)?;
            link.GetArguments(given)?;
            link.GetWorkingDirectory(dir)
        })
    };
    read.map_err(from_win)?;
    let is_cut = |b: &Vec<u16>| b[LONGEST - 2] != 0;
    if all.iter().any(is_cut) {
        return Err(OpError::Io("The shortcut is too long.".into()));
    }
    Ok(all.map(|b| crate::from_wide(&b)))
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

/// The same for one that isn't this program.
pub fn is_another_running_in(dir: &str) -> bool {
    windows_in(dir).iter().any(|p| *p != std::process::id())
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
/// go last, when the programs that run from there have ended. `busy` is from [`only_one`],
/// when the folder is there.
pub fn uninstall(i: &Installed, busy: Option<fs::File>, say: Say) -> Result<(), OpError> {
    say(0.5, "Removing Residue…");
    let exe = i.exe().to_string_lossy().into_owned();
    let dir = Path::new(&i.dir);
    // Before anything goes: without its line in Installed apps nobody could try again.
    let held = match i.is_there() {
        true => Some(when_free(|| fsops::hold_folder(dir))?),
        false => None,
    };
    let links = links()?;
    // Another name first, so that a Residue installed again in the meantime isn't the
    // one that gets deleted.
    let mut undo = Undo(Vec::new());
    let mut renamed = Vec::new();
    if held.is_some() {
        sweep_now(dir);
        for name in programs() {
            let exe = dir.join(name);
            if exe.exists() {
                let old = dir.join(format!("{name}.old-{:x}", nanos()));
                when_free(|| fs::rename(&exe, &old).map_err(fsops::io))?;
                renamed.push(old.clone());
                undo.add(move || drop(fs::rename(old, exe)));
            }
        }
    }
    for link in &links {
        if target_of(&link.at).is_ok_and(|[t, ..]| normalize(&t) == normalize(&exe)) {
            fs::remove_file(&link.at).map_err(fsops::io)?;
        }
    }
    forget_entry()?;
    undo.0.clear();
    say(0.9, "Removing the program…");
    if held.is_none() {
        return Ok(());
    }
    let mut last = renamed;
    last.retain(|old| fs::remove_file(old).is_err());
    // As long as nobody else can install into it.
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let old = is_ours(&e.file_name().to_string_lossy()) && !last.contains(&e.path());
        // The folder for updates was emptied before. What can't go now stays.
        if old && e.file_type().is_ok_and(|t| t.is_file()) {
            last.push(e.path());
        }
    }
    drop((held, busy));
    // Only when it is empty: anything else in it isn't Residue's.
    if last.is_empty() {
        let _ = fs::remove_dir(dir);
        return Ok(());
    }
    for f in &last {
        fsops::delete_at_restart(f);
    }
    fsops::delete_at_restart(dir);
    // Should this not start, they go at the restart.
    let _ = delete_all_when_free(&last, dir);
    Ok(())
}

/// Tries for a few seconds while another program, such as a virus scanner, looks at what was
/// only just written.
fn when_free<T>(what: impl Fn() -> Result<T, OpError>) -> Result<T, OpError> {
    for _ in 0..40 {
        match what() {
            Err(OpError::InUse(_)) => std::thread::sleep(Duration::from_millis(250)),
            done => return done,
        }
    }
    what()
}

fn system32() -> PathBuf {
    Path::new(&folder("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join("System32")
}

/// Starts a program of Windows, without a window, to delete a program as soon as it has
/// ended: a program can't delete its own file. It tries for about ten minutes, with the
/// person's rights. Others can put something else in the file's place, also a link to a
/// folder. PowerShell doesn't go into a folder unless it is told to.
pub fn delete_when_free(file: &Path) -> Result<(), OpError> {
    let file = file.to_string_lossy();
    // Once it is gone the next file with this name is another one.
    let step = "Remove-Item -LiteralPath $env:RESIDUE_FILE -Force -ErrorAction Stop; break";
    let line = format!(
        "-NoLogo -NoProfile -NonInteractive -Command \"for ($n = 0; $n -lt 600; $n++) {{ if (Test-Path -LiteralPath $env:RESIDUE_FILE -PathType Leaf) {{ try {{ {step} }} catch {{ }} Start-Sleep 1 }} }}\""
    );
    let shell = system32().join(r"WindowsPowerShell\v1.0\powershell.exe");
    crate::rights::run_hidden(&shell, &line, &[("RESIDUE_FILE", &*file)])
}

/// The same for what is left in a folder of the administrators, with Residue's own rights,
/// and then the folder. One command prompt does all of it: once the folder is gone, others
/// may make one with its name, and nothing may still be deleting in it.
fn delete_all_when_free(files: &[PathBuf], dir: &Path) -> Result<(), OpError> {
    use std::os::windows::process::CommandExt;
    let system = system32();
    let (cmd, ping) = (system.join("cmd.exe"), system.join("ping.exe"));
    // The paths go in as variables with `!`, which the command prompt fills in last of all,
    // and inside quotes. So no character in them means anything to it. The brackets around
    // `if` end it: without them it also decides about the waiting that follows.
    let names: Vec<String> = (0..files.len().min(20))
        .map(|n| format!("RESIDUE_FILE{n}"))
        .collect();
    let all = |each: &dyn Fn(&String) -> String| names.iter().map(each).collect::<String>();
    let delete = all(&|n| format!("del /f /q \"!{n}!\" >nul 2>nul & "));
    let gone = all(&|n| format!("if not exist \"!{n}!\" "));
    let step = format!(
        "{delete}({gone}(rmdir \"!RESIDUE_DIR!\" >nul 2>nul & exit)) & {} -n 2 127.0.0.1 >nul",
        ping.display()
    );
    let line = format!("/d /e:on /v:on /s /c \"for /l %i in (1,1,600) do @({step})\"");
    std::process::Command::new(cmd)
        .raw_arg(line)
        .envs(names.iter().zip(files))
        .env("RESIDUE_DIR", dir)
        .current_dir(&system)
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn()
        .map(|_| ())
        .map_err(fsops::io)
}

fn own_key() -> String {
    format!(r"SOFTWARE\{}", Channel::current().data_dir_name())
}

/// Every key that Residue makes for everyone. The one that tells its own folders from others
/// goes last.
fn machine_keys() -> [String; 4] {
    ["Lists", "Records", "Seals", "Folders"].map(|k| format!(r"{}\{k}", own_key()))
}

/// Removes Residue's registry keys and, with `forget`, what it made in the administrators'
/// folder. The quarantine has to be empty: the caller asks first what should happen to what
/// is in it. `own_stays` says that this person's own Quarantine isn't emptied.
pub fn forget_machine_part(
    own_stays: bool,
    forget: &dyn Fn(&Path) -> Result<(), OpError>,
) -> Result<(), OpError> {
    let mut left = None;
    if let Some(base) = folder("ProgramData") {
        let dir = Path::new(&base).join(Channel::current().data_dir_name());
        if fsops::present(&dir)? {
            if !machine::is_known(&dir) {
                return refuse("Residue's quarantine folder was changed by something else.");
            }
            forget(&dir)?;
            // It stays with a file that isn't Residue's, and the next one needs it.
            left = Some(dir).filter(|d| machine::is_known(d));
        }
    }
    let (hive, view) = (Hive::LocalMachine, RegView::Native64);
    for key in machine_keys() {
        match regops::snapshot(hive, view, &key) {
            // The names of folders that were deleted for good are of use to every Quarantine.
            Ok(k)
                if k.keys.iter().any(|k| !k.values.is_empty())
                    && key.ends_with("Seals")
                    && machine::others_have_things(own_stays) =>
            {
                for v in &k.values {
                    regops::remove_value(hive, view, &key, &v.name, v)?;
                }
            }
            Ok(k) => regops::remove_key(hive, view, &key, &k)?,
            Err(OpError::Missing) => {}
            Err(e) => return Err(e),
        }
    }
    // Another app with the same name can have its settings next to Residue's.
    let key = own_key();
    if let Ok(k) = regops::snapshot(hive, view, &key) {
        if k.values.is_empty() && k.keys.is_empty() {
            regops::remove_key(hive, view, &key, &k)?;
        }
    }
    left.map_or(Ok(()), |dir| machine::remember(&dir))
}

/// Whether the administrators' part holds something that is of use after Residue is
/// installed again: what tells its own records of apps from others, and recordings that
/// nobody has opened yet.
pub fn has_things_to_keep() -> bool {
    let key = format!(r"SOFTWARE\{}\Records", Channel::current().data_dir_name());
    let seals = regops::key_exists(Hive::LocalMachine, RegView::Native64, &key);
    seals.unwrap_or(true) || recorder::has_notes()
}

/// Whether there is anything for [`forget_machine_part`] to do.
pub fn has_machine_part() -> bool {
    let dir = folder("ProgramData")
        .map(|b| Path::new(&b).join(Channel::current().data_dir_name()))
        .is_some_and(|d| d.exists());
    let is_there = |key: &String| {
        regops::key_exists(Hive::LocalMachine, RegView::Native64, key).unwrap_or(true)
    };
    dir || machine_keys().iter().any(is_there)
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
        assert!(take_names(&dir).is_none());
        fs::remove_file(dir.join("libEGL.dll")).unwrap();
        let taken = take_names(&dir).unwrap();
        for name in GRAPHICS {
            assert!(fs::write(dir.join(name), b"x").is_err());
            assert!(fs::remove_file(dir.join(name)).is_err());
            assert!(fs::rename(dir.join(name), dir.join("other")).is_err());
        }
        drop(taken);
        assert!(!stray_graphics_in(&dir));
        fs::remove_dir_all(&dir).unwrap();
    }

    /// What a shortcut starts can be told far behind.
    #[test]
    fn a_long_shortcut_is_read_whole() {
        let at = std::env::temp_dir().join(format!("residue-long-{}.lnk", std::process::id()));
        let given = format!(r"/c {}C:\ProgramData\Orbit\orbit.exe", " ".repeat(1100));
        let (to, text) = (wide(&at), wide(&given));
        let cmd = wide(r"C:\Windows\System32\cmd.exe");
        // SAFETY: as in `with_link`.
        with_link(|link, file| unsafe {
            link.SetPath(PCWSTR(cmd.as_ptr()))?;
            link.SetArguments(PCWSTR(text.as_ptr()))?;
            file.Save(PCWSTR(to.as_ptr()), true)
        })
        .unwrap();
        let read = target_of(&at);
        fs::remove_file(&at).unwrap();
        assert_eq!(read.unwrap()[1], given);
    }

    /// Someone else can lead a folder for shortcuts elsewhere, before or while setup works.
    #[test]
    fn a_shortcut_goes_only_into_the_folder_itself() {
        let base = std::env::temp_dir().join(format!("residue-links-{}", std::process::id()));
        fs::create_dir_all(base.join("real")).unwrap();
        let base = fs::canonicalize(&base).unwrap();
        let base = PathBuf::from(base.to_str().unwrap().trim_start_matches(r"\\?\"));
        let (real, other) = (base.join("real"), base.join("other"));
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([&other, &real])
            .status();
        assert!(made.unwrap().success());
        assert!(link_in(&other, true).is_err());
        let link = link_in(&real, true).unwrap();
        assert!(fs::rename(&real, base.join("away")).is_err());
        make_link(&link.at, Path::new(r"C:\Windows\explorer.exe")).unwrap();
        let [target, ..] = target_of(&link.at).unwrap();
        assert_eq!(normalize(&target), r"c:\windows\explorer.exe");
        drop(link);
        fs::remove_dir(&other).unwrap();
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn what_is_in_use_for_a_moment_is_tried_again() {
        let left = std::cell::Cell::new(2);
        let busy = || match left.replace(left.get() - 1) {
            1.. => Err(OpError::InUse(Vec::new())),
            _ => Ok(()),
        };
        assert_eq!(when_free(busy), Ok(()));
        let refused = || -> Result<(), _> { Err(OpError::AccessDenied) };
        assert_eq!(when_free(refused), Err(OpError::AccessDenied));
    }

    /// The command prompt reads `%i` and `&` in a name as something else.
    #[test]
    fn a_program_with_an_odd_name_is_deleted_once_it_has_ended() {
        let dir = std::env::temp_dir().join(format!("residue-odd-{}", std::process::id()));
        for admins in [false, true] {
            fs::create_dir_all(&dir).unwrap();
            let file = dir.join("Orbit 50%i & (100%) %TEMP% !TEMP!.exe");
            fs::write(&file, b"x").unwrap();
            let held = Held::open(&file).unwrap();
            match admins {
                true => delete_all_when_free(&[file.clone(), dir.join("other.exe")], &dir),
                false => delete_when_free(&file),
            }
            .unwrap();
            std::thread::sleep(std::time::Duration::from_millis(1500));
            assert!(file.exists());
            drop(held);
            let gone = (0..100).any(|_| {
                std::thread::sleep(std::time::Duration::from_millis(200));
                !file.exists()
            });
            assert!(gone, "{admins}");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    /// Someone who may change the folder can put a link in the place of the program.
    #[test]
    fn a_link_in_the_place_of_a_program_leads_to_no_other_files() {
        let base = std::env::temp_dir().join(format!("residue-swap-{}", std::process::id()));
        let (file, other) = (base.join("Orbit.exe"), base.join("Letters"));
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("letter.txt"), b"x").unwrap();
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([&file, &other])
            .status();
        assert!(made.unwrap().success());
        delete_when_free(&file).unwrap();
        std::thread::sleep(Duration::from_secs(5));
        assert!(other.join("letter.txt").exists());
        fs::remove_dir(&file).unwrap();
        fs::remove_dir_all(&base).unwrap();
    }

    /// Windows lets a program that runs be renamed, so another one can take its name.
    #[test]
    fn another_program_under_the_same_name_is_not_this_one() {
        let me = std::env::current_exe().unwrap();
        assert!(Held::own().is_ok());
        let aside = me.with_extension("aside");
        fs::rename(&me, &aside).unwrap();
        fs::copy(&aside, &me).unwrap();
        let said = Held::own().map(|_| ());
        // Nobody is asked about it either.
        let asked = crate::rights::restart_as_admin("");
        fs::remove_file(&me).unwrap();
        fs::rename(&aside, &me).unwrap();
        assert!(matches!(said, Err(OpError::Refused(_))), "{said:?}");
        assert!(matches!(asked, Err(OpError::Refused(_))), "{asked:?}");
        assert!(Held::own().is_ok());
    }
}
