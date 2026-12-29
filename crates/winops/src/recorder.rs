//! The recording service: putting it on this PC, taking it off again, and pausing it
//! while its program is replaced.
//!
//! It gets an account of its own that Windows makes for it, with no password and hardly
//! any rights. What that account may do more than any stranger is given here and taken
//! back here: it may listen to three of Windows' own reports, and write to one folder.

mod reports;
mod service;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use residue_core::channel::Channel;
use residue_quarantine::OpError;
use residue_watch::folder::Folder;
use residue_watch::note::{Health, Stage};
use windows::core::BSTR;
use windows::Win32::Foundation::{VARIANT_BOOL, VARIANT_FALSE, VARIANT_TRUE};
use windows::Win32::NetworkManagement::WindowsFirewall::{INetFwPolicy2, NetFwPolicy2};
use windows::Win32::System::Com::*;

use crate::account::folder;
use crate::{from_win, fsops, machine};

pub use service::State;

fn name() -> &'static str {
    Channel::current().service_name()
}

fn refuse<T>(why: &str) -> Result<T, OpError> {
    Err(OpError::Refused(why.into()))
}

/// The service's folder, or `None` when it isn't the one that Residue made: where there is no
/// Residue yet, any program can make a folder with this name, or a link.
pub fn notes() -> Option<Folder> {
    place().filter(is_ours)
}

fn is_ours(n: &Folder) -> bool {
    let base = n.path().parent();
    base.is_some_and(machine::is_known) && machine::is_real_folder(n.path())
}

fn place() -> Option<Folder> {
    folder("ProgramData").map(|p| Folder::inside(Path::new(&p)))
}

/// Where the service's program lies.
pub fn program_in(dir: &str) -> PathBuf {
    Path::new(dir).join(Channel::current().recorder_name())
}

/// Whether the service is there, and whether it runs. Anyone may ask.
pub fn state() -> State {
    service::state(name())
}

/// What the service says about itself. Only administrators may read that.
pub fn health() -> Option<Health> {
    notes()?.health()
}

/// Puts the service on this PC, or renews one that is there, and starts it. When a new one
/// doesn't work, nothing of it stays.
pub fn turn_on(dir: &str) -> Result<(), OpError> {
    let program = program_in(dir);
    let above = crate::own::is_safe_above(dir).unwrap_or(false);
    if !above || !machine::is_known(Path::new(dir)) || !program.is_file() {
        return refuse("The recorder is missing. Install Residue again.");
    }
    let new = state() == State::Off;
    if !new {
        pause()?;
    }
    let done = put_on(&program);
    if done.is_err() && new {
        let _ = turn_off(false);
    }
    done
}

fn put_on(program: &Path) -> Result<(), OpError> {
    service::set_up(name(), program)?;
    let account = service::account_sid(name())?;
    prepare_folder(&account)?;
    reports::allow(&account)?;
    // Not every PC uses Windows' firewall, and the service has no code for the internet.
    let _ = keep_offline(program, true);
    start()
}

/// Takes the service off this PC. Recordings that Residue hasn't picked up yet stay,
/// unless `all`.
pub fn turn_off(all: bool) -> Result<(), OpError> {
    // Known only as long as the service is there. Its account's name never changes.
    let account = service::account_sid(name()).ok();
    let program = service::program(name());
    match pause() {
        Ok(_) | Err(OpError::Missing) => {}
        Err(e) => return Err(e),
    }
    reports::forbid(account.as_deref())?;
    if let Some(program) = &program {
        // Windows finds its rules by the program only.
        let _ = keep_offline(program, false);
    }
    match service::delete(name()) {
        Ok(()) | Err(OpError::Missing) => {}
        Err(e) => return Err(e),
    }
    // Only a folder of Windows'.
    let _ = service::delete_profile(name(), account.as_deref());
    let Some(notes) = notes() else {
        return Ok(());
    };
    // One that can't be read now can be a finished one.
    let ids = notes.ids();
    let (finished, rest): (Vec<_>, Vec<_>) = ids.into_iter().partition(|id| {
        let n = notes.look(id);
        n.is_err() || n.is_ok_and(|n| n.is_some_and(|n| n.stage == Stage::Done))
    });
    if all || finished.is_empty() {
        return fsops::delete_tree(notes.path());
    }
    for id in rest {
        let _ = notes.drop_note(&id);
    }
    Ok(())
}

