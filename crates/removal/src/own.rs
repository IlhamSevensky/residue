//! Residue itself: installing, updating and removing it.
//!
//! The window runs with the person's own rights where it can; what needs an
//! administrator goes through the same helper as a removal, which checks everything
//! again for itself.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use residue_core::channel::{self, Channel};
use residue_core::release::{self, Newest, Version};
use residue_quarantine::{valid_batch, OpError, Scope};
use residue_winops::account::with_usual_rights;
use residue_winops::own::{self, delete_when_free, Held as HeldFile};
pub use residue_winops::own::{
    another_is_open, free_space, has_machine_part, has_stray_graphics, installed, is_running_in,
    load_from_windows, mark_open, place_in, start_safely, usual_place, Installed, Open, Place,
};
pub use residue_winops::recorder::State;
pub use residue_winops::rights::{
    can_ask, open, open_program, restart_as_admin, run_if_opening, start_again,
};
use residue_winops::{fsops, net, recorder};

use crate::engine::{data_dir, Engine};
use crate::message::*;
use crate::view::Entry;

fn refuse<T>(why: impl Into<String>) -> Result<T, OpError> {
    Err(OpError::Refused(why.into()))
}

/// Removes what an earlier update of an installed Residue left behind.
pub fn tidy_up() {
    if let Some(i) = installed().filter(|i| i.is_this()) {
        own::sweep(Path::new(&i.dir));
        recorder::sweep(&i.dir);
    }
}

/// What this program file is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// It installs Residue.
    Setup,
    Installed,
    Portable,
}

pub fn role() -> Role {
    if HeldFile::own().is_ok_and(|mut f| f.is_setup()) {
        Role::Setup
    } else if installed().is_some_and(|i| i.is_this()) {
        Role::Installed
    } else {
        Role::Portable
    }
}

/// What was chosen in setup.
#[derive(Debug, Clone, Copy)]
pub struct Wanted<'a> {
    pub dir: &'a str,
    pub desktop: bool,
    /// Whether apps are recorded on their own from now on. `None` leaves it as it is.
    pub record: Option<bool>,
}

/// Installs from this setup file, asking for an administrator when needed. When only the
/// recorder doesn't work, Residue is installed and the reason is returned.
pub fn install(wanted: &Wanted, watch: &dyn Watch) -> Result<Option<OpError>, OpError> {
    // Held until the end: the helper copies the very file that was looked at here.
    let mut me = HeldFile::own()?;
    let sha256 = release::hex(&release::sha256(&me.bytes()?));
    let job = Job::Install {
        dir: wanted.dir.to_string(),
        desktop: wanted.desktop,
        record: wanted.record,
        sha256,
    };
    let engine = Engine::new();
    knows_quarantine(&engine.list())?;
    engine.run(Scope::Machine, job, watch).map(|r| r.aside)
}

/// Quarantine outlives the program, so an older setup can meet records of a newer one.
fn knows_quarantine(held: &[Entry]) -> Result<(), OpError> {
    let newer = |e: &Entry| matches!(e, Entry::Damaged { newer: true, .. });
    if held.iter().any(newer) {
        return refuse(
            "Quarantine holds items from a newer version of Residue. Install that version, so they can be restored.",
        );
    }
    Ok(())
}

/// The administrator's part of [`install`]. `spare` are programs that may stay open.
pub(crate) fn install_here(
    wanted: &Wanted,
    sha256: Option<&str>,
    spare: &[u32],
    watch: &dyn Watch,
) -> Result<Option<OpError>, OpError> {
    let mut me = HeldFile::own()?;
    let setup = me.bytes()?;
    if sha256.is_some_and(|s| s != release::hex(&release::sha256(&setup))) {
        return refuse("The setup file was changed. Download it again.");
    }
    // The helper may run as another account, so [`install`] has looked already.
    knows_quarantine(&Engine::new().list())?;
    let programs = own::programs_of(&setup)?;
    let there = installed().filter(Installed::is_there);
    if let Some(i) = &there {
        no_older(&i.version)?;
    }
    // An installed Residue stays where it is.
    let dir = match there {
        Some(i) => i.dir,
        None => own::place_in(wanted.dir).and_then(|p| match p.note {
            Some(why) => refuse(why),
            None => Ok(p.dir),
        })?,
    };
    own::install(
        &own::Install {
            dir: &dir,
            programs,
            version: &channel::version(),
            desktop: wanted.desktop,
            record: wanted.record,
            spare,
            stop: &|| watch.stop(),
        },
        &|done, what| watch.share(done, what),
    )
}

