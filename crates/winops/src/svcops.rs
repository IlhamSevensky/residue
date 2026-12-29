//! Services, through the service control manager, never by editing its database.

use residue_core::{Hive, RegView};
use residue_quarantine::{OpError, Saved, ServiceSnapshot};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    ERROR_DUPLICATE_SERVICE_NAME, ERROR_SERVICE_DOES_NOT_EXIST, ERROR_SERVICE_EXISTS,
    ERROR_SERVICE_MARKED_FOR_DELETE, WIN32_ERROR,
};
use windows::Win32::Security::{DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR};
use windows::Win32::Storage::FileSystem::{DELETE, READ_CONTROL, WRITE_DAC};
use windows::Win32::System::Services::*;

use crate::machine::{sddl_of, Descriptor};
use crate::regops::{self, changed, complete_key, snapshot};
use crate::{code, from_win, wide};

/// A handle of a service, or of Windows' list of them.
pub(crate) struct Sc(pub SC_HANDLE);
impl Drop for Sc {
    fn drop(&mut self) {
        // SAFETY: the handle is ours and still open.
        let _ = unsafe { CloseServiceHandle(self.0) };
    }
}

pub(crate) fn err(e: windows::core::Error) -> OpError {
    match WIN32_ERROR(code(&e)) {
        ERROR_SERVICE_DOES_NOT_EXIST => OpError::Missing,
        ERROR_SERVICE_EXISTS | ERROR_DUPLICATE_SERVICE_NAME => OpError::Exists,
        ERROR_SERVICE_MARKED_FOR_DELETE => OpError::Refused(
            "Windows finishes removing this service after a restart. Restart, then try again."
                .into(),
        ),
        _ => from_win(e),
    }
}

pub(crate) fn manager(access: u32) -> Result<Sc, OpError> {
    // SAFETY: null names mean this PC and its active database.
    unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), access) }
        .map(Sc)
        .map_err(err)
}

pub(crate) fn open(name: &str, access: u32) -> Result<Sc, OpError> {
    let scm = manager(SC_MANAGER_CONNECT)?;
    let w = wide(name);
    // SAFETY: `w` is zero-terminated and outlives the call.
    unsafe { OpenServiceW(scm.0, PCWSTR(w.as_ptr()), access) }
        .map(Sc)
        .map_err(err)
}

fn key_path(name: &str) -> String {
    format!(r"SYSTEM\CurrentControlSet\Services\{name}")
}

pub fn exists(name: &str) -> Result<bool, OpError> {
    match open(name, SERVICE_QUERY_CONFIG) {
        Ok(_) => Ok(!is_going(name)),
        Err(OpError::Missing) => Ok(false),
        Err(e) => Err(e),
    }
}

/// Whether the service was deleted and only stays until the programs that look at it are
/// closed, or until a restart. Until then it still looks like any other.
pub(crate) fn is_going(name: &str) -> bool {
    let (hive, view) = (Hive::LocalMachine, RegView::Native64);
    crate::regops::read_value(hive, view, &key_path(name), "DeleteFlag").is_ok()
}

/// Accounts Windows can use again without a password.
fn builtin_account(account: &str) -> bool {
    let a = account.to_lowercase();
    a.is_empty()
        || [
            "localsystem",
            r".\localsystem",
            r"nt authority\system",
            r"nt authority\localservice",
            r"nt authority\local service",
            r"nt authority\networkservice",
            r"nt authority\network service",
        ]
        .contains(&a.as_str())
        || a.starts_with(r"nt service\")
}

/// Why a service with this account and type is refused every time.
fn always_refused(account: &str, service_type: u32) -> Option<&'static str> {
    if !builtin_account(account) {
        Some(crate::taskops::PASSWORD)
    } else if service_type & 0x40 != 0 {
        // Per-user services are made by Windows from a template at each sign-in.
        Some("Windows manages this service per user.")
    } else {
        None
    }
}

/// Why [`capture`] would refuse this service every time. One that is only running
/// right now is not meant.
pub fn never_moves(name: &str) -> Result<Option<String>, OpError> {
    let s = open(name, SERVICE_QUERY_CONFIG)?;
    // SAFETY: as in `read`.
    unsafe {
        let mut need = 0u32;
        let _ = QueryServiceConfigW(s.0, None, 0, &mut need);
        let mut buf = vec![0u64; (need as usize).div_ceil(8)];
        let cfg = buf.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>();
        QueryServiceConfigW(s.0, Some(cfg), need, &mut need).map_err(err)?;
        let cfg = &*cfg;
        let why = always_refused(&text(cfg.lpServiceStartName), cfg.dwServiceType.0);
        Ok(why.map(String::from))
    }
}

pub fn capture(name: &str) -> Result<Saved, OpError> {
    read(name).map(|s| Saved::Service {
        service: Box::new(s),
    })
}

