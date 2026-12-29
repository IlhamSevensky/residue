//! From Windows' reports to files: the watcher decides, this carries it out.

use std::io;
use std::path::PathBuf;
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use residue_core::channel::Channel;
use residue_watch::folder::Folder;
use residue_watch::note::{Health, Note};
use residue_watch::watcher::{Boot, Do, Now, Watcher};
use residue_winsys::service::Stop;
use residue_winsys::trace::{queue, Inbox, Trace};

/// How often it looks whether an installation has ended.
const LOOK: Duration = Duration::from_secs(1);
/// How long it lets reports pile up. The first thing a setup does is start.
const TURN: Duration = Duration::from_millis(50);
/// How often an unfinished installation is written down, in case Windows restarts.
const SAVE: Duration = Duration::from_secs(10);
/// Notes that nobody picked up are looked at once a day.
const TIDY: Duration = Duration::from_secs(24 * 3600);
/// How often the programs are counted again while there seem to be too many, and while
/// something is installed: the end of one can be missed.
const RECOUNT: Duration = Duration::from_secs(10);
const RECOUNT_SETUP: Duration = Duration::from_secs(60);
/// Reports that are read before it looks at anything else. A program that reports without
/// end must not keep it from the rest.
const AT_ONCE: usize = 20_000;

fn now() -> Now {
    let wall = SystemTime::now().duration_since(UNIX_EPOCH);
    Now {
        wall: wall.map_or(0, |d| d.as_millis() as u64),
        awake: residue_winsys::awake(),
    }
}

fn from_windows(variable: &str) -> io::Result<PathBuf> {
    let path = std::env::var_os(variable).map(PathBuf::from);
    path.filter(|p| p.is_absolute())
        .ok_or_else(|| io::ErrorKind::NotFound.into())
}

/// The service's whole work, from its start until Windows asks it to stop.
pub fn until_asked(stop: &Stop) -> io::Result<()> {
    let folder = Folder::inside(&from_windows("ProgramData")?);
    let mut health = Health::default();
    let done = watch(&folder, &mut health, stop);
    if let Err(e) = &done {
        health.listens_since = None;
        health.trouble = Some(e.raw_os_error().unwrap_or(-1));
        let _ = folder.write_health(&health);
    }
    done
}

struct Recorder {
    trace: Trace,
    news: Inbox,
    folder: Folder,
    watcher: Watcher,
    /// It listens to everything, not only to programs that start.
    all: bool,
    saved: Instant,
    /// How long writing took the last time. A big installation is written less often.
    took: Duration,
    /// Finished, but the disk was full.
    unwritten: Vec<Note>,
}

fn watch(folder: &Folder, health: &mut Health, stop: &Stop) -> io::Result<()> {
    let (out, news) = queue();
    let name = format!("{} recorder", Channel::current().app_name());
    // It listens first, so that nothing can start unseen before the list is made.
    let trace = Trace::watch(&name, out)?;
    let boot = Boot {
        at: residue_winsys::booted_at(),
        up_seconds: Some(residue_winsys::uptime()),
    };
    let windows = from_windows("SystemRoot")?;
    let own = std::env::current_exe()?;
    let own = own.parent().map(|p| p.to_string_lossy().into_owned());
    let mut watcher = Watcher::new(
        &windows.to_string_lossy(),
        &own.unwrap_or_default(),
        &residue_winsys::processes(),
        boot,
    );
    watcher.sessions(&residue_winsys::sessions());
    folder.tidy(now().wall);
    let notes = folder.notes();
    let again = |n: &Note| residue_winsys::restarted_since(&n.booted_at, n.up_seconds);
    let (before, since): (Vec<_>, Vec<_>) = notes.into_iter().partition(again);
    watcher.resume(now(), before, folder.unopened(), true);
    watcher.resume(now(), since, folder.unopened(), false);
    health.listens_since = Some(now().wall);
    folder.write_health(health)?;

    let mut r = Recorder {
        trace,
        news,
        folder: folder.clone(),
        watcher,
        all: false,
        saved: Instant::now(),
        took: Duration::ZERO,
        unwritten: Vec::new(),
    };
    let mut looked = Instant::now();
    let mut tidied = Instant::now();
    let mut counted = Instant::now();
    let mut asked = Instant::now();
    loop {
        // While nothing is installed it sleeps for as long as nothing starts.
        let wait = if r.all { TURN } else { LOOK };
        let first = r.news.recv_timeout(wait);
        if let Err(RecvTimeoutError::Disconnected) = first {
            // Someone ended the session. Windows starts the service again after an error.
            return Err(io::Error::other("Windows reports nothing any more"));
        }
        for e in first.into_iter().chain(r.news.try_iter().take(AT_ONCE)) {
            r.watcher.take(now(), e);
        }
        let again = (r.watcher.is_crowded() && counted.elapsed() >= RECOUNT)
            || (r.all && counted.elapsed() >= RECOUNT_SETUP);
        if again {
            r.watcher.recount(&residue_winsys::processes());
            r.watcher.sessions(&residue_winsys::sessions());
            counted = Instant::now();
        }
        if asked.elapsed() >= LOOK && r.watcher.wants_sessions() {
            r.watcher.sessions(&residue_winsys::sessions());
            asked = Instant::now();
        }
        r.follow()?;
        if stop.within(Duration::ZERO) {
            return r.stop();
        }
        if r.all && looked.elapsed() >= LOOK {
            looked = Instant::now();
            r.look();
        }
        if tidied.elapsed() >= TIDY {
            tidied = Instant::now();
            r.folder.tidy(now().wall);
        }
    }
}

impl Recorder {
    /// Listens to everything as soon as an installation starts, and stops when it has
    /// ended.
    fn follow(&mut self) -> io::Result<()> {
        let all = self.watcher.wants_all();
        if all != self.all {
            self.trace.hear_all(all)?;
            self.all = all;
            self.saved = Instant::now();
        }
        if all {
            self.watcher.listens(now().wall);
        }
        Ok(())
    }

    /// A full disk is no reason to stop: it is tried again.
    fn look(&mut self) {
        self.watcher.lost(self.trace.lost());
        for d in self.watcher.tick(now()) {
            match d {
                Do::Write(note) => self.unwritten.push(*note),
                Do::Drop(id) => drop(self.folder.drop_note(&id)),
            }
        }
        self.unwritten
            .retain(|note| self.folder.write_note(note).is_err());
        self.unwritten.truncate(20);
        if let Some(apps) = self.watcher.unopened() {
            let _ = self.folder.write_unopened(apps);
        }
        if self.saved.elapsed() >= SAVE.max(self.took * 50) {
            self.save();
        }
    }

    fn save(&mut self) {
        let begun = Instant::now();
        for note in self.watcher.so_far() {
            let _ = self.folder.write_note(&note);
        }
        self.took = begun.elapsed();
        self.saved = Instant::now();
    }

    /// What is still being installed goes on when the service is back.
    fn stop(mut self) -> io::Result<()> {
        self.trace.flush();
        for e in self.news.try_iter().take(10 * AT_ONCE) {
            self.watcher.take(now(), e);
        }
        self.save();
        let health = Health::default();
        self.folder.write_health(&health)
    }
}
