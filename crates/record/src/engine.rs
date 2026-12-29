//! Runs a recording on Windows: looks at the PC, asks for the listener, starts
//! the setup, and puts the pieces together at the end.
//!
//! The setup is started by the app itself, as Explorer would, so it runs with
//! the permissions it would have without Residue and shows its own questions.
//! Only the listener is started as administrator. It changes nothing and ends
//! with the recording, or when the app is gone.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use residue_core::app::AppRecord;
use residue_core::channel::Channel;
use residue_core::system::SystemView;
use residue_quarantine::OpError;
use residue_winops::account::{self, folder};
use residue_winops::life::Mark;
use residue_winops::pipe::{Helper, Pipe};
use residue_winops::rights;
use residue_winops::setup::Program;
use residue_winsys::trace::{queue, Ask, Trace};
use residue_winsys::WindowsView;
use serde::{Deserialize, Serialize};

use crate::baseline::{self, Baseline};
use crate::ledger::Ledger;
use crate::recording::{self, Input, Interruption, Output};
use crate::store::{Active, Files, Seen, ACTIVE_VERSION};
use crate::{Listen, Status, Step};

pub const RECORDER_ARG: &str = "--install-recorder";
const STOP: &str = "stop";
/// How often the listener tells what it saw, when something changed.
const TELL: Duration = Duration::from_millis(1500);

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum FromRecorder {
    /// It listens from now on.
    Ready,
    Seen {
        ledger: Box<Ledger>,
        lost: u32,
    },
    Failed(OpError),
}

fn io_error(e: io::Error) -> OpError {
    match e.raw_os_error() {
        Some(5) => OpError::AccessDenied,
        _ => OpError::Io(e.to_string()),
    }
}

/// `%LOCALAPPDATA%\Residue`, or `Residue Staging`.
fn data_dir() -> Option<PathBuf> {
    Some(PathBuf::from(folder("LOCALAPPDATA")?).join(Channel::current().data_dir_name()))
}

/// Folders of Residue itself.
pub(crate) fn own_dirs() -> Vec<String> {
    let shared = folder("ProgramData").map(PathBuf::from);
    let shared = shared.map(|p| p.join(Channel::current().data_dir_name()));
    [data_dir(), shared]
        .into_iter()
        .flatten()
        .map(|p| p.to_string_lossy().into_owned())
        .collect()
}

/// Each person has their own, so two of them can record at the same time.
fn session_name(user: &str) -> String {
    format!("{} recorder {user}", Channel::current().app_name())
}

/// Ends the listening that a recording left behind when it was cut off. Only an
/// administrator can.
pub fn stop_left_over() {
    let Ok(user) = account::own_sid() else {
        return;
    };
    let name = session_name(&user);
    if !Mark::is_taken(&name) {
        Trace::stop_left_over(&name);
    }
}

/// The programs that other people run at the same time, in sessions of their own. What they do
/// is not the person's to know, wherever they do it.
struct Strangers {
    user: String,
    session: u32,
    pids: std::collections::HashSet<u32>,
    /// What Windows itself says of a program: its account and session.
    ask: Box<dyn Fn(u32) -> Option<(String, u32)>>,
    asked: (Instant, u32),
    /// Programs that Windows couldn't be asked about any more.
    unsure: u32,
    /// The programs that may be reported. The report of a start can be lost.
    known: std::collections::HashSet<u32>,
    /// How many reports were lost by now.
    lost: u32,
    windows: String,
    /// One of them looks like a setup, which is all that may be known of it.
    install: bool,
}

/// How often Windows is asked in one second. Any program can report what never happened.
const MOST_ASKED: u32 = 20;

/// How long the listener waits for a report before it looks whether it should stop.
const TURN: Duration = Duration::from_millis(50);

/// Windows' own programs, which have no account.
const WINDOWS_OWN: [u32; 2] = [0, 4];

impl Strangers {
    fn new(user: &str) -> Result<Self, OpError> {
        let all = account::programs()?;
        let me = std::process::id();
        let session = all.iter().find(|p| p.pid == me).map(|p| p.session);
        let mut out = Strangers {
            user: user.into(),
            session: session.ok_or(OpError::Missing)?,
            pids: Default::default(),
            ask: Box::new(|pid| {
                let all = account::programs().ok()?;
                let one = all.into_iter().find(|p| p.pid == pid)?;
                Some((one.account, one.session))
            }),
            asked: (Instant::now(), 0),
            unsure: 0,
            known: WINDOWS_OWN.into(),
            lost: 0,
            windows: folder("SystemRoot").unwrap_or_default(),
            install: false,
        };
        let theirs = all.iter().filter(|p| out.is_one(&p.account, p.session));
        out.pids = theirs.map(|p| p.pid).collect();
        Ok(out)
    }

