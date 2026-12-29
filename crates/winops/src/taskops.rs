//! Scheduled tasks, through Task Scheduler itself.

use residue_quarantine::{OpError, Saved};
use windows::core::BSTR;
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS};
use windows::Win32::System::Com::*;
use windows::Win32::System::TaskScheduler::*;
use windows::Win32::System::Variant::VARIANT;

use crate::{code, from_win, machine::Descriptor, regops::changed};

fn plain(b: &BSTR) -> String {
    String::from_utf16_lossy(b)
}

struct Com(bool);
impl Com {
    fn init() -> Self {
        // SAFETY: balanced by the drop below, on the same thread.
        Com(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: only after a successful init.
            unsafe { CoUninitialize() };
        }
    }
}

/// Runs `f` with a connection to Task Scheduler. Everything `f` holds is gone
/// before COM is closed again.
fn with_service<T>(f: impl FnOnce(&ITaskService) -> Result<T, OpError>) -> Result<T, OpError> {
    let _com = Com::init();
    let svc = connect()?;
    let result = f(&svc);
    drop(svc);
    result
}

fn connect() -> Result<ITaskService, OpError> {
    let none = VARIANT::default();
    // SAFETY: COM is initialized by the only caller.
    unsafe {
        let svc: ITaskService =
            residue_winsys::own_rights(|| residue_winsys::create_inbox(&TaskScheduler))
                .map_err(from_win)?;
        svc.Connect(&none, &none, &none, &none).map_err(from_win)?;
        Ok(svc)
    }
}

/// `\Vendor\Updater` as `\Vendor` and `Updater`.
fn split(path: &str) -> Result<(&str, &str), OpError> {
    match path.rsplit_once('\\') {
        Some((up, name)) if path.starts_with('\\') && !name.is_empty() => {
            Ok((if up.is_empty() { "\\" } else { up }, name))
        }
        _ => Err(OpError::Refused("Not a task path.".into())),
    }
}

fn find(svc: &ITaskService, path: &str) -> Result<(ITaskFolder, IRegisteredTask), OpError> {
    let (up, name) = split(path)?;
    // SAFETY: plain COM calls with live strings.
    unsafe {
        let folder = svc.GetFolder(&BSTR::from(up)).map_err(from_win)?;
        let task = folder.GetTask(&BSTR::from(name)).map_err(from_win)?;
        Ok((folder, task))
    }
}

fn logon_type(def: &ITaskDefinition) -> Result<TASK_LOGON_TYPE, OpError> {
    let mut logon = TASK_LOGON_NONE;
    // SAFETY: the out pointer is a live local.
    unsafe { def.Principal().and_then(|p| p.LogonType(&mut logon)) }.map_err(from_win)?;
    Ok(logon)
}

pub(crate) const PASSWORD: &str = "It runs with a saved password, which Residue could not restore.";
const OWNER: &str = "It belongs to another account, so Residue could not restore it.";

fn needs_password(logon: TASK_LOGON_TYPE) -> bool {
    logon == TASK_LOGON_PASSWORD || logon == TASK_LOGON_INTERACTIVE_TOKEN_OR_PASSWORD
}

/// Why [`capture`] would refuse this task every time, also as administrator. One
/// that is only running right now is not meant.
pub fn never_moves(path: &str) -> Result<Option<String>, OpError> {
    with_service(|svc| {
        let (_, task) = find(svc, path)?;
        // SAFETY: plain COM calls.
        let (def, sddl) = unsafe {
            (
                task.Definition().map_err(from_win)?,
                task.GetSecurityDescriptor(7).map_err(from_win)?,
            )
        };
        Ok(if needs_password(logon_type(&def)?) {
            Some(PASSWORD.into())
        } else if !Descriptor::parse(&plain(&sddl))?.an_admin_may_set_owner() {
            Some(OWNER.into())
        } else {
            None
        })
    })
}

pub fn exists(path: &str) -> Result<bool, OpError> {
    with_service(|svc| match find(svc, path) {
        Ok(_) => Ok(true),
        Err(OpError::Missing) => Ok(false),
        Err(e) => Err(e),
    })
}

pub fn capture(path: &str) -> Result<Saved, OpError> {
    with_service(|svc| read(svc, path))
}

/// Windows' text of a task, also of one that can't be moved.
pub(crate) fn xml_of(path: &str) -> Result<String, OpError> {
    with_service(|svc| {
        let (_, task) = find(svc, path)?;
        // SAFETY: a plain COM call.
        Ok(plain(&unsafe { task.Xml() }.map_err(from_win)?))
    })
}

