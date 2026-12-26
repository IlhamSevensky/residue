//! Runs a recording on Windows: looks at the PC, asks for the listener, starts
//! the setup, and puts the pieces together at the end.
//!
//! The setup is started by the app itself, as Explorer would, so it runs with
//! the permissions it would have without Residue and shows its own questions.
//! Only the listener is started as administrator. It changes nothing and ends
//! with the recording, or when the app is gone.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use residue_core::app::AppRecord;
use residue_core::channel::Channel;
use residue_core::system::SystemView;
use residue_quarantine::OpError;
use residue_winops::account::{self, folder};
use residue_winops::launch::{self, Program};
use residue_winops::pipe::{Helper, Pipe};
use residue_winsys::trace::{Ask, Trace};
use residue_winsys::WindowsView;
use serde::{Deserialize, Serialize};

use crate::baseline;
use crate::ledger::Ledger;
use crate::recording::{self, Input, Interruption, Output};
use crate::store::{Active, Files, Seen, ACTIVE_VERSION};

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
        ledger: Ledger,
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

fn session_name() -> String {
    format!("{} recorder", Channel::current().app_name())
}

/// The listener itself: takes Windows' reports in and hands out what they come
/// to, until `go_on` says no.
fn listen(
    user: &str,
    mut tell: impl FnMut(FromRecorder) -> bool,
    mut go_on: impl FnMut() -> bool,
) -> Result<(), OpError> {
    let (tx, rx) = channel();
    let trace = Trace::start(&session_name(), user, Ask::default(), tx).map_err(io_error)?;
    let mut ledger = Ledger::new(&residue_winsys::processes());
    if !tell(FromRecorder::Ready) {
        return Ok(());
    }
    let mut last = Instant::now();
    let mut told = ledger.count();
    let mut open = true;
    while open {
        open = go_on();
        if let Ok(e) = rx.recv_timeout(Duration::from_millis(50)) {
            ledger.take(e);
            rx.try_iter().for_each(|e| ledger.take(e));
        }
        if open && last.elapsed() > TELL && ledger.count() != told {
            open = tell(FromRecorder::Seen {
                ledger: ledger.clone(),
                lost: trace.lost(),
            });
            told = ledger.count();
            last = Instant::now();
        }
    }
    let lost = trace.finish();
    rx.try_iter().for_each(|e| ledger.take(e));
    tell(FromRecorder::Seen { ledger, lost });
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
            let exe = std::env::current_exe().map_err(io_error)?;
            Ear::Helper(Helper::start(&exe, |pipe| {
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

/// Whether to find out who makes what.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Listen {
    /// Only compare before and after. Nobody is asked for permission.
    No,
    Yes,
    /// Uses the administrator helper even when it isn't needed, to test it.
    WithHelper,
}

/// What is being done while a recording starts or ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Looking,
    AskingForAdmin,
    StartingSetup,
    Comparing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    /// Whether the setup, or something it started, still runs. `None` when that
    /// can't be told.
    pub busy: Option<bool>,
    /// Files, folders and keys seen so far.
    pub found: usize,
    /// Whether Residue can see which program makes what.
    pub listening: bool,
}

pub struct Recorder {
    files: Files,
    active: Active,
    ear: Option<Ear>,
    seen: Option<Seen>,
    setup: Option<Program>,
    saved: Instant,
}

/// Asks Windows how long it has been running.
fn restarted_since(booted_at: &str) -> bool {
    let now = residue_winsys::booted_at();
    let secs = |t: &str| residue_core::time::seconds(t);
    match (secs(booted_at), secs(&now)) {
        // The clock can be set right in between, so allow for some minutes.
        (Some(a), Some(b)) => (a - b).abs() > 180,
        _ => true,
    }
}

impl Recorder {
    fn files() -> Result<Files, OpError> {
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
            setup: setup
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned()),
            baseline: baseline::take(&view),
        };
        files.begin(&active).map_err(io_error)?;
        step(Step::StartingSetup);
        let program = match setup {
            Some(p) => match launch::open(p, args) {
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
            let setup_process = old.or_else(|| pid.and_then(|p| ledger.first_new(p)));
            self.seen = Some(Seen {
                ledger,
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
        let why = if restarted_since(&active.booted_at) {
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

fn conclude(
    files: &Files,
    active: &Active,
    seen: Option<&Seen>,
    interrupted: Option<Interruption>,
) -> Result<Output, OpError> {
    let view = WindowsView::new();
    let after = baseline::take(&view);
    let own_dirs = [
        data_dir(),
        folder("ProgramData").map(|p| PathBuf::from(p).join(Channel::current().data_dir_name())),
    ];
    let out = recording::build(
        &view,
        &Input {
            before: &active.baseline,
            after: &after,
            ledger: seen.map(|s| &s.ledger),
            setup: active.setup.clone(),
            setup_process: seen.and_then(|s| s.setup_process),
            lost: seen.map_or(0, |s| s.lost),
            interrupted,
            finished_at: residue_core::time::rfc3339(std::time::SystemTime::now()),
            own_dirs: own_dirs
                .into_iter()
                .flatten()
                .map(|p| p.to_string_lossy().into_owned())
                .collect(),
        },
    );
    for r in &out.records {
        files.save(r.clone()).map_err(io_error)?;
    }
    files.end();
    Ok(out)
}

/// The recorded apps, and whether each is still installed.
pub fn recorded() -> Vec<(AppRecord, bool)> {
    let Ok(files) = Recorder::files() else {
        return Vec::new();
    };
    let view = WindowsView::new();
    let ids = recording::installed_ids(&view);
    files
        .records()
        .into_iter()
        .filter(|r| !r.installs.is_empty())
        .map(|r| {
            let there = recording::still_installed(&r, ids.as_deref(), &view);
            (r, there)
        })
        .collect()
}

pub fn forget(id: &str) -> Result<(), OpError> {
    Recorder::files()?.delete(id).map_err(io_error)
}
