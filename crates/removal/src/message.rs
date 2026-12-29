//! What the app and its administrator helper say to each other, one JSON text
//! per line.

use residue_core::app::AppRecord;
use residue_core::Target;
use residue_quarantine::{Ended, Manifest, OpError, Picked};
use serde::{Deserialize, Serialize};

/// The one thing a helper is started for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Job {
    Remove {
        /// The person's own half of the same removal.
        #[serde(default)]
        partner: Option<String>,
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
    /// Installs the Residue inside this very setup file.
    Install {
        dir: String,
        desktop: bool,
        /// Whether apps are recorded on their own from now on.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        record: Option<bool>,
        /// Of the setup file, so that no other file can take its place meanwhile.
        sha256: String,
    },
    /// Downloads the newest Residue and installs it over the installed one.
    Update {
        /// Where a test keeps its releases; staging builds only.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        feed: Option<String>,
        /// The Residue that asks, which may stay open.
        from: u32,
    },
    /// Switches the recording of new apps on or off.
    Record {
        on: bool,
    },
    /// Takes out what Residue has outside the person's own folders.
    Uninstall {
        held: Held,
        /// The removals that the person was told about; no other one is deleted for good.
        #[serde(default)]
        batches: Vec<String>,
        /// The program too, when it is installed.
        program: bool,
        /// Everything that is of use once Residue is installed again stays.
        keep: bool,
        /// The Residue that asks, which may stay open.
        from: u32,
    },
}

/// What happens to the items in Quarantine when Residue goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Held {
    /// Nobody was asked, because it is empty. If it isn't, nothing is done.
    Empty,
    /// They stay where they are, for a Residue that is installed again.
    Stay,
    Restore,
    Delete,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FromHelper {
    Phase(Phase),
    Progress(Manifest),
    Share(f32, String),
    /// Everything but the last step is done; the helper waits for [`ToHelper`].
    BeforeLast,
    Done(Result<Reply, OpError>),
}

/// What the app may say after the job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToHelper {
    /// Finish the item at hand, then stop, for this reason.
    Stop(Ended),
    /// The answer to [`FromHelper::BeforeLast`].
    Go,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reply {
    /// The record as it is afterwards; none after a permanent deletion.
    pub manifest: Option<Manifest>,
    /// Items that could not be restored, by number.
    pub problems: Vec<(u32, OpError)>,
    /// What went wrong with something that is no reason to go back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aside: Option<OpError>,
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
    /// How far an installation is, from 0 to 1, and what it is doing.
    fn share(&self, _: f32, _: &str) {}
    /// The caller's own part, right before the step after which nothing can be done
    /// again. An error ends the job there.
    fn before_last(&self) -> Result<(), OpError> {
        Ok(())
    }
    fn stop(&self) -> bool {
        false
    }
    /// Why, once [`Watch::stop`] says yes.
    fn why(&self) -> Ended {
        Ended::Asked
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