/// Whether apps are recorded on their own on this PC.
pub fn records_apps() -> State {
    recorder::state()
}

/// Switches that on or off, asking for an administrator when needed.
pub fn record_apps(on: bool, watch: &dyn Watch) -> Result<(), OpError> {
    let job = Job::Record { on };
    Engine::new().run(Scope::Machine, job, watch).map(|_| ())
}

/// The administrator's part of [`record_apps`].
pub(crate) fn record_apps_here(on: bool) -> Result<(), OpError> {
    if !on {
        return recorder::turn_off(false);
    }
    // The service runs all day, so its program has to lie where nobody can change it.
    match installed().filter(|i| i.is_this() && i.is_there()) {
        Some(i) => recorder::turn_on(&i.dir),
        None => refuse("Only an installed Residue can record apps on its own."),
    }
}

/// An older Residue may not understand what a newer one kept.
pub fn no_older(installed: &str) -> Result<(), OpError> {
    match Version::parse(installed) {
        Some(v) if v > Version::current() => refuse(format!(
            "A newer version of Residue ({v}) is already installed. To go back to {}, uninstall that one first.",
            Version::current()
        )),
        _ => Ok(()),
    }
}

/// Whether this build looks for new versions at all. Staging builds have no releases;
/// a test gives them an address of its own.
pub fn can_update() -> bool {
    Channel::current() == Channel::Prod || test_feed().is_some()
}

fn test_feed() -> Option<String> {
    (Channel::current() == Channel::Staging)
        .then(|| std::env::var("RESIDUE_TEST_FEED").ok())
        .flatten()
}

/// Whether this is `http://127.0.0.1:<port>`, and nothing more.
fn is_this_pc(feed: &str) -> bool {
    feed.strip_prefix("http://127.0.0.1:")
        .is_some_and(|port| port.parse::<u16>().is_ok())
}