    fn is_one(&self, account: &str, session: u32) -> bool {
        use residue_core::trace::is_person;
        ![0, self.session].contains(&session)
            && is_person(account)
            && !account.eq_ignore_ascii_case(&self.user)
    }

    /// Takes their programs out of what runs at the start.
    fn leave_out(&mut self, now: &mut Vec<(u32, u32, String)>) {
        use residue_watch::sign::{of, Sign};
        now.retain(|(pid, _, image)| {
            let is_theirs = self.pids.contains(pid);
            let sign = of(image, "", &self.windows).filter(|_| is_theirs);
            self.install |= sign.is_some_and(|s| s != Sign::OwnUpdater);
            !is_theirs
        });
        self.known.extend(now.iter().map(|p| p.0));
    }

    /// Tells how many reports were lost by now. One of them can be the start of another person's
    /// program, and any program can have said before that this number is one of this person's.
    fn missed(&mut self, lost: u32) {
        if lost > self.lost {
            self.lost = lost;
            self.known = WINDOWS_OWN.into();
        }
    }

    /// Whether a report may be passed on.
    fn lets(&mut self, e: &residue_core::trace::Event) -> bool {
        if let residue_core::trace::Change::Started { image, .. } = &e.change {
            let who = e.person.as_deref().zip(e.session);
            let elsewhere = e.session.is_some_and(|s| ![0, self.session].contains(&s));
            if who.is_some_and(|(p, s)| self.is_one(p, s)) {
                // A program of theirs can also say it of one of this person's.
                match self.look_up(e.pid) {
                    Some((account, session)) if !self.is_one(&account, session) => {}
                    _ => {
                        self.pids.insert(e.pid);
                    }
                }
            } else if elsewhere || self.pids.contains(&e.pid) {
                // Windows started it for someone, or its number is used again. But any
                // program can say so of another person's.
                match self.look_up(e.pid) {
                    Some((account, session)) if !self.is_one(&account, session) => {
                        self.pids.remove(&e.pid)
                    }
                    _ => self.pids.insert(e.pid),
                };
            }
            match self.pids.contains(&e.pid) {
                true => self.install |= residue_watch::sign::of(image, "", &self.windows).is_some(),
                // From then on only Windows says whose one is.
                false if self.lost > 0 => {}
                false => drop(self.known.insert(e.pid)),
            }
        } else if !self.pids.contains(&e.pid) && !self.known.contains(&e.pid) {
            match self.look_up(e.pid) {
                Some((account, session)) if !self.is_one(&account, session) => {
                    self.known.insert(e.pid);
                }
                who => {
                    // Nobody can say any more whose it was.
                    self.unsure = self.unsure.saturating_add(u32::from(who.is_none()));
                    self.pids.insert(e.pid);
                }
            }
        }
        !self.pids.contains(&e.pid)
    }

    fn look_up(&mut self, pid: u32) -> Option<(String, u32)> {
        if self.asked.0.elapsed() > Duration::from_secs(1) {
            self.asked = (Instant::now(), 0);
        }
        self.asked.1 += 1;
        if self.asked.1 > MOST_ASKED {
            self.unsure = self.unsure.saturating_add(1);
            return None;
        }
        (self.ask)(pid)
    }
}

