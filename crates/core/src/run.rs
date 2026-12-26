//! What one run of Residue's window leaves for the next one to read: whether it ended
//! by itself. The text is in the file that keeps a second window from opening.

use serde::{Deserialize, Serialize};

use crate::time::{restarted, Boot};

/// Written while Residue is open, and emptied when it closes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Run {
    pub version: String,
    pub booted_at: String,
    pub up_seconds: Option<u64>,
    /// Where it wrote down an error of its own, just before it ended.
    pub report: Option<String>,
}

/// How the last run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Last {
    /// By itself, or there was none.
    Closed,
    /// Together with Windows, without time to say so.
    WithWindows,
    /// It crashed, ran out of memory or was ended from outside.
    Unexpected(Run),
}

pub fn last(text: &str, now: Boot) -> Last {
    let Ok(run) = serde_json::from_str::<Run>(text) else {
        return Last::Closed;
    };
    let then = Boot {
        at: &run.booted_at,
        up: run.up_seconds,
    };
    // An error of its own came first, whatever happened after it.
    if run.report.is_none() && restarted(then, now) {
        Last::WithWindows
    } else {
        Last::Unexpected(run)
    }
}

/// The text of an error report. It stays on this PC until its owner sends it to
/// someone, so it says where in Residue it went wrong and nothing about the PC: a
/// message that seems to hold a path or a name in quotes is left out.
pub fn report(version: &str, windows: &str, place: &str, message: &str, doing: &str) -> String {
    let private = ['\\', '"', '\'', '`', '@']
        .iter()
        .any(|c| message.contains(*c))
        || message.contains(":/")
        || message.len() > 300;
    let message = if private {
        "(left out, because it may name a file)"
    } else {
        message
    };
    let place = place.replace('\\', "/");
    let place = place
        .find("crates/")
        .or_else(|| place.rfind("src/"))
        .map_or(place.as_str(), |i| &place[i..]);
    format!(
        "Residue closed because of an error in the app itself.\r\n\r\n\
         Version: {version}\r\nWindows: {windows}\r\nDoing: {doing}\r\n\
         Where: {place}\r\nWhat: {message}\r\n\r\n\
         This report has no names of files or apps in it. It was not sent anywhere.\r\n\
         You can attach it to an issue at {}/issues\r\n",
        crate::release::PROJECT
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_that_did_not_end_by_itself_is_noticed() {
        let run = Run {
            version: "0.1.0".into(),
            booted_at: "2026-12-26T08:00:00Z".into(),
            up_seconds: Some(500),
            ..Default::default()
        };
        let text = serde_json::to_string(&run).unwrap();
        let same = Boot {
            at: "2026-12-26T08:00:01Z",
            up: Some(900),
        };
        let later = Boot {
            at: "2026-12-26T09:00:00Z",
            up: Some(20),
        };
        assert_eq!(last("", same), Last::Closed);
        assert_eq!(last(&text, same), Last::Unexpected(run.clone()));
        assert_eq!(last(&text, later), Last::WithWindows);
        let crashed = Run {
            report: Some("x".into()),
            ..run
        };
        let text = serde_json::to_string(&crashed).unwrap();
        assert_eq!(last(&text, later), Last::Unexpected(crashed));
    }

    #[test]
    fn a_report_names_no_files() {
        let r = |place: &str, message: &str| report("0.1.0", "10.0.26100", place, message, "scan");
        let own = r(
            r"D:\a\residue\crates\scan\src\lib.rs:10:5",
            "index out of bounds: the len is 3",
        );
        assert!(own.contains("Where: crates/scan/src/lib.rs:10:5"));
        assert!(own.contains("the len is 3"));
        for message in [r"no such file: C:\Users\Ann\x", "app 'Harbor' is odd"] {
            let r = r(
                r"C:\Users\Ann\.cargo\registry\src\x-1.0\src\y.rs:1:1",
                message,
            );
            assert!(!r.contains("Ann") && !r.contains("Harbor"), "{r}");
        }
    }
}