fn read(name: &str) -> Result<ServiceSnapshot, OpError> {
    let s = open(
        name,
        SERVICE_QUERY_CONFIG | SERVICE_QUERY_STATUS | READ_CONTROL.0,
    )?;
    let mut status = SERVICE_STATUS::default();
    // SAFETY: the out pointer is a live local.
    unsafe { QueryServiceStatus(s.0, &mut status) }.map_err(err)?;
    if status.dwCurrentState != SERVICE_STOPPED {
        return Err(OpError::Refused("The service is running.".into()));
    }
    // SAFETY: each query is asked for its size first, then given a buffer of that
    // size; the strings inside point into that buffer, which is still alive.
    unsafe {
        let mut need = 0u32;
        let _ = QueryServiceConfigW(s.0, None, 0, &mut need);
        let mut buf = vec![0u64; (need as usize).div_ceil(8)];
        let cfg = buf.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>();
        QueryServiceConfigW(s.0, Some(cfg), need, &mut need).map_err(err)?;
        let cfg = &*cfg;
        let account = text(cfg.lpServiceStartName);
        if let Some(why) = always_refused(&account, cfg.dwServiceType.0) {
            return Err(OpError::Refused(why.into()));
        }
        let description = query2(&s, SERVICE_CONFIG_DESCRIPTION, |b| {
            text((*b.cast::<SERVICE_DESCRIPTIONW>()).lpDescription)
        })?;
        let delayed = query2(&s, SERVICE_CONFIG_DELAYED_AUTO_START_INFO, |b| {
            (*b.cast::<SERVICE_DELAYED_AUTO_START_INFO>())
                .fDelayedAutostart
                .as_bool()
        });
        Ok(ServiceSnapshot {
            name: name.to_string(),
            display_name: text(cfg.lpDisplayName),
            service_type: cfg.dwServiceType.0,
            start_type: cfg.dwStartType.0,
            error_control: cfg.dwErrorControl.0,
            image_path: text(cfg.lpBinaryPathName),
            load_order_group: text(cfg.lpLoadOrderGroup),
            dependencies: multi(cfg.lpDependencies),
            account,
            description,
            // Drivers have no such setting.
            delayed_auto_start: delayed.unwrap_or(false),
            sddl: Some(security(&s)?),
            key: snapshot(Hive::LocalMachine, RegView::Native64, &key_path(name))?,
        })
    }
}

unsafe fn text(p: PWSTR) -> String {
    if p.is_null() {
        String::new()
    } else {
        // SAFETY: the caller vouches for the text.
        String::from_utf16_lossy(unsafe { p.as_wide() })
    }
}

/// A list of strings that ends with an empty one.
unsafe fn multi(p: PWSTR) -> Vec<String> {
    let mut out = Vec::new();
    let mut p = p;
    while !p.is_null() {
        // SAFETY: the caller vouches for the list; `p` is at the start of one of its texts.
        let s = unsafe { text(p) };
        if s.is_empty() {
            break;
        }
        // SAFETY: each text ends with a zero, and the list goes on after it.
        p = PWSTR(unsafe { p.0.add(p.as_wide().len() + 1) });
        out.push(s);
    }
    out
}

unsafe fn query2<T>(
    s: &Sc,
    what: SERVICE_CONFIG,
    get: impl FnOnce(*const u8) -> T,
) -> Result<T, OpError> {
    let mut need = 0u32;
    // SAFETY: asked for the size first, then given a buffer of that size.
    unsafe {
        let _ = QueryServiceConfig2W(s.0, what, None, &mut need);
        // At least big enough for the struct that `get` reads, and aligned for it.
        let mut buf = vec![0u64; (need as usize).div_ceil(8) + 2];
        let bytes = std::slice::from_raw_parts_mut(buf.as_mut_ptr().cast::<u8>(), buf.len() * 8);
        QueryServiceConfig2W(s.0, what, Some(bytes), &mut need).map_err(err)?;
        Ok(get(buf.as_ptr().cast()))
    }
}

fn security(s: &Sc) -> Result<String, OpError> {
    let what = DACL_SECURITY_INFORMATION;
    let mut need = 0u32;
    // SAFETY: asked for the size first, then given a buffer of that size.
    unsafe {
        let mut small = [0u64; 1];
        let sd = PSECURITY_DESCRIPTOR(small.as_mut_ptr().cast());
        let _ = QueryServiceObjectSecurity(s.0, what.0, Some(sd), 0, &mut need);
        let mut buf = vec![0u64; (need as usize).div_ceil(8)];
        let sd = PSECURITY_DESCRIPTOR(buf.as_mut_ptr().cast());
        QueryServiceObjectSecurity(s.0, what.0, Some(sd), need, &mut need).map_err(err)?;
        sddl_of(sd, what)
    }
}

