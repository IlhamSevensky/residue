//! How an uninstall ended, and the records kept of it.
//!
//! The uninstaller's own answer is only a hint. What counts is whether the app
//! is still among the installed apps, and not being able to read that is never
//! taken for "gone".

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use residue_core::app::{AppRecord, AppSource, RecordState};

/// What became of an uninstall.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Uninstalled {
    /// Gone: what it left behind can be reviewed.
    Gone,
    /// Windows finishes at the next restart.
    NeedsRestart,
    /// Its own entry is gone, but these are the same app and still installed.
    OthersLeft(Vec<String>),
    /// Still installed, with the reason as far as it is known.
    NotUninstalled(String),
    /// The user stopped waiting; the uninstaller may still be at work.
    StillRunning,
}

/// What someone should know before an app is uninstalled.
#[derive(Debug, Clone)]
pub struct Before {
    pub record: AppRecord,
    /// Its programs that run right now, by file name.
    pub running: Vec<String>,
}

/// How waiting for the uninstaller ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// It ended, with this code when there is one.
    Ended(Option<u32>),
    /// The user said no to Windows' administrator question.
    NotAllowed,
    /// The user stopped waiting.
    Left,
}

/// Decides from the answer, the installed apps (`None`: could not be read) and
/// whether Windows has changes to this app waiting for a restart.
pub fn judge(
    source: AppSource,
    answer: Answer,
    installed: Option<bool>,
    waiting_for_restart: bool,
    others: Vec<String>,
) -> Uninstalled {
    let by_msi = source == AppSource::WindowsInstaller;
    // 3010: a restart is needed. 1641: one was started. Other installers use
    // these two codes in the same way.
    let restart = waiting_for_restart || matches!(answer, Answer::Ended(Some(3010 | 1641)));
    match (installed, answer) {
        (Some(false), _) if restart => Uninstalled::NeedsRestart,
        (Some(false), _) if !others.is_empty() => Uninstalled::OthersLeft(others),
        (Some(false), _) => Uninstalled::Gone,
        (_, Answer::Left) => Uninstalled::StillRunning,
        (_, Answer::NotAllowed) => {
            Uninstalled::NotUninstalled("Administrator permission was not given.".into())
        }
        (None, _) => Uninstalled::NotUninstalled(
            "Windows' list of installed apps can't be read right now.".into(),
        ),
        (Some(true), Answer::Ended(_)) if restart => Uninstalled::NeedsRestart,
        (Some(true), Answer::Ended(code)) => Uninstalled::NotUninstalled(match code {
            Some(1602) if by_msi => "The uninstall was canceled.".into(),
            Some(1618) if by_msi => {
                "Another installation is running. Finish that one first, then try again.".into()
            }
            Some(0) | None => "The uninstaller closed, but the app is still installed.".into(),
            Some(c) => format!(
                "The uninstaller stopped before it finished (code {}).",
                c as i32
            ),
        }),
    }
}

/// The records of apps, one file each.
#[derive(Debug, Clone)]
pub struct Records {
    dir: PathBuf,
}

impl Records {
    pub fn new(data_dir: &Path) -> Self {
        Records {
            dir: data_dir.join("apps"),
        }
    }