fn read(svc: &ITaskService, path: &str) -> Result<Saved, OpError> {
    let (_, task) = find(svc, path)?;
    // SAFETY: plain COM calls.
    unsafe {
        let def = task.Definition().map_err(from_win)?;
        if needs_password(logon_type(&def)?) {
            return Err(OpError::Refused(PASSWORD.into()));
        }
        if task.State().map_err(from_win)? == TASK_STATE_RUNNING {
            return Err(OpError::Refused("The task is running right now.".into()));
        }
        // Owner, group and permissions.
        let sddl = task.GetSecurityDescriptor(7).map_err(from_win)?;
        // Checked before the move: a task whose owner can't be set again would
        // not come back.
        if !Descriptor::parse(&plain(&sddl))?.may_set_owner() {
            return Err(OpError::Refused(OWNER.into()));
        }
        Ok(Saved::Task {
            xml: plain(&task.Xml().map_err(from_win)?),
            sddl: Some(plain(&sddl)),
        })
    }
}

pub fn remove(path: &str, xml: &str) -> Result<(), OpError> {
    with_service(|svc| delete(svc, path, xml))
}

fn delete(svc: &ITaskService, path: &str, xml: &str) -> Result<(), OpError> {
    let (folder, task) = find(svc, path)?;
    let (_, name) = split(path)?;
    // SAFETY: plain COM calls.
    unsafe {
        if plain(&task.Xml().map_err(from_win)?) != xml {
            return Err(changed());
        }
        folder.DeleteTask(&BSTR::from(name), 0).map_err(from_win)
    }
}

pub fn restore(path: &str, xml: &str, sddl: Option<&str>) -> Result<(), OpError> {
    with_service(|svc| register(svc, path, xml, sddl))
}

/// Makes Windows write the file of a task to disk now. Task Scheduler made it, so this
/// is as much as Residue can do; the registry part is flushed for sure.
pub(crate) fn flush(path: &str) {
    let Some(windows) = crate::account::folder("SystemRoot") else {
        return;
    };
    let file = format!(
        r"{windows}\System32\Tasks\{}",
        path.trim_start_matches('\\')
    );
    if let Ok(f) = std::fs::OpenOptions::new().append(true).open(file) {
        let _ = f.sync_all();
    }
}

/// A descriptor's text from its permissions on.
fn without_owner(sddl: &str) -> Option<&str> {
    sddl.find("D:").map(|i| &sddl[i..])
}

fn register(svc: &ITaskService, path: &str, xml: &str, sddl: Option<&str>) -> Result<(), OpError> {
    match find(svc, path) {
        Ok(_) => return Err(OpError::Exists),
        Err(OpError::Missing) => {}
        Err(e) => return Err(e),
    }
    let (up, name) = split(path)?;
    let none = VARIANT::default();
    // SAFETY: plain COM calls with live strings.
    unsafe {
        let def = svc.NewTask(0).map_err(from_win)?;
        def.SetXmlText(&BSTR::from(xml)).map_err(from_win)?;
        let logon = logon_type(&def)?;
        let folder = match svc.GetFolder(&BSTR::from(up)) {
            Ok(f) => f,
            Err(_) => svc
                .GetFolder(&BSTR::from("\\"))
                .and_then(|r| r.CreateFolder(&BSTR::from(up.trim_start_matches('\\')), &none))
                .map_err(from_win)?,
        };
        // A task that was moved before its owner was checked comes back as this
        // program's own, with its permissions.
        let text = match sddl {
            Some(t) if !Descriptor::parse(t)?.may_set_owner() => without_owner(t),
            t => t,
        };
        let sddl = text.map_or_else(VARIANT::default, VARIANT::from);
        let task = folder
            .RegisterTask(
                &BSTR::from(name),
                &BSTR::from(xml),
                TASK_CREATE.0 | TASK_DONT_ADD_PRINCIPAL_ACE.0,
                &none,
                &none,
                logon,
                &sddl,
            )
            .map_err(|e| match code(&e) {
                c if c == ERROR_ALREADY_EXISTS.0 || c == ERROR_FILE_EXISTS.0 => OpError::Exists,
                _ => from_win(e),
            })?;
        // Task Scheduler prefers the permissions inside the XML, which can be
        // older than the task's real ones. A user who may not set them keeps
        // those from the XML.
        if let Some(text) = text {
            let _ = task.SetSecurityDescriptor(&BSTR::from(text), TASK_DONT_ADD_PRINCIPAL_ACE.0);
        }
        Ok(())
    }
}