/// The listener itself: takes Windows' reports in and hands out what they come
/// to, until `go_on` says no.
fn listen(
    user: &str,
    mut tell: impl FnMut(FromRecorder) -> bool,
    mut go_on: impl FnMut() -> bool,
) -> Result<(), OpError> {
    let name = session_name(user);
    let Some(_mine) = Mark::take(&name) else {
        return Err(OpError::Refused(
            "Residue is recording already. Finish that recording first.".into(),
        ));
    };
    let (tx, rx) = queue();
    // Everyone's new files are reported, and only this person's are theirs to know.
    let home = account::profile_of(user)?;
    let trace = Trace::start(&name, user, Ask::default(), tx).map_err(io_error)?;
    let mut strangers = Strangers::new(user)?;
    let mut now = residue_winsys::processes();
    strangers.leave_out(&mut now);
    let mut ledger = Ledger::new(&now);
    ledger.others_install = strangers.install;
    let theirs = |s: &mut Strangers, e: &residue_core::trace::Event| {
        s.lets(e) && !e.names_someone_elses(&home)
    };
    let mut cut = 0;
    if !tell(FromRecorder::Ready) {
        return Ok(());
    }
    let mut last = Instant::now();
    let mut told = ledger.count();
    let mut open = true;
    while open {
        open = go_on();
        match rx.recv_timeout(TURN) {
            Ok(e) => {
                strangers.missed(trace.lost());
                // A program that reports without end must not keep it from being stopped.
                let more = std::iter::once(e).chain(rx.try_iter().take(20_000));
                let more = more.filter(|e| theirs(&mut strangers, e));
                more.for_each(|e| ledger.take(e));
                ledger.others_install |= strangers.install;
            }
            Err(RecvTimeoutError::Timeout) => {}
            // Someone ended the session. What comes from here on isn't seen.
            Err(RecvTimeoutError::Disconnected) => {
                cut = 1;
                std::thread::sleep(TURN);
            }
        }
        if open && last.elapsed() > TELL && ledger.count() != told {
            open = tell(FromRecorder::Seen {
                ledger: Box::new(ledger.clone()),
                lost: trace.lost().saturating_add(strangers.unsure + cut),
            });
            told = ledger.count();
            last = Instant::now();
        }
    }
    let lost = trace.finish();
    strangers.missed(lost);
    let rest = rx.try_iter().take(200_000);
    let rest = rest.filter(|e| theirs(&mut strangers, e));
    rest.for_each(|e| ledger.take(e));
    ledger.others_install |= strangers.install;
    let lost = lost.saturating_add(strangers.unsure + cut);
    tell(FromRecorder::Seen {
        ledger: Box::new(ledger),
        lost,
    });
    Ok(())
}

