//! The administrator helper: this same program, started once more by Windows
//! after the user said yes. It takes one job, checks everything for itself, does
//! it and ends. It never touches the user's own items, because its HKCU and
//! AppData may be another account's.

use std::cell::{Cell, RefCell};

use residue_quarantine::{digest, Ended, Manifest, OpError, Scope};
use residue_winops::pipe::Pipe;

use crate::engine::Engine;
use crate::message::*;

pub const HELPER_ARG: &str = "--administrator-helper";

/// The job itself goes through the pipe; its fingerprint is on the command line
/// that the user agreed to, so it can't be swapped afterwards.
pub(crate) fn command_line(pipe: &str, job: &str) -> String {
    format!("{HELPER_ARG} {pipe} {}", digest(job.as_bytes()))
}

/// Runs the helper when the command line asks for one. Call it first in `main`,
/// and end the program with the returned code.
pub fn run_if_helper() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [flag, pipe, sha] if flag == HELPER_ARG => Some(match run(pipe, sha) {
            Ok(()) => 0,
            Err(_) => 1,
        }),
        [flag, ..] if flag == HELPER_ARG => Some(1),
        _ => None,
    }
}

struct Link {
    pipe: RefCell<Pipe>,
    stop: Cell<bool>,
    why: RefCell<Ended>,
}

impl Link {
    fn say(&self, m: &FromHelper) {
        let sent = serde_json::to_string(m)
            .map_err(|e| OpError::Io(e.to_string()))
            .and_then(|t| self.pipe.borrow().send(&t));
        if sent.is_err() {
            // Nobody listens any more: finish the item at hand, then stop.
            self.stop.set(true);
        }
    }
}

impl Watch for Link {
    fn phase(&self, p: Phase) {
        self.say(&FromHelper::Phase(p));
    }
    fn progress(&self, m: &Manifest) {
        self.say(&FromHelper::Progress(m.clone()));
    }
    fn share(&self, done: f32, what: &str) {
        self.say(&FromHelper::Share(done, what.to_string()));
    }
    fn before_last(&self) -> Result<(), OpError> {
        self.say(&FromHelper::BeforeLast);
        let answer = self.pipe.borrow_mut().wait();
        match answer.map(|l| serde_json::from_str(&l)) {
            Ok(Ok(ToHelper::Go)) => Ok(()),
            _ => Err(OpError::Refused("Stopped.".into())),
        }
    }
    fn stop(&self) -> bool {
        match self.pipe.borrow_mut().poll() {
            Ok(Some(line)) => {
                if let Ok(ToHelper::Stop(why)) = serde_json::from_str(&line) {
                    self.why.replace(why);
                    self.stop.set(true);
                }
            }
            Ok(None) => {}
            Err(_) => self.stop.set(true),
        }
        self.stop.get()
    }
    fn why(&self) -> Ended {
        self.why.borrow().clone()
    }
}

fn run(pipe: &str, sha: &str) -> Result<(), OpError> {
    let mut pipe = Pipe::connect(pipe)?;
    // The command line alone proves nothing: a program of the person's could start this helper
    // with a job of its own and wait for the person to say yes to Windows. So the helper does
    // the chosen job only when Residue's own file made the pipe, not some other program.
    if !pipe.made_by_our_program()? {
        return Err(OpError::Refused(
            "This administrator step was not started by Residue.".into(),
        ));
    }
    let text = pipe.wait()?;
    let link = Link {
        pipe: RefCell::new(pipe),
        stop: Cell::new(false),
        // What it is when the app is gone without a word.
        why: RefCell::new(Ended::Closed),
    };
    let result = if digest(text.as_bytes()) == sha {
        serde_json::from_str::<Job>(&text)
            .map_err(|_| OpError::Refused("The request is damaged.".into()))
            .and_then(|job| {
                let engine = Engine::new();
                if !engine.is_elevated() {
                    return Err(OpError::Refused(
                        "Windows did not give administrator permission.".into(),
                    ));
                }
                engine.run_here(Scope::Machine, job, &link)
            })
    } else {
        Err(OpError::Refused("The request was changed.".into()))
    };
    link.say(&FromHelper::Done(result));
    // Give the app time to read the answer before the pipe closes.
    for _ in 0..200 {
        if link.pipe.borrow_mut().poll().is_err() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    Ok(())
}
