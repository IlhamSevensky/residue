//! What the app and its administrator helper say to each other, one JSON text
//! per line.

use residue_core::app::AppRecord;
use residue_core::Target;
use residue_quarantine::{Manifest, OpError, Picked};
use serde::{Deserialize, Serialize};

/// The one thing a helper is started for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Job {
    Remove {
        group: String,
        picked: Vec<Picked>,
        /// The record of the uninstalled app these items are from. The helper
        /// still sees for itself that the app is gone and nobody else uses them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        app: Option<Box<AppRecord>>,
    },
    /// All items when `items` is `None`.
    Restore {
        batch: String,
        items: Option<Vec<u32>>,
    },
    Delete {
        batch: String,
    },
    /// Deletes a removal whose record is damaged.
    Discard {
        batch: String,
    },
    /// Writes down what an interrupted removal really did.
    Settle {
        batch: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FromHelper {
    Phase(Phase),
    Progress(Manifest),
    Done(Result<Reply, OpError>),
}

/// The only thing the app says after the job.
pub const STOP: &str = "stop";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reply {
    /// The record as it is afterwards; none after a permanent deletion.
    pub manifest: Option<Manifest>,
    /// Items that could not be restored, by number.
    pub problems: Vec<(u32, OpError)>,
}

/// What is going on, for the progress screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// Scanning again right before the removal.
    Checking,
    /// Windows shows its administrator question.
    AskingForAdmin,
    Working,
}

/// How a caller follows and stops a job.
pub trait Watch {
    fn phase(&self, _: Phase) {}
    /// The record so far, after every change.
    fn progress(&self, _: &Manifest) {}
    fn stop(&self) -> bool {
        false
    }
}

/// Watches nothing.
pub struct Quiet;
impl Watch for Quiet {}

/// What became of a removal.
#[derive(Debug, Clone, Default)]
pub struct Outcome {
    pub group: String,
    /// One record per quarantine that was used.
    pub records: Vec<Manifest>,
    /// Items that never reached a record, with the reason.
    pub refused: Vec<(Picked, OpError)>,
}

/// What points to something goes before the thing itself, folders last.
pub fn in_order(mut picked: Vec<Picked>) -> Vec<Picked> {
    picked.sort_by_key(|p| match p.target {
        Target::Task { .. } => 0,
        Target::Service { .. } => 1,
        Target::RegValue { .. } => 2,
        Target::Shortcut { .. } | Target::File { .. } => 3,
        Target::RegKey { .. } => 4,
        Target::Folder { .. } => 5,
    });
    picked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_one_line_and_come_back() {
        let done = FromHelper::Done(Err(OpError::InUse(vec!["a\nb".into()])));
        let text = serde_json::to_string(&done).unwrap();
        assert!(!text.contains('\n'));
        assert_eq!(serde_json::from_str::<FromHelper>(&text).unwrap(), done);
        let job = Job::Restore {
            batch: "x".into(),
            items: Some(vec![1]),
        };
        let text = serde_json::to_string(&job).unwrap();
        assert_eq!(serde_json::from_str::<Job>(&text).unwrap(), job);
    }
}