/// Runs the listener when the command line asks for one. Call it first in
/// `main`, and end the program with the returned code.
pub fn run_if_recorder() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [flag, pipe, user] = args.as_slice() else {
        return None;
    };
    if flag != RECORDER_ARG {
        return None;
    }
    let plain =
        user.starts_with("S-1-") && user.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    let Ok(pipe) = Pipe::connect(pipe) else {
        return Some(1);
    };
    // It learns what that person's programs do, so only one of theirs may ask.
    let asks = pipe.server().and_then(account::of_program);
    let plain = plain && asks.is_ok_and(|a| a.eq_ignore_ascii_case(user));
    let pipe = std::cell::RefCell::new(pipe);
    let say =
        |m: FromRecorder| serde_json::to_string(&m).is_ok_and(|t| pipe.borrow().send(&t).is_ok());
    if !plain {
        say(FromRecorder::Failed(OpError::Refused("Not a user.".into())));
        return Some(1);
    }
    let result = listen(user, say, || {
        // Anything but silence ends it: a stop, or the app being gone.
        matches!(pipe.borrow_mut().poll(), Ok(None))
    });
    let failed = result.is_err();
    if let Err(e) = result {
        say(FromRecorder::Failed(e));
    }
    // Give the app time to read the last message before the pipe closes.
    for _ in 0..400 {
        if pipe.borrow_mut().poll().is_err() {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    Some(i32::from(failed))
}

/// Where the reports come from: a listener of our own when Residue already runs
/// as administrator, the helper otherwise.
enum Ear {
    Helper(Helper),
    Own {
        said: Receiver<FromRecorder>,
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    },
}

impl Ear {
    fn open(own: bool) -> Result<Self, OpError> {
        let user = account::own_sid()?;
        let mut ear = if own {
            use std::sync::atomic::{AtomicBool, Ordering};
            let (tx, said) = channel();
            let stop = std::sync::Arc::new(AtomicBool::new(false));
            let halt = stop.clone();
            std::thread::spawn(move || {
                let r = listen(
                    &user,
                    |m| tx.send(m).is_ok(),
                    || !halt.load(Ordering::SeqCst),
                );
                if let Err(e) = r {
                    let _ = tx.send(FromRecorder::Failed(e));
                }
            });
            Ear::Own { said, stop }
        } else {
            Ear::Helper(Helper::start(|pipe| {
                format!("{RECORDER_ARG} {pipe} {user}")
            })?)
        };
        let since = Instant::now();
        while since.elapsed() < Duration::from_secs(30) {
            match ear.hear()? {
                Some(FromRecorder::Ready) => return Ok(ear),
                Some(FromRecorder::Failed(e)) => return Err(e),
                _ => std::thread::sleep(Duration::from_millis(30)),
            }
        }
        Err(OpError::Io(
            "Windows didn't start reporting changes.".into(),
        ))
    }

    fn hear(&mut self) -> Result<Option<FromRecorder>, OpError> {
        let gone = || OpError::Io("The recorder stopped.".into());
        match self {
            Ear::Helper(h) => match h.pipe.poll() {
                Ok(Some(t)) => serde_json::from_str(&t).map(Some).map_err(|_| gone()),
                Ok(None) => Ok(None),
                Err(_) => Err(gone()),
            },
            Ear::Own { said, .. } => match said.try_recv() {
                Ok(m) => Ok(Some(m)),
                Err(std::sync::mpsc::TryRecvError::Empty) => Ok(None),
                Err(_) => Err(gone()),
            },
        }
    }

    fn stop(&self) {
        match self {
            Ear::Helper(h) => {
                let _ = h.pipe.send(STOP);
            }
            Ear::Own { stop, .. } => stop.store(true, std::sync::atomic::Ordering::SeqCst),
        }
    }
}

pub struct Recorder {
    files: Files,
    active: Active,
    ear: Option<Ear>,
    seen: Option<Seen>,
    setup: Option<Program>,
    saved: Instant,
}

impl Recorder {
    pub(crate) fn files() -> Result<Files, OpError> {
        data_dir()
            .map(Files::new)
            .ok_or_else(|| OpError::Io("Windows did not say where app data is kept.".into()))
    }

    /// Starts a recording. Without listening nobody is asked for permission,
    /// and Residue can only compare before and after. [`OpError::AccessDenied`]
    /// when the user said no; nothing was started then.
    pub fn begin(
        setup: Option<&Path>,
        args: Option<&str>,
        listen: Listen,
        step: &dyn Fn(Step),
    ) -> Result<Self, OpError> {
        let files = Self::files()?;
        let view = WindowsView::new();
        if !account::is_desktop_user() {
            return Err(OpError::Refused(
                "Residue runs as another account, so it would record the wrong person's settings."
                    .into(),
            ));
        }
        if files.active().is_some() {
            return Err(OpError::Refused(
                "An earlier recording wasn't finished. Finish or discard it first.".into(),
            ));
        }
        if listen != Listen::No {
            step(Step::AskingForAdmin);
        }
        let ear = match listen {
            Listen::No => None,
            Listen::Yes => Some(Ear::open(view.is_elevated())?),
            Listen::WithHelper => Some(Ear::open(false)?),
        };
        step(Step::Looking);
        let active = Active {
            version: ACTIVE_VERSION,
            started_at: residue_core::time::rfc3339(std::time::SystemTime::now()),
            booted_at: residue_winsys::booted_at(),
            up_seconds: Some(residue_winsys::uptime()),
            setup: setup
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned()),
            setup_path: setup
                .and_then(|p| std::path::absolute(p).ok())
                .map(|p| p.to_string_lossy().into_owned()),
            baseline: look(&view),
        };
        files.begin(&active).map_err(io_error)?;
        step(Step::StartingSetup);
        let program = match setup {
            Some(p) => match rights::open_setup(p, args) {
                Ok(p) => Some(p),
                Err(e) => {
                    files.end();
                    return Err(e);
                }
            },
            None => None,
        };
        Ok(Recorder {
            files,
            active,
            ear,
            seen: None,
            setup: program,
            saved: Instant::now(),
        })
    }

    pub fn setup_name(&self) -> Option<&str> {
        self.active.setup.as_deref()
    }

    fn take(&mut self, m: FromRecorder) {
        if let FromRecorder::Seen { ledger, lost } = m {
            let pid = self.setup.as_ref().map(|p| p.pid).filter(|p| *p != 0);
            let old = self.seen.as_ref().and_then(|s| s.setup_process);
            let setup_process = old.or_else(|| pid.and_then(|p| ledger.last_new(p)));
            self.seen = Some(Seen {
                ledger: *ledger,
                setup_process,
                lost,
            });
        }
    }

    /// Takes in what the listener said since the last time.
    pub fn status(&mut self) -> Status {
        let mut changed = false;
        while let Some(ear) = &mut self.ear {
            match ear.hear() {
                Ok(Some(m)) => {
                    self.take(m);
                    changed = true;
                }
                Ok(None) => break,
                Err(_) => {
                    self.ear = None;
                    if let Some(s) = &mut self.seen {
                        s.lost = s.lost.max(1);
                    }
                }
            }
        }
        if changed && self.saved.elapsed() > Duration::from_secs(10) {
            if let Some(s) = &self.seen {
                let _ = self.files.note(s);
            }
            self.saved = Instant::now();
        }
        let running = self.setup.as_ref().map(|p| p.is_running());
        let children = self.seen.as_ref().and_then(|s| {
            let trail = crate::ledger::Trail {
                setup: Some(s.setup_process?),
                ..Default::default()
            };
            Some(s.ledger.anyone_running(&trail))
        });
        Status {
            busy: match (running, children) {
                (Some(true), _) | (_, Some(true)) => Some(true),
                (Some(false), _) => Some(false),
                _ => None,
            },
            found: self.seen.as_ref().map_or(0, |s| s.ledger.count()),
            listening: self.ear.is_some(),
        }
    }

    /// Ends the recording and saves what it found.
    pub fn finish(mut self, step: &dyn Fn(Step)) -> Result<Output, OpError> {
        step(Step::Comparing);
        if let Some(mut ear) = self.ear.take() {
            // Everything Windows still holds comes in one last message.
            while let Ok(Some(_)) = ear.hear() {}
            ear.stop();
            let since = Instant::now();
            let mut last = false;
            while since.elapsed() < Duration::from_secs(60) {
                match ear.hear() {
                    Ok(Some(m)) => {
                        self.take(m);
                        last = true;
                    }
                    Ok(None) if last => break,
                    Ok(None) => std::thread::sleep(Duration::from_millis(30)),
                    Err(_) => break,
                }
            }
            if !last {
                if let Some(s) = &mut self.seen {
                    s.lost = s.lost.max(1);
                }
            }
        }
        conclude(&self.files, &self.active, self.seen.as_ref(), None)
    }

    /// Ends the recording and keeps nothing. The setup goes on.
    pub fn discard(self) {
        if let Some(ear) = &self.ear {
            ear.stop();
        }
        self.files.end();
    }

    /// A recording that was never finished, because the PC restarted or Residue
    /// was closed.
    pub fn interrupted() -> Option<Active> {
        Self::files().ok()?.active()
    }

    /// Finishes an interrupted recording from what was written down.
    pub fn finish_interrupted() -> Result<Output, OpError> {
        let files = Self::files()?;
        let Some(active) = files.active() else {
            return Ok(Output::default());
        };
        let why = if residue_winsys::restarted_since(&active.booted_at, active.up_seconds) {
            Interruption::Restart
        } else {
            Interruption::Closed
        };
        conclude(&files, &active, files.seen().as_ref(), Some(why))
    }

    pub fn discard_interrupted() {
        if let Ok(f) = Self::files() {
            f.end();
        }
    }
}