/// Removes the service entry, if it is still what was saved and not running.
pub fn remove(name: &str, saved: &ServiceSnapshot) -> Result<(), OpError> {
    let now = read(name)?;
    let same = ServiceSnapshot {
        key: saved.key.clone(),
        ..now.clone()
    } == *saved
        && now.key.same_content(&saved.key);
    if !same {
        return Err(changed());
    }
    let s = open(name, DELETE.0)?;
    // SAFETY: the handle has the right to delete.
    unsafe { DeleteService(s.0) }.map_err(err)?;
    // After a power cut it could be there again, and the folder of its program gone.
    let _ = regops::flush(
        Hive::LocalMachine,
        RegView::Native64,
        r"SYSTEM\CurrentControlSet\Services",
    );
    Ok(())
}

/// Makes the service again. With `fill`, one that is half there is completed; one that
/// is different is [`OpError::Exists`].
pub fn restore(saved: &ServiceSnapshot, fill: bool) -> Result<(), OpError> {
    if !builtin_account(&saved.account) {
        return Err(OpError::Refused(
            "Its account needs a password, so it can't be restored.".into(),
        ));
    }
    if fill && exists(&saved.name)? {
        let now = read(&saved.name)?;
        let same = now.image_path == saved.image_path
            && now.service_type == saved.service_type
            && now.start_type == saved.start_type
            && now.account == saved.account;
        if !same {
            return Err(OpError::Exists);
        }
        let rights = SERVICE_CHANGE_CONFIG | SERVICE_START | READ_CONTROL.0 | WRITE_DAC.0;
        return finish(&open(&saved.name, rights)?, saved);
    }
    let scm = manager(SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE)?;
    let opt = |s: &str| (!s.is_empty()).then(|| wide(s));
    let ptr = |w: &Option<Vec<u16>>| w.as_ref().map_or(PCWSTR::null(), |w| PCWSTR(w.as_ptr()));
    let name = wide(&saved.name);
    let display = opt(&saved.display_name);
    let image = opt(&saved.image_path);
    let group = opt(&saved.load_order_group);
    let account = opt(&saved.account);
    let mut deps: Vec<u16> = saved.dependencies.iter().flat_map(wide).collect();
    let deps = (!deps.is_empty()).then(|| {
        deps.push(0);
        deps
    });
    // SAFETY: every string is zero-terminated (the list twice) and outlives the call.
    let s = unsafe {
        CreateServiceW(
            scm.0,
            PCWSTR(name.as_ptr()),
            ptr(&display),
            SERVICE_CHANGE_CONFIG | SERVICE_START | READ_CONTROL.0 | WRITE_DAC.0 | DELETE.0,
            ENUM_SERVICE_TYPE(saved.service_type),
            SERVICE_START_TYPE(saved.start_type),
            SERVICE_ERROR(saved.error_control),
            ptr(&image),
            ptr(&group),
            None,
            ptr(&deps),
            ptr(&account),
            PCWSTR::null(),
        )
    }
    .map(Sc)
    .map_err(err)?;
    let rest = finish(&s, saved);
    if rest.is_err() {
        // Not all of it came back: take it away again, so it can be tried again.
        // SAFETY: the handle was opened with the right to delete.
        let _ = unsafe { DeleteService(s.0) };
    }
    rest
}

fn finish(s: &Sc, saved: &ServiceSnapshot) -> Result<(), OpError> {
    if !saved.description.is_empty() {
        let mut d = wide(&saved.description);
        let info = SERVICE_DESCRIPTIONW {
            lpDescription: PWSTR(d.as_mut_ptr()),
        };
        // SAFETY: the struct matches the level that is asked for.
        unsafe {
            ChangeServiceConfig2W(
                s.0,
                SERVICE_CONFIG_DESCRIPTION,
                Some((&raw const info).cast()),
            )
        }
        .map_err(err)?;
    }
    if saved.delayed_auto_start {
        let info = SERVICE_DELAYED_AUTO_START_INFO {
            fDelayedAutostart: true.into(),
        };
        // SAFETY: as above.
        unsafe {
            ChangeServiceConfig2W(
                s.0,
                SERVICE_CONFIG_DELAYED_AUTO_START_INFO,
                Some((&raw const info).cast()),
            )
        }
        .map_err(err)?;
    }
    // Everything else an installer may have put there: Parameters, recovery
    // actions, triggers. Security goes through Windows; Enum is made by it.
    complete_key(
        Hive::LocalMachine,
        &key_path(&saved.name),
        &saved.key,
        &["Security", "Enum"],
    )?;
    if let Some(sddl) = &saved.sddl {
        let d = Descriptor::parse(sddl)?;
        // SAFETY: the descriptor lives until the end of this block.
        unsafe { SetServiceObjectSecurity(s.0, DACL_SECURITY_INFORMATION, d.as_ptr()) }
            .map_err(err)?;
    }
    Ok(())
}