    pub fn save(&self, r: &AppRecord) -> io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let path = self.dir.join(AppRecord::file_name(&r.app.id));
        // Whole or not at all: a half-written record would be lost knowledge.
        let new = path.with_extension("new");
        let text = serde_json::to_string_pretty(r).map_err(io::Error::other)?;
        {
            use std::io::Write;
            let mut f = fs::File::create(&new)?;
            f.write_all(text.as_bytes())?;
            f.sync_all()?;
        }
        fs::rename(&new, &path)
    }

    pub fn load(&self, id: &str) -> Option<AppRecord> {
        let text = fs::read_to_string(self.dir.join(AppRecord::file_name(id))).ok()?;
        AppRecord::from_json(&text).filter(|r| r.app.id.eq_ignore_ascii_case(id))
    }

    pub fn all(&self) -> Vec<AppRecord> {
        let mut out: Vec<AppRecord> = fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
            .filter_map(|e| AppRecord::from_json(&fs::read_to_string(e.path()).ok()?))
            .collect();
        out.sort_by(|a, b| b.recorded_at.cmp(&a.recorded_at));
        out
    }

    /// Uninstalls whose end Residue has not seen.
    pub fn unfinished(&self) -> Vec<AppRecord> {
        let mut all = self.all();
        all.retain(|r| {
            matches!(
                r.state,
                RecordState::Uninstalling | RecordState::AwaitingRestart { .. }
            )
        });
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use residue_core::app::{AppIdentity, RecordOrigin};

    #[test]
    fn the_installed_apps_have_the_last_word() {
        use Answer::*;
        use AppSource::*;
        let no = |u: Uninstalled| matches!(u, Uninstalled::NotUninstalled(_));
        // An error code, and gone all the same.
        assert_eq!(
            judge(Classic, Ended(Some(5)), Some(false), false, vec![]),
            Uninstalled::Gone
        );
        // "Success", and still there.
        assert!(no(judge(
            Classic,
            Ended(Some(0)),
            Some(true),
            false,
            vec![]
        )));
        // Unreadable is not gone, whatever the uninstaller says.
        assert!(no(judge(Classic, Ended(Some(0)), None, false, vec![])));
        assert!(no(judge(Classic, NotAllowed, Some(true), false, vec![])));
        assert!(no(judge(
            WindowsInstaller,
            Ended(Some(1602)),
            Some(true),
            false,
            vec![]
        )));
        for (answer, installed, waiting) in [
            (Ended(Some(3010)), Some(false), false),
            (Ended(Some(1641)), Some(true), false),
            (Ended(Some(0)), Some(false), true),
        ] {
            assert_eq!(
                judge(WindowsInstaller, answer, installed, waiting, vec![]),
                Uninstalled::NeedsRestart
            );
        }
        assert_eq!(
            judge(Steam, Left, Some(true), false, vec![]),
            Uninstalled::StillRunning
        );
        // Its line is gone, but the same app has another one.
        let other = vec!["Harbor".to_string()];
        assert_eq!(
            judge(Store, Ended(Some(0)), Some(false), false, other.clone()),
            Uninstalled::OthersLeft(other)
        );
        // Stopped waiting just after it was done.
        assert_eq!(
            judge(Steam, Left, Some(false), false, vec![]),
            Uninstalled::Gone
        );
    }

    #[test]
    fn records_are_kept_per_app() {
        let dir = std::env::temp_dir().join(format!("residue-records-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let records = Records::new(&dir);
        assert!(records.all().is_empty());
        let make = |id: &str, state| {
            let app = AppIdentity {
                id: id.into(),
                name: id.into(),
                publisher: String::new(),
                version: String::new(),
                source: AppSource::Classic,
                all_users: true,
            };
            let mut r = AppRecord::new(app, RecordOrigin::BeforeUninstall, "2026".into());
            r.state = state;
            r
        };
        let a = make("HKLM:64:A", RecordState::Uninstalling);
        let b = make(
            "HKLM:64:B",
            RecordState::Gone {
                without_uninstaller: false,
            },
        );
        records.save(&a).unwrap();
        records.save(&b).unwrap();
        records.save(&b).unwrap();
        assert_eq!(records.all().len(), 2);
        assert_eq!(records.unfinished(), [a]);
        assert_eq!(records.load("hklm:64:b"), Some(b.clone()));
        // A damaged file is left out, not a reason to fail.
        fs::write(dir.join("apps").join(AppRecord::file_name(&b.app.id)), "{").unwrap();
        assert_eq!(records.load("HKLM:64:B"), None);
        assert_eq!(records.all().len(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }
}