/// Looks at the PC, in the person's own places with no more than their usual rights.
pub(crate) fn look(view: &WindowsView) -> Baseline {
    baseline::take_with(view, &mut |look| {
        let done = account::with_usual_rights(|| {
            look();
            Ok(())
        });
        done.is_ok()
    })
}

fn conclude(
    files: &Files,
    active: &Active,
    seen: Option<&Seen>,
    interrupted: Option<Interruption>,
) -> Result<Output, OpError> {
    let view = WindowsView::new();
    let after = look(&view);
    // It comes from a file that any program of the person can change.
    let sound = |s: &&Seen| {
        s.ledger.holds_together() && s.setup_process.is_none_or(|p| p < s.ledger.procs.len())
    };
    let seen = seen.filter(sound);
    // Any program can report a path on the network, and looking at it signs in there.
    let ledger = seen.map(|s| {
        let mut l = s.ledger.clone();
        l.keep_local();
        l
    });
    let input = Input {
        before: &active.baseline,
        after: &after,
        ledger: ledger.as_ref(),
        setup: active.setup.clone(),
        setup_path: active.setup_path.clone(),
        setup_process: seen.and_then(|s| s.setup_process),
        lost: seen.map_or(0, |s| s.lost),
        interrupted,
        finished_at: residue_core::time::rfc3339(std::time::SystemTime::now()),
        own_dirs: own_dirs(),
        auto: None,
    };
    // The record says what is in the folders, so only what the person may see.
    let out = account::with_usual_rights(|| Ok(recording::build(&view, &input)))?;
    for r in &out.records {
        files.save(r.clone()).map_err(io_error)?;
    }
    files.end();
    Ok(out)
}