/// Whether something recorded waits for the person it is for.
pub fn has_notes() -> bool {
    notes().is_some()
}

/// Removes what a service that is gone left: its rules in Windows' firewall and the folder
/// of its account. Up to December 2026 Residue left both.
pub fn sweep(dir: &str) {
    if state() == State::Off && service::has_profile(name()) {
        let _ = keep_offline(&program_in(dir), false);
        service::sweep_profile(name());
    }
}

/// Stops the service, if it runs. Returns whether it did.
pub fn pause() -> Result<bool, OpError> {
    service::stop(name())
}

/// Starts the service, and waits until it says that it listens.
pub fn start() -> Result<(), OpError> {
    let Some(notes) = notes() else {
        return Err(OpError::Missing);
    };
    // What it said the last time.
    let _ = notes.drop_health();
    service::start(name())?;
    let since = Instant::now();
    while since.elapsed() < Duration::from_secs(20) {
        let health = notes.health().unwrap_or_default();
        if health.listens_since.is_some() {
            return Ok(());
        }
        if let Some(code) = health.trouble {
            return Err(OpError::Io(format!(
                "The recorder can't listen. {}",
                std::io::Error::from_raw_os_error(code)
            )));
        }
        if state() != (State::On { runs: true }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    refuse("The recorder doesn't start.")
}

/// The folder it writes to, inside Residue's locked one. People have no business in it:
/// it says what was installed, also by others. The service may add and change files, but
/// not the folder itself.
fn prepare_folder(account: &str) -> Result<(), OpError> {
    let notes = place().ok_or(OpError::Missing)?;
    let base = notes.path().parent().ok_or(OpError::Missing)?;
    machine::lock_down(base)?;
    machine::make_private(notes.path(), &rights_for(account))?;
    // Windows makes a link only of an empty folder, and the service can't delete this one.
    // So it can't lead Residue, which reads and deletes notes here, to other files.
    machine::make_private(&notes.path().join("keep"), machine::ADMINS)
}

fn rights_for(account: &str) -> String {
    // List it, go through it and add files to it; read, change and delete the files.
    format!(
        "O:BAG:BAD:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;;0x1200ab;;;{account})(A;OIIO;0x1301bf;;;{account})"
    )
}

/// Tells Windows' firewall to let nothing of the service through, or takes that back.
fn keep_offline(program: &Path, on: bool) -> Result<(), OpError> {
    let yes = |b: bool| -> VARIANT_BOOL {
        if b {
            VARIANT_TRUE
        } else {
            VARIANT_FALSE
        }
    };
    let program = BSTR::from(&*program.to_string_lossy());
    // SAFETY: COM calls on this thread with live strings.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let policy: INetFwPolicy2 =
            residue_winsys::create_inbox(&NetFwPolicy2).map_err(from_win)?;
        let rules = policy.ServiceRestriction().map_err(from_win)?;
        rules
            .RestrictService(&BSTR::from(name()), &program, yes(on), yes(on))
            .map_err(from_win)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Anyone can make this folder on a PC where Residue has made none yet.
    #[test]
    fn a_folder_of_someone_else_is_not_the_services() {
        let base = std::env::temp_dir().join(format!("residue-notes-{}", std::process::id()));
        let notes = Folder::inside(&base);
        std::fs::create_dir_all(notes.path()).unwrap();
        assert!(!is_ours(&notes));
        std::fs::remove_dir_all(&base).unwrap();
    }
}
