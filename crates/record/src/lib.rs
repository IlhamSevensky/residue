//! Install recording: what an installation added to this PC, and who made it.
//!
//! See `docs/install-recording.md`.
#![forbid(unsafe_code)]

pub mod auto;
pub mod baseline;
pub mod recording;
pub mod store;
pub use residue_watch::ledger;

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

/// What the recorder is doing, for the Record screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Automatic {
    Off,
    On,
    /// Something is being installed now: the setup's file name, and since when, in
    /// milliseconds since 1970.
    Busy {
        setup: String,
        since: u64,
    },
    /// It is switched on, but doesn't run or can't listen.
    Trouble,
}

#[cfg(windows)]
mod engine;
#[cfg(windows)]
mod pickup;
#[cfg(windows)]
pub use engine::*;
#[cfg(windows)]
pub use pickup::*;