/// The recorded apps, and whether each is still installed; `None` when that
/// can't be told.
pub fn recorded() -> Vec<(AppRecord, Option<bool>)> {
    let Ok(files) = Recorder::files() else {
        return Vec::new();
    };
    let view = WindowsView::new();
    let list = files.recordings();
    let there = residue_scan::recorded::still_there(&view, &Default::default(), &list);
    list.into_iter().zip(there).collect()
}

pub fn forget(id: &str) -> Result<(), OpError> {
    Recorder::files()?.delete(id).map_err(io_error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use residue_core::trace::{Change, Event};

    const ANN: &str = "S-1-5-21-1-2-3-1001";
    const BOB: &str = "S-1-5-21-1-2-3-1002";

    #[test]
    fn what_another_person_runs_stays_theirs() {
        let mut s = Strangers {
            user: ANN.into(),
            session: 1,
            pids: [300].into(),
            ask: Box::new(|pid| match pid {
                300 | 302 => Some((BOB.into(), 2)),
                310 => Some((ANN.into(), 1)),
                _ => None,
            }),
            asked: (Instant::now(), 0),
            unsure: 0,
            known: Default::default(),
            lost: 0,
            windows: r"C:\Windows".into(),
            install: false,
        };
        let mut lets = |pid, person: Option<&str>, session| {
            let image = r"C:\Tools\a.exe".into();
            let mut e = Event::new(pid, Change::Started { parent: 4, image });
            (e.person, e.session) = (person.map(Into::into), Some(session));
            let first = s.lets(&e);
            assert_eq!(s.lets(&Event::new(pid, Change::Ended)), first);
            first
        };
        assert!(lets(10, Some(ANN), 1) && lets(11, Some("S-1-5-18"), 0));
        assert!(!lets(301, Some(BOB), 2));
        // Windows starts the first program of a person who signs in.
        assert!(!lets(302, Some("S-1-5-18"), 2));
        // Bob's says that Ann's is his.
        assert!(lets(310, Some(BOB), 2) && lets(310, Some(BOB), 3));
        // Ann's program says that these are hers.
        assert!(!lets(300, Some(ANN), 1) && !lets(301, None, 1));
        // The number of one that has ended.
        s.pids.insert(310);
        let image = r"C:\Tools\a.exe".into();
        let mut e = Event::new(310, Change::Started { parent: 4, image });
        e.person = Some(ANN.into());
        assert!(s.lets(&e));
        // Windows isn't asked without end, and then the recording isn't complete.
        assert_eq!(s.unsure, 0);
        s.asked = (Instant::now(), MOST_ASKED);
        (e.person, e.session) = (Some(BOB.into()), Some(2));
        assert!(!s.lets(&e) && s.unsure == 1);
        // The report of its start was lost.
        s.asked = (Instant::now(), 0);
        s.pids.clear();
        let path = r"D:\Work\Merger plan.docx".to_string();
        let made = |pid| {
            let path = path.clone();
            let folder = false;
            Event::new(pid, Change::Created { path, folder })
        };
        s.known.clear();
        assert!(s.lets(&made(310)) && !s.lets(&made(300)));
        assert_eq!(s.unsure, 1);
        // One that has ended can't be asked about, and then the recording isn't complete.
        assert!(!s.lets(&made(999)) && s.unsure == 2);
        // Ann's program said beforehand that this number is hers, and then the report of the
        // real start was lost.
        for (forged_first, whose) in [(true, 300), (false, 300), (true, 310)] {
            (s.asked, s.pids) = ((Instant::now(), 0), Default::default());
            let image = r"C:\Tools\a.exe".into();
            let mut e = Event::new(whose, Change::Started { parent: 4, image });
            (e.person, e.session) = (Some(ANN.into()), Some(1));
            if forged_first {
                assert!(s.lets(&e));
            }
            s.missed(s.lost + 1);
            if !forged_first {
                assert!(s.lets(&e));
            }
            assert_eq!(s.lets(&made(whose)), whose == 310);
        }
        // Of what they install only that they do is known.
        assert!(!s.install);
        // Bob's number is known again (the loop above cleared it), and his setup runs now.
        s.pids = [300].into();
        let image = r"C:\Users\Bob\Downloads\quill-setup.exe".to_string();
        let mut now = vec![(310, 4, r"C:\Tools\a.exe".into()), (300, 4, image)];
        s.leave_out(&mut now);
        assert!(s.install && now.len() == 1);
    }
}
