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
use residue_quarantine::{valid_batch, Fault, OpError, Scope};
use residue_winops::account::with_usual_rights;
pub use residue_winops::asking::{ask, run_if_asking};
use residue_winops::own::{self, delete_when_free, Held as HeldFile};
pub use residue_winops::own::{
    another_is_open, free_space, has_machine_part, installed, is_running_in, load_from_windows,
    mark_open, no_stray_graphics, place_in, start_safely, usual_place, Installed, Open, Place,
};
pub use residue_winops::recorder::State;
pub use residue_winops::rights::{
    can_ask, open, open_program, restart_as_admin, run_if_opening, show_file, start_again,
    start_this_again,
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
    let me = HeldFile::own().ok();
    if let Some(me) = me.and_then(|mut f| f.is_setup().then_some(f)) {
        // What the person agreed to is what gets installed, however long setup is open.
        me.forever();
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
    let newer = |e: &Entry| {
        matches!(
            e,
            Entry::Damaged {
                fault: Fault::Newer,
                ..
            }
        )
    };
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
    // Asked again once no other setup is at work.
    let may_replace = || match installed().filter(Installed::is_there) {
        Some(i) => no_older(&i.version),
        None => Ok(()),
    };
    may_replace()?;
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
            may_replace: &may_replace,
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
/// a test gives a debug build an address of its own.
pub fn can_update() -> bool {
    Channel::current() == Channel::Prod || test_feed().is_some()
}

/// Never a build that people get: what the address says is installed as administrator.
fn takes_test_feed() -> bool {
    cfg!(debug_assertions) && Channel::current() == Channel::Staging
}

fn test_feed() -> Option<String> {
    takes_test_feed()
        .then(|| std::env::var("RESIDUE_TEST_FEED").ok())
        .flatten()
}

/// Whether this is `http://127.0.0.1:<port>`, and nothing more.
fn is_this_pc(feed: &str) -> bool {
    feed.strip_prefix("http://127.0.0.1:")
        .is_some_and(|port| port.parse::<u16>().is_ok())
}

fn look_at(feed: Option<&str>) -> Result<Option<Newest>, OpError> {
    let feed = feed.filter(|_| takes_test_feed());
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
    let feed = test_feed().filter(|f| takes_test_feed() && is_this_pc(f));
    let Some(d) = n.news_from(feed.as_deref().unwrap_or(release::PROJECT)) else {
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
    // The new setup starts from there, with this program's rights.
    let dir = Path::new(&here.dir);
    if !residue_winops::machine::is_known(dir) || !own::is_safe_above(&here.dir)? {
        return refuse("Residue's own folder was changed by something else.");
    }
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
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Holding {
    pub items: usize,
    pub removals: usize,
    pub bytes: u64,
    /// The removals themselves. Only these are deleted for good.
    batches: Vec<String>,
}

pub fn holding() -> Holding {
    let mut h = Holding::default();
    for e in Engine::new().list() {
        h.removals += 1;
        match e {
            Entry::Removal(r) => {
                h.items += r.held().count();
                h.bytes += r.records.iter().map(|m| m.held_bytes()).sum::<u64>();
                h.batches.extend(r.records.into_iter().map(|m| m.batch));
            }
            Entry::Damaged { batch, .. } => {
                h.items += 1;
                h.batches.push(batch);
            }
        }
    }
    h
}

/// Removes Residue: its program when it is installed, and what it keeps unless `keep`.
/// The program file of a portable Residue is left to the caller, because it runs.
/// `shown` is what the person saw of Quarantine before choosing what becomes of it.
pub fn uninstall(
    role: Role,
    held: Held,
    shown: Option<Holding>,
    keep: bool,
    watch: &dyn Watch,
) -> Result<(), OpError> {
    let engine = Engine::new();
    // A portable copy next to an installed Residue shares everything with it.
    if role == Role::Portable && installed().is_some() {
        return Ok(());
    }
    if !engine.is_own_account() {
        return refuse("Residue runs as another account now, so it can't reach what it keeps for you. Open it from your own account.");
    }
    let now = holding();
    if held == Held::Empty && now != Holding::default() {
        return refuse("Quarantine isn't empty any more. Try again.");
    }
    if shown.is_some_and(|s| s != now) {
        return refuse(CHANGED);
    }
    // Before anything is deleted. The installed one is closed on the way.
    let closes = installed().is_some_and(|i| own::is_another_running_in(&i.dir));
    if another_is_open() && !(role == Role::Installed && closes) {
        return refuse(ANOTHER);
    }
    let batches = now.batches;
    // Data first and the program last, so that an uninstall that was cut off can be
    // started again from where it is.
    let ours = || forget_own_part(&engine, held, &batches, keep, watch);
    if role != Role::Installed && !has_machine_part() {
        return ours();
    }
    let job = Job::Uninstall {
        held,
        batches: batches.clone(),
        program: role == Role::Installed,
        keep,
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

const ANOTHER: &str = "Another Residue is open. Close it, then try again.";

/// Removes what Residue keeps in this account's own folders.
fn forget_own_part(
    engine: &Engine,
    held: Held,
    batches: &[String],
    keep: bool,
    watch: &dyn Watch,
) -> Result<(), OpError> {
    if another_is_open() {
        return refuse(ANOTHER);
    }
    // What is for everyone is back by now: the person's own entries can start it.
    if held == Held::Restore {
        watch.share(0.5, "Restoring your items…");
    }
    if matches!(held, Held::Delete | Held::Restore) {
        settle_store(engine, Scope::User, held, batches, watch)?;
    }
    if held == Held::Stay {
        return Ok(());
    }
    watch.share(0.6, "Removing what Residue keeps…");
    let Some(dir) = data_dir() else { return Ok(()) };
    let is_empty = || entries(engine, Scope::User).is_empty();
    if !is_empty() {
        return refuse("Something is still in Quarantine, so Residue keeps it.");
    }
    if !keep {
        // This window's own file is in there.
        crate::session::end();
    }
    forget_batches(&dir, Scope::User, &is_empty)?;
    with_usual_rights(|| forget_data(&dir, keep))
}

/// Deletes what is left of old removals. No other Residue can begin one between the look and
/// the deletion.
fn forget_batches(dir: &Path, scope: Scope, is_empty: &dyn Fn() -> bool) -> Result<(), OpError> {
    let root = dir.join(QUARANTINE);
    if !root.is_dir() {
        return Ok(());
    }
    let as_owner = |f: &dyn Fn() -> Result<(), OpError>| match scope {
        Scope::User => with_usual_rights(f),
        Scope::Machine => f(),
    };
    let held = std::cell::Cell::new(None);
    as_owner(&|| {
        held.set(Some(crate::engine::lock(&root, scope)?));
        Ok(())
    })?;
    if !is_empty() {
        return refuse("Quarantine isn't empty any more. Try again.");
    }
    as_owner(&|| clear(&root, |name, is_dir| is_dir && valid_batch(name)))
}

/// Files that Residue keeps in its folder.
const OWN_FILES: [&str; 5] = [
    "history.json",
    "ignored.json",
    "news-seen.txt",
    "open.lock",
    residue_core::settings::FILE,
];

/// What [`residue_core::keep`] puts next to a file.
const NEXT_TO: [&str; 4] = ["", ".bak", ".damaged", ".tmp"];

/// Whether Residue itself makes a file with this name in this folder of its own. An export
/// has another name, because the person chose to keep it.
fn is_own_file(folder: &str, name: &str) -> bool {
    let all_of = |text: &str, is: &dyn Fn(char) -> bool| !text.is_empty() && text.chars().all(is);
    let one = |name: &str| match folder {
        "reports" => [("scan-", ".json"), ("error-", ".txt")]
            .iter()
            .any(|(start, end)| {
                let stamp = name.strip_prefix(start).and_then(|n| n.strip_suffix(end));
                stamp.is_some_and(|s| all_of(s, &|c| c.is_ascii_digit() || c == '-'))
            }),
        // See `AppRecord::file_name`.
        "apps" => name.strip_suffix(".json").is_some_and(|n| {
            let hash = n.rsplit('-').next().unwrap_or(n);
            hash.len() == 16 && all_of(hash, &|c| c.is_ascii_hexdigit())
        }),
        "recording" => ["active.json", "seen.json"].contains(&name),
        _ => OWN_FILES.contains(&name),
    };
    NEXT_TO
        .iter()
        .any(|end| name.strip_suffix(end).is_some_and(one))
}

const QUARANTINE: &str = "quarantine";

/// Deletes what Residue made in `dir`, or only the quarantine, once [`forget_batches`] has
/// emptied it. Anything else, such as a
/// copy that the person saved there, stays with the folders around it.
fn forget_data(dir: &Path, only_quarantine: bool) -> Result<(), OpError> {
    clear(&dir.join(QUARANTINE), |name, is_dir| {
        !is_dir && (name == "spare" || name == "busy.lock")
    })?;
    if only_quarantine {
        return Ok(());
    }
    for folder in ["reports", "apps", "recording"] {
        clear(&dir.join(folder), |name, is_dir| {
            !is_dir && is_own_file(folder, name)
        })?;
    }
    clear(dir, |name, is_dir| !is_dir && is_own_file("", name))
}

/// The same for the administrators' folder.
fn forget_machine_data(dir: &Path) -> Result<(), OpError> {
    clear(&dir.join(QUARANTINE), |name, is_dir| match is_dir {
        true => name == "lock",
        false => name == "spare" || name == "busy.lock",
    })?;
    // Only the recording service writes there.
    fsops::delete_tree(&dir.join("recorder"))?;
    fsops::delete_tree(&dir.join(residue_winops::machine::UNINSTALLERS))?;
    clear(dir, |_, _| false)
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

/// The folders in which files stay that aren't Residue's own, once it has been removed.
pub fn stays() -> Option<String> {
    let all = [data_dir(), crate::engine::machine_dir()];
    let there = all.into_iter().flatten().filter(|d| d.exists());
    let there: Vec<_> = there.map(|d| d.display().to_string()).collect();
    (!there.is_empty()).then(|| there.join(", "))
}

/// A portable Residue deletes its own file once it has ended. An installed one is
/// taken care of by the administrator's part.
pub fn delete_own_file(role: Role) -> Result<(), OpError> {
    if role != Role::Portable {
        return Ok(());
    }
    // Not another program that has its name by now.
    let me = HeldFile::own()?.path().to_path_buf();
    delete_when_free(&me)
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

/// Empties one of the two stores, in this very process, the way the person chose. Nothing is
/// deleted when there is a removal that isn't among those they saw (`batches`).
fn settle_store(
    engine: &Engine,
    scope: Scope,
    held: Held,
    batches: &[String],
    watch: &dyn Watch,
) -> Result<(), OpError> {
    let mut stuck: Vec<String> = Vec::new();
    let all = entries(engine, scope);
    let was_seen = |e: &Entry| match e {
        Entry::Removal(r) => r.records.iter().all(|m| batches.contains(&m.batch)),
        Entry::Damaged { batch, .. } => batches.contains(batch),
    };
    if held == Held::Delete && !all.iter().all(was_seen) {
        return refuse(CHANGED);
    }
    for e in all {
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
            (Entry::Damaged { fault, why, .. }, Held::Delete) if fault != Fault::Lost => {
                return refuse(why);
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

const CHANGED: &str = "What is in Quarantine has changed. Look at it again first.";

/// The administrator's part of [`uninstall`].
pub(crate) fn uninstall_here(
    engine: &Engine,
    (held, batches): (Held, &[String]),
    program: bool,
    keep: bool,
    from: u32,
    watch: &dyn Watch,
) -> Result<(), OpError> {
    let program = match (program, installed()) {
        (true, None) => return refuse("Residue is not in Installed apps any more."),
        (true, there) => there,
        (false, _) => None,
    };
    let busy = match &program {
        Some(i) if i.is_there() => Some(own::only_one(Path::new(&i.dir))?),
        _ => None,
    };
    if let Some(i) = &program {
        watch.share(0.1, "Closing Residue…");
        own::close_installed(i, &[from, std::process::id()])?;
    }
    settle_store(engine, Scope::Machine, held, batches, watch)?;
    let forget = || match entries(engine, Scope::Machine).is_empty() {
        true if !(keep && own::has_things_to_keep()) => {
            own::forget_machine_part(held == Held::Stay, &|dir| {
                let is_empty = || entries(engine, Scope::Machine).is_empty();
                forget_batches(dir, Scope::Machine, &is_empty)?;
                forget_machine_data(dir)
            })
        }
        _ => Ok(()),
    };
    let Some(i) = program else {
        forget()?;
        return watch.before_last();
    };
    let records = recorder::state() != State::Off;
    if records {
        recorder::turn_off(!keep)?;
    } else {
        recorder::sweep(&i.dir);
    }
    if let Err(e) = forget().and_then(|()| watch.before_last()) {
        // Residue stays after all.
        if records && i.is_there() {
            let _ = recorder::turn_on(&i.dir);
        }
        return Err(e);
    }
    own::uninstall(&i, busy, &|done, what| watch.share(done, what))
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
    let keep = !has("--remove-data");
    let held = match (has("--restore-quarantine"), has("--delete-quarantine")) {
        (true, true) => return Err("Choose one: restore or delete.".into()),
        // Without it Residue's data stays, and Quarantine is a part of it.
        (true, _) | (_, true) if keep => {
            return Err(
                "--restore-quarantine and --delete-quarantine go with --remove-data.".into(),
            )
        }
        (true, false) => Held::Restore,
        (false, true) => Held::Delete,
        // Removing data is never silent: without being told, everything stays.
        (false, false) if !keep => Held::Empty,
        (false, false) => Held::Stay,
    };
    Ok(Some((Quiet::Uninstall { held, keep }, result)))
}

/// Whoever starts this names the file, and can lead its name elsewhere. So it is written with
/// the rights of the person's programs, and with more only in a folder that others can't change.
/// An account without lesser rights has only the second.
fn write_reason(file: &Path, why: &str) {
    // The folder for temporary files often has a short name, which says nothing of a link.
    let whole = residue_winsys::short::with_long_names(file.to_string_lossy().into_owned());
    let file = Path::new(&whole);
    let dir = file.parent();
    let full = Engine::new().is_elevated() && !residue_winops::account::has_usual_rights();
    if dir.is_some_and(|dir| own::is_filled_by_admins_only(dir).unwrap_or(false))
        || full && dir.is_some_and(own::is_filled_by_us_only)
    {
        let _ = fs::write(file, why);
    } else if !full {
        let _ = residue_core::keep::replace(file, why.as_bytes());
    }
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
            uninstall(role, held, None, keep, &Silent).and_then(|()| delete_own_file(role))
        }
    };
    match done {
        Ok(()) => 0,
        Err(e) => {
            if let Some(r) = result {
                write_reason(&r, &e.to_string());
            }
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The folder can lead somewhere else, where only Residue's rights can write.
    #[test]
    fn the_reason_goes_nowhere_with_the_rights_of_residue() {
        if std::env::var("RESIDUE_PLANT_TESTS").as_deref() != Ok("1") {
            return;
        }
        let name = format!("ResidueTest-reason-{}", std::process::id());
        let closed = PathBuf::from(std::env::var("ProgramFiles").unwrap()).join(&name);
        let link = PathBuf::from(std::env::var("LOCALAPPDATA").unwrap()).join(&name);
        fs::create_dir(&closed).unwrap();
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([&link, &closed])
            .status();
        // As the whole program does it for its files.
        let led = with_usual_rights(|| {
            write_reason(&link.join("led.txt"), "x");
            Ok(())
        });
        write_reason(&closed.join("own.txt"), "x");
        let there = [closed.join("led.txt"), closed.join("own.txt")].map(|p| p.exists());
        fs::remove_dir(&link).unwrap();
        fs::remove_dir_all(&closed).unwrap();
        assert!(made.unwrap().success());
        led.unwrap();
        assert_eq!(there, [false, true]);
    }

    #[test]
    fn what_an_administrator_saved_stays() {
        let dir = std::env::temp_dir().join(format!("residue-machine-{}", std::process::id()));
        let ours = [
            "quarantine/20261227-101500-7f3a/manifest.json",
            "quarantine/lock/busy.lock",
            "quarantine/spare",
            "recorder/health.json",
        ];
        for theirs in [None, Some("Old PC/letter.txt")] {
            for p in ours.iter().chain(&theirs) {
                let path = dir.join(p);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, b"x").unwrap();
            }
            forget_batches(&dir, Scope::Machine, &|| true).unwrap();
            forget_machine_data(&dir).unwrap();
            assert!(ours.iter().all(|p| !dir.join(p).exists()));
            assert_eq!(dir.exists(), theirs.is_some());
        }
        assert!(dir.join("Old PC/letter.txt").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    /// Another Residue can begin a removal after the look at what is in Quarantine.
    #[test]
    fn what_goes_to_quarantine_meanwhile_stays() {
        let dir = std::env::temp_dir().join(format!("residue-late-{}", std::process::id()));
        let root = dir.join(QUARANTINE);
        let batch = root.join("20261227-101500-7f3a");
        fs::create_dir_all(&batch).unwrap();
        for scope in [Scope::User, Scope::Machine] {
            let forget = |is_empty: bool| forget_batches(&dir, scope, &|| is_empty);
            let busy = crate::engine::lock(&root, scope).unwrap();
            assert!(forget(true).is_err());
            drop(busy);
            assert!(forget(false).is_err());
            assert!(batch.exists());
            // Nobody can begin one between the look and the deletion.
            let looks = || crate::engine::lock(&root, scope).is_err();
            forget_batches(&dir, scope, &looks).unwrap();
            assert!(!batch.exists());
            fs::create_dir_all(&batch).unwrap();
        }
        fs::remove_dir_all(dir).unwrap();
    }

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
            r"reports\scan-20261227-101500.json",
            r"reports\error-20261227-101500.txt",
            r"apps\hklm-64-zephyr-00ff00ff00ff00ff.json",
            r"apps\hklm-64-zephyr-00ff00ff00ff00ff.json.bak",
            r"recording\seen.json",
            r"quarantine\spare",
            r"quarantine\20261227-101500-7f3a\manifest.json",
        ];
        ours.iter().for_each(|p| put(p));
        let batches = || forget_batches(&dir, Scope::User, &|| true).unwrap();
        batches();
        forget_data(&dir, true).unwrap();
        assert!(!dir.join("quarantine").exists() && dir.join("history.json").exists());
        // Nothing but its own: everything goes.
        forget_data(&dir, false).unwrap();
        assert!(!dir.exists());
        // The names are made elsewhere.
        let app = residue_core::app::AppRecord::file_name("HKLM:64:Zephyr");
        assert!(is_own_file("apps", &app), "{app}");
        let stamp = residue_core::time::file_stamp(std::time::SystemTime::now());
        assert!(is_own_file("reports", &format!("scan-{stamp}.json")));

        let theirs = [
            format!(r"Residue {batch}\Mail\inbox.db"),
            format!(r"reports\Residue {batch}\letter.txt"),
            format!(r"quarantine\Residue {batch}\letter.txt"),
            "Trip.pdf".to_string(),
            "settings.json - my copy.txt".to_string(),
            r"reports\before-cleaning.json".to_string(),
            r"reports\residue-report-20261227-101500.json".to_string(),
            r"apps\list.xlsx".to_string(),
            r"recording\holiday.mp4".to_string(),
        ];
        ours.iter().for_each(|p| put(p));
        theirs.iter().for_each(|p| put(p));
        batches();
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
            uninstall("--uninstall --quiet --remove-data --restore-quarantine"),
            (Held::Restore, false)
        );
        for alone in ["--restore-quarantine", "--delete-quarantine"] {
            let line = format!("--uninstall --quiet {alone}");
            assert!(read(Role::Installed, &line).is_err(), "{alone}");
        }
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