fn look_at(feed: Option<&str>) -> Result<Option<Newest>, OpError> {
    let feed = feed.filter(|_| Channel::current() == Channel::Staging);
    if feed.is_some_and(|f| !is_this_pc(f)) {
        return refuse("A test can only ask this PC itself.");
    }
    let (url, base) = match feed {
        Some(f) => (format!("{f}/latest"), f),
        None if Channel::current() == Channel::Prod => {
            (release::FEED.to_string(), release::PROJECT)
        }
        None => return refuse("Staging builds don't look for new versions."),
    };
    match net::get(&url, "application/vnd.github+json", 2 << 20, &|_| true) {
        Ok(b) => release::read(&String::from_utf8_lossy(&b), base)
            .map(Some)
            .map_err(|why| OpError::Refused(format!("GitHub gave {why}."))),
        Err(net::NetError::NotFound) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Asks GitHub for the newest release. `None` when there is none yet.
pub fn look() -> Result<Option<Newest>, OpError> {
    look_at(test_feed().as_deref())
}

/// What a new version says is new, as its `whats-new.json`.
pub fn news_of(n: &Newest) -> Result<String, OpError> {
    let Some(d) = &n.news else {
        return refuse("This version doesn't say what is new.");
    };
    let bytes = net::get(&d.url, "application/octet-stream", 256 * 1024, &|_| true)?;
    if release::hex(&release::sha256(&bytes)) != d.sha256 {
        return refuse("The file from GitHub is not the expected one.");
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Updates the installed Residue. Afterwards the new program is in place; this one
/// runs on until it is closed.
pub fn update(watch: &dyn Watch) -> Result<(), OpError> {
    let job = Job::Update {
        feed: test_feed(),
        from: std::process::id(),
    };
    Engine::new().run(Scope::Machine, job, watch).map(|_| ())
}

/// The administrator's part: it looks for itself what is newest and downloads it to a
/// folder that only administrators can change, so nothing the asking program says
/// decides what gets installed.
pub(crate) fn update_here(feed: Option<&str>, from: u32, watch: &dyn Watch) -> Result<(), OpError> {
    let Some(here) = installed().filter(|i| i.is_this() && i.is_there()) else {
        return refuse("Only an installed Residue can update itself.");
    };
    watch.share(0.02, "Looking for the newest version…");
    let newest = look_at(feed)?.filter(|n| n.version > Version::current());
    let Some(newest) = newest else {
        return refuse("You have the newest version.");
    };
    let Some(file) = &newest.setup else {
        return refuse("This version can't be installed from here. Download it from its page.");
    };
    let setup = net::get(&file.url, "application/octet-stream", file.size, &|n| {
        let done = n as f32 / file.size as f32;
        watch.share(0.05 + 0.65 * done, "Downloading the new version…");
        !watch.stop()
    })?;
    let wrong = "The download is not the file that GitHub has. Nothing was changed. Try again.";
    if setup.len() as u64 != file.size || release::hex(&release::sha256(&setup)) != file.sha256 {
        return refuse(wrong);
    }
    if own::programs_of(&setup).is_err() {
        return refuse(wrong);
    }
    let folder = Path::new(&here.dir).join(own::UPDATE);
    fsops::delete_tree(&folder)?;
    let done = run_setup(&folder, &newest, &setup, from, watch);
    // The setup has ended, so nothing holds it any more.
    let _ = fsops::delete_tree(&folder);
    done
}

/// The new version's own setup does the rest: it knows best what it needs.
fn run_setup(
    folder: &Path,
    newest: &Newest,
    setup: &[u8],
    from: u32,
    watch: &dyn Watch,
) -> Result<(), OpError> {
    use std::os::windows::process::CommandExt;
    let io = |e: std::io::Error| OpError::Io(e.to_string());
    fs::create_dir(folder).map_err(io)?;
    let exe = folder.join(release::setup_name(newest.version));
    fs::write(&exe, setup).map_err(io)?;
    watch.share(0.75, "Installing the new version…");
    let said = folder.join("result.txt");
    let ended = std::process::Command::new(&exe)
        .args([
            "--quiet",
            "--spare",
            &format!("{from},{}", std::process::id()),
        ])
        .arg("--result")
        .arg(&said)
        .current_dir(folder)
        // This is an administrator already, also when a test asked for the helper.
        .env_remove("RESIDUE_USE_HELPER")
        .creation_flags(0x0800_0000)
        .status()
        .map_err(io)?;
    if ended.success() {
        watch.share(1.0, "Done");
        return Ok(());
    }
    let why = fs::read_to_string(&said).unwrap_or_default();
    refuse(match why.trim() {
        "" => "The new version couldn't be installed. Nothing was changed.",
        why => why,
    })
}

/// What Quarantine holds, for the question before Residue goes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Holding {
    pub items: usize,
    pub removals: usize,
    pub bytes: u64,
}

pub fn holding() -> Holding {
    let mut h = Holding::default();
    for e in Engine::new().list() {
        h.removals += 1;
        match e {
            Entry::Removal(r) => {
                h.items += r.held().count();
                h.bytes += r.records.iter().map(|m| m.held_bytes()).sum::<u64>();
            }
            Entry::Damaged { .. } => h.items += 1,
        }
    }
    h
}

/// Removes Residue: its program when it is installed, and what it keeps unless `keep`.
/// The program file of a portable Residue is left to the caller, because it runs.
pub fn uninstall(role: Role, held: Held, keep: bool, watch: &dyn Watch) -> Result<(), OpError> {
    let engine = Engine::new();
    // A portable copy next to an installed Residue shares everything with it.
    if role == Role::Portable && installed().is_some() {
        return Ok(());
    }
    if !engine.is_own_account() {
        return refuse("Residue runs as another account now, so it can't reach what it keeps for you. Open it from your own account.");
    }
    if held == Held::Empty && holding() != Holding::default() {
        return refuse("Quarantine isn't empty any more. Try again.");
    }
    if held == Held::Restore {
        watch.share(0.05, "Restoring your items…");
        settle_store(&engine, Scope::User, Held::Restore, watch)?;
    }
    // Data first and the program last, so that an uninstall that was cut off can be
    // started again from where it is.
    let ours = || forget_own_part(&engine, held, keep, watch);
    if role != Role::Installed && !has_machine_part() {
        return ours();
    }
    let job = Job::Uninstall {
        held,
        program: role == Role::Installed,
        from: std::process::id(),
    };
    engine
        .run(Scope::Machine, job, &WithOwnPart { watch, ours: &ours })
        .map(|_| ())
}

/// Follows a job, and does this account's part when the job is ready for it.
struct WithOwnPart<'a> {
    watch: &'a dyn Watch,
    ours: &'a dyn Fn() -> Result<(), OpError>,
}

impl Watch for WithOwnPart<'_> {
    fn phase(&self, p: Phase) {
        self.watch.phase(p);
    }
    fn share(&self, done: f32, what: &str) {
        self.watch.share(done, what);
    }
    fn before_last(&self) -> Result<(), OpError> {
        (self.ours)()
    }
}

/// Removes what Residue keeps in this account's own folders.
fn forget_own_part(
    engine: &Engine,
    held: Held,
    keep: bool,
    watch: &dyn Watch,
) -> Result<(), OpError> {
    if another_is_open() {
        return refuse("Another Residue is open. Close it, then try again.");
    }
    if held == Held::Delete {
        settle_store(engine, Scope::User, Held::Delete, watch)?;
    }
    if held == Held::Stay {
        return Ok(());
    }
    watch.share(0.6, "Removing what Residue keeps…");
    let Some(dir) = data_dir() else { return Ok(()) };
    if !entries(engine, Scope::User).is_empty() {
        return refuse("Something is still in Quarantine, so Residue keeps it.");
    }
    if !keep {
        // This window's own file is in there.
        crate::session::end();
    }
    with_usual_rights(|| forget_data(&dir, keep))
}

/// Files that Residue keeps in its folder. Those next to them, such as `.bak`, begin the
/// same.
const OWN_FILES: [&str; 5] = [
    "history.json",
    "ignored.json",
    "news-seen.txt",
    "open.lock",
    residue_core::settings::FILE,
];

/// Folders that hold nothing but Residue's own files.
const OWN_FOLDERS: [&str; 3] = ["reports", "apps", "recording"];

const QUARANTINE: &str = "quarantine";

/// Deletes what Residue made in `dir`, or only the quarantine. Anything else, such as a
/// copy that the person saved there, stays with the folders around it.
fn forget_data(dir: &Path, only_quarantine: bool) -> Result<(), OpError> {
    clear(&dir.join(QUARANTINE), |name, is_dir| match is_dir {
        true => valid_batch(name),
        false => name == "spare" || name == "busy.lock",
    })?;
    if only_quarantine {
        return Ok(());
    }
    for folder in OWN_FOLDERS {
        clear(&dir.join(folder), |_, is_dir| !is_dir)?;
    }
    clear(dir, |name, is_dir| {
        !is_dir && OWN_FILES.iter().any(|f| name.starts_with(f))
    })
}

/// Deletes what `ours` says yes to in a folder, and the folder when nothing else is in it.
/// A link in its place goes without a look at what it leads to.
fn clear(dir: &Path, ours: impl Fn(&str, bool) -> bool) -> Result<(), OpError> {
    let io = |e: std::io::Error| match e.kind() {
        ErrorKind::PermissionDenied => OpError::AccessDenied,
        _ => OpError::Io(e.to_string()),
    };
    match fs::symlink_metadata(dir) {
        Ok(m) if m.is_dir() => {}
        Ok(_) => return fsops::delete_tree(dir),
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(io(e)),
    }
    for e in fs::read_dir(dir).map_err(io)? {
        let e = e.map_err(io)?;
        let is_dir = e.file_type().map_err(io)?.is_dir();
        if !ours(&e.file_name().to_string_lossy(), is_dir) {
            continue;
        }
        if is_dir {
            fsops::delete_tree(&e.path())?;
        } else {
            fs::remove_file(e.path()).map_err(io)?;
        }
    }
    match fs::remove_dir(dir) {
        Err(e) if !matches!(e.kind(), ErrorKind::DirectoryNotEmpty | ErrorKind::NotFound) => {
            Err(io(e))
        }
        _ => Ok(()),
    }
}

/// The folder in which files stay that aren't Residue's own, once it has been removed.
pub fn stays() -> Option<PathBuf> {
    data_dir().filter(|d| d.exists())
}

/// A portable Residue deletes its own file once it has ended. An installed one is
/// taken care of by the administrator's part.
pub fn delete_own_file(role: Role) -> Result<(), OpError> {
    if role != Role::Portable {
        return Ok(());
    }
    let me = std::env::current_exe().map_err(|e| OpError::Io(e.to_string()))?;
    delete_when_free(&me, None)
}

fn entries(engine: &Engine, scope: Scope) -> Vec<Entry> {
    engine
        .list()
        .into_iter()
        .filter_map(|e| match e {
            Entry::Removal(mut r) => {
                r.records.retain(|m| m.scope == scope);
                (!r.records.is_empty()).then_some(Entry::Removal(r))
            }
            Entry::Damaged { scope: s, .. } => (s == scope).then_some(e),
        })
        .collect()
}

/// Empties one of the two stores, in this very process, the way the person chose.
fn settle_store(
    engine: &Engine,
    scope: Scope,
    held: Held,
    watch: &dyn Watch,
) -> Result<(), OpError> {
    let mut stuck: Vec<String> = Vec::new();
    for e in entries(engine, scope) {
        match (e, held) {
            (Entry::Removal(r), Held::Restore) => {
                for m in &r.records {
                    if m.interrupted() {
                        let batch = m.batch.clone();
                        engine.run_here(scope, Job::Settle { batch }, watch)?;
                    }
                    let job = Job::Restore {
                        batch: m.batch.clone(),
                        items: None,
                    };
                    let reply = engine.run_here(scope, job, watch)?;
                    stuck.extend(reply.problems.into_iter().map(|(n, why)| {
                        let item = m.items.iter().find(|i| i.n == n);
                        let what = item.map(|i| i.target.display()).unwrap_or_default();
                        format!("{what}: {why}")
                    }));
                }
            }
            (Entry::Removal(r), Held::Delete) => {
                for m in &r.records {
                    let batch = m.batch.clone();
                    engine.run_here(scope, Job::Delete { batch }, watch)?;
                }
            }
            (Entry::Damaged { batch, .. }, Held::Delete) => {
                engine.run_here(scope, Job::Discard { batch }, watch)?;
            }
            (Entry::Damaged { folder, why, .. }, Held::Restore) => {
                stuck.push(format!("{}: {why}", folder.display()));
            }
            (_, Held::Empty) => return refuse("Quarantine isn't empty any more. Try again."),
            (_, Held::Stay) => {}
        }
    }
    match stuck.as_slice() {
        [] => Ok(()),
        [one] => refuse(format!(
            "One item couldn't be restored, so Residue stays. {one}"
        )),
        [first, ..] => refuse(format!(
            "{} items couldn't be restored, so Residue stays. The first is {first}",
            stuck.len()
        )),
    }
}

/// The administrator's part of [`uninstall`].
pub(crate) fn uninstall_here(
    engine: &Engine,
    held: Held,
    program: bool,
    from: u32,
    watch: &dyn Watch,
) -> Result<(), OpError> {
    let program = match (program, installed()) {
        (true, None) => return refuse("Residue is not in Installed apps any more."),
        (true, there) => there,
        (false, _) => None,
    };
    if let Some(i) = &program {
        watch.share(0.1, "Closing Residue…");
        own::close_installed(i, &[from, std::process::id()])?;
    }
    settle_store(engine, Scope::Machine, held, watch)?;
    let Some(i) = program else {
        if entries(engine, Scope::Machine).is_empty() {
            own::forget_machine_part()?;
        }
        return watch.before_last();
    };
    let records = recorder::state() != State::Off;
    if records {
        recorder::turn_off(true)?;
    } else {
        recorder::sweep(&i.dir);
    }
    let ready = if entries(engine, Scope::Machine).is_empty() {
        own::forget_machine_part()
    } else {
        Ok(())
    };
    if let Err(e) = ready.and_then(|()| watch.before_last()) {
        // Residue stays after all.
        if records && i.is_there() {
            let _ = recorder::turn_on(&i.dir);
        }
        return Err(e);
    }
    own::uninstall(&i, &|done, what| watch.share(done, what))
}

/// The command lines without a window, for tools that manage many PCs.
pub enum Quiet {
    Install {
        dir: Option<String>,
        desktop: bool,
        record: Option<bool>,
        spare: Vec<u32>,
    },
    Update,
    Uninstall {
        held: Held,
        keep: bool,
    },
}

/// Reads such a command line. `Ok(None)` for one that opens a window.
pub fn quiet_job(role: Role, args: &[String]) -> Result<Option<(Quiet, Option<PathBuf>)>, String> {
    let has = |a: &str| args.iter().any(|x| x == a);
    let value = |a: &str| {
        let at = args.iter().position(|x| x == a)?;
        args.get(at + 1).cloned()
    };
    if !has("--quiet") {
        return Ok(None);
    }
    let result = value("--result").map(PathBuf::from);
    if role == Role::Setup && !has("--uninstall") {
        let spare = value("--spare").unwrap_or_default();
        return Ok(Some((
            Quiet::Install {
                dir: value("--dir"),
                desktop: has("--desktop-shortcut"),
                record: match (has("--record-apps"), has("--no-record-apps")) {
                    (true, true) => return Err("Choose one: record apps or not.".into()),
                    (false, false) => None,
                    (on, _) => Some(on),
                },
                spare: spare.split(',').filter_map(|p| p.parse().ok()).collect(),
            },
            result,
        )));
    }
    if role == Role::Installed && has("--update") {
        return Ok(Some((Quiet::Update, result)));
    }
    if role == Role::Setup || !has("--uninstall") {
        return Err("--quiet goes with a setup file, --update or --uninstall.".into());
    }
    let held = match (has("--restore-quarantine"), has("--delete-quarantine")) {
        (true, true) => return Err("Choose one: restore or delete.".into()),
        (true, false) => Held::Restore,
        (false, true) => Held::Delete,
        // Removing data is never silent: without being told, everything stays.
        (false, false) if has("--remove-data") => Held::Empty,
        (false, false) => Held::Stay,
    };
    let keep = !has("--remove-data");
    Ok(Some((Quiet::Uninstall { held, keep }, result)))
}

/// Does it, and returns the program's exit code.
pub fn run_quiet(role: Role, job: Quiet, result: Option<PathBuf>) -> i32 {
    struct Silent;
    impl Watch for Silent {}
    let done = match job {
        Quiet::Install {
            dir,
            desktop,
            record,
            spare,
        } => {
            let wanted = Wanted {
                dir: &dir.unwrap_or_else(usual_place),
                desktop,
                record,
            };
            let aside = if Engine::new().is_elevated() {
                install_here(&wanted, None, &spare, &Silent)
            } else {
                install(&wanted, &Silent)
            };
            match aside {
                // Not what was asked for, though Residue itself is there.
                Ok(Some(why)) if record.is_some() => Err(why),
                other => other.map(|_| ()),
            }
        }
        Quiet::Update => update(&Silent),
        Quiet::Uninstall { held, keep } => {
            uninstall(role, held, keep, &Silent).and_then(|()| delete_own_file(role))
        }
    };
    match done {
        Ok(()) => 0,
        Err(e) => {
            if let Some(r) = result {
                let _ = fs::write(r, e.to_string());
            }
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_person_saved_stays() {
        let dir = std::env::temp_dir().join(format!("residue-forget-{}", std::process::id()));
        let batch = "20261227-101500-7f3a";
        let put = |path: &str| {
            let path = dir.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"x").unwrap();
        };
        let ours = [
            "history.json",
            "history.json.bak",
            "settings.json",
            "ignored.json",
            "news-seen.txt",
            "open.lock",
            r"reports\scan-1.json",
            r"apps\zephyr.json",
            r"recording\seen.json",
            r"quarantine\spare",
            r"quarantine\20261227-101500-7f3a\manifest.json",
        ];
        ours.iter().for_each(|p| put(p));
        forget_data(&dir, true).unwrap();
        assert!(!dir.join("quarantine").exists() && dir.join("history.json").exists());
        // Nothing but its own: everything goes.
        forget_data(&dir, false).unwrap();
        assert!(!dir.exists());

        let theirs = [
            format!(r"Residue {batch}\Mail\inbox.db"),
            format!(r"reports\Residue {batch}\letter.txt"),
            format!(r"quarantine\Residue {batch}\letter.txt"),
            "Trip.pdf".to_string(),
        ];
        ours.iter().for_each(|p| put(p));
        theirs.iter().for_each(|p| put(p));
        forget_data(&dir, false).unwrap();
        for p in &theirs {
            assert_eq!(fs::read(dir.join(p)).unwrap(), b"x", "{p}");
        }
        for p in ours {
            assert!(!dir.join(p).exists(), "{p}");
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_test_feed_is_on_this_pc() {
        assert!(is_this_pc("http://127.0.0.1:8123"));
        for other in [
            "https://example.com",
            "http://127.0.0.1:8123@example.com",
            "http://127.0.0.1:8123/x",
            "http://127.0.0.1:",
            "http://localhost:8123",
        ] {
            assert!(!is_this_pc(other), "{other}");
        }
    }

    #[test]
    fn quiet_never_removes_data_unless_told() {
        let read = |role, line: &str| {
            let args: Vec<String> = line.split(' ').map(String::from).collect();
            quiet_job(role, &args)
        };
        let uninstall = |line: &str| match read(Role::Installed, line) {
            Ok(Some((Quiet::Uninstall { held, keep }, _))) => (held, keep),
            _ => panic!("{line}"),
        };
        assert_eq!(uninstall("--uninstall --quiet"), (Held::Stay, true));
        assert_eq!(
            uninstall("--uninstall --quiet --remove-data"),
            (Held::Empty, false)
        );
        assert_eq!(
            uninstall("--uninstall --quiet --remove-data --delete-quarantine"),
            (Held::Delete, false)
        );
        assert_eq!(
            uninstall("--uninstall --quiet --restore-quarantine"),
            (Held::Restore, true)
        );
        let both = "--uninstall --quiet --restore-quarantine --delete-quarantine";
        assert!(read(Role::Installed, both).is_err());
        assert!(matches!(read(Role::Installed, "--uninstall"), Ok(None)));
        assert!(read(Role::Setup, "--uninstall --quiet").is_err());
        assert!(read(Role::Portable, "--quiet").is_err());
        let update = read(Role::Installed, "--update --quiet");
        assert!(matches!(update, Ok(Some((Quiet::Update, None)))));
        let Ok(Some((Quiet::Install { dir, spare, .. }, result))) = read(
            Role::Setup,
            r"--quiet --spare 12,x,16 --dir D:\Apps --result C:\r.txt",
        ) else {
            panic!()
        };
        assert_eq!((dir.as_deref(), spare), (Some(r"D:\Apps"), vec![12, 16]));
        assert_eq!(result, Some(PathBuf::from(r"C:\r.txt")));
        let record = |line: &str| match read(Role::Setup, line) {
            Ok(Some((Quiet::Install { record, .. }, _))) => record,
            _ => panic!("{line}"),
        };
        assert_eq!(record("--quiet"), None);
        assert_eq!(record("--quiet --record-apps"), Some(true));
        assert_eq!(record("--quiet --no-record-apps"), Some(false));
        assert!(read(Role::Setup, "--quiet --record-apps --no-record-apps").is_err());
    }
}
