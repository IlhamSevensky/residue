//! What the window needs to record an installation: the real recorder on Windows,
//! and a made-up one elsewhere, so the screens can be worked on and tested anywhere.

use std::path::Path;

use residue_core::app::AppRecord;
use residue_record::recording::Output;
use residue_record::{Automatic, Status, Step};
use residue_removal::OpError;

/// The recorded apps, and whether each is still installed, if that can be told.
pub type Recorded = Vec<(AppRecord, Option<bool>)>;

/// A recording that was never finished: the setup's name, and when it started.
pub struct Unfinished {
    pub setup: Option<String>,
    pub started_at: String,
}

#[cfg(windows)]
mod here {
    use super::*;
    use residue_record::{Listen, Recorder};

    pub struct Tape(Recorder);

    impl Tape {
        /// [`OpError::AccessDenied`] when the user said no to listening.
        pub fn begin(
            setup: Option<&Path>,
            listen: bool,
            step: &dyn Fn(Step),
        ) -> Result<Self, OpError> {
            let listen = if listen { Listen::Yes } else { Listen::No };
            Recorder::begin(setup, None, listen, step).map(Tape)
        }
        pub fn status(&mut self) -> Status {
            self.0.status()
        }
        pub fn finish(self, step: &dyn Fn(Step)) -> Result<Output, OpError> {
            self.0.finish(step)
        }
        pub fn discard(self) {
            self.0.discard();
        }
    }

    pub fn recorded() -> Recorded {
        residue_record::recorded()
    }
    pub fn forget(id: &str) -> Result<(), OpError> {
        residue_record::forget(id)
    }
    pub fn automatic() -> Automatic {
        residue_record::automatic()
    }
    /// Saves what the service has recorded, and returns how many apps that are.
    pub fn pick_up() -> usize {
        residue_record::pick_up().len()
    }
    pub fn seen(id: &str) {
        residue_record::seen(id);
    }
    pub fn unfinished() -> Option<Unfinished> {
        Recorder::interrupted().map(|a| Unfinished {
            setup: a.setup,
            started_at: a.started_at,
        })
    }
    pub fn finish_unfinished() -> Result<Output, OpError> {
        Recorder::finish_interrupted()
    }
    pub fn discard_unfinished() {
        Recorder::discard_interrupted();
    }
}

#[cfg(not(windows))]
mod here {
    //! Records nothing. `RESIDUE_PREVIEW_RECORD` holds words that change what
    //! happens: `none` starts without recorded apps, `no` refuses permission and
    //! `cut` starts with an unfinished recording.

    use super::*;
    use residue_core::app::*;
    use residue_core::{Evidence, EvidenceKind, FolderFacts, Hive, RegView, Target};
    use std::sync::Mutex;
    use std::time::{Duration, Instant, SystemTime};

    static KEPT: Mutex<Option<Recorded>> = Mutex::new(None);
    static CUT: Mutex<Option<bool>> = Mutex::new(None);
    static AUTOMATIC: Mutex<Automatic> = Mutex::new(Automatic::On);

    fn wants(word: &str) -> bool {
        std::env::var("RESIDUE_PREVIEW_RECORD").is_ok_and(|v| v.split(',').any(|w| w == word))
    }

    fn pause() {
        let ms = std::env::var("RESIDUE_PREVIEW_PACE")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(400);
        std::thread::sleep(Duration::from_millis(ms));
    }

    /// What the recorder is doing from now on.
    pub fn pretend(now: Automatic) {
        *AUTOMATIC.lock().unwrap() = now;
    }

    fn made_up(name: &str, version: &str, heard: bool) -> AppRecord {
        let app = AppIdentity {
            id: format!("HKLM:64:{name}"),
            name: name.into(),
            publisher: "Harbor Works".into(),
            version: version.into(),
            source: AppSource::Classic,
            all_users: true,
        };
        let now = residue_core::time::rfc3339(SystemTime::now());
        let mut r = AppRecord::new(app, RecordOrigin::InstallRecording, now.clone());
        let item = |target, kind, detail: &str, mb: u64| RecordItem {
            doubted: false,
            target,
            evidence: vec![Evidence::new(kind, detail)],
            used_by: vec![],
            contents: (mb > 0).then(|| FolderFacts {
                bytes: mb * 1_048_576,
                files: 12,
                complete: true,
                ..Default::default()
            }),
        };
        let folder = |p: String| Target::Folder { path: p };
        r.items = vec![
            item(
                folder(format!(r"C:\Program Files\{name}")),
                EvidenceKind::CreatedDuringInstall,
                "Created by the installer on 2026-12-26",
                214,
            ),
            item(
                Target::RegKey {
                    hive: Hive::LocalMachine,
                    view: RegView::Native64,
                    key: format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{name}"),
                },
                EvidenceKind::UninstallEntry,
                "The app's line in Installed apps",
                0,
            ),
            item(
                Target::Service {
                    name: "HarborUpdate".into(),
                },
                EvidenceKind::LinkedDuringInstall,
                "Added on 2026-12-26 and uses C:\\Program Files\\Harbor Sketch\\update.exe",
                0,
            ),
        ];
        if heard {
            r.items.push(item(
                folder(r"C:\Users\Ann\AppData\Local\sailor".into()),
                EvidenceKind::CreatedDuringInstall,
                "Created by the installer on 2026-12-26",
                38,
            ));
        } else {
            r.not_read = vec!["Recorded without administrator permission".into()];
        }
        r.unconfirmed = vec![item(
            folder(r"C:\ProgramData\cfgcache".into()),
            EvidenceKind::AppearedDuringInstall,
            "Appeared during the installation, but Residue couldn't see which program created it",
            1,
        )];
        r.installs = vec![InstallNote {
            started_at: now.clone(),
            finished_at: now,
            setup: Some(format!("{name} Setup.exe")),
            setup_path: None,
            version: version.into(),
            complete: heard,
            automatic: false,
        }];
        r
    }

    fn with<T>(f: impl FnOnce(&mut Recorded) -> T) -> T {
        let mut kept = KEPT.lock().unwrap();
        f(kept.get_or_insert_with(|| {
            if wants("none") {
                return Vec::new();
            }
            let mut on_its_own = made_up("Orbit Player", "5.1", true);
            on_its_own.installs[0].automatic = true;
            on_its_own.unseen = true;
            vec![
                (on_its_own, Some(true)),
                (made_up("Harbor Sketch", "4.2", true), Some(true)),
                (made_up("Quillmark", "1.9", false), Some(true)),
                (made_up("Tideline Player", "3.0.1", true), Some(false)),
            ]
        }))
    }

    pub struct Tape {
        since: Instant,
        listen: bool,
    }

    impl Tape {
        pub fn begin(_: Option<&Path>, listen: bool, step: &dyn Fn(Step)) -> Result<Self, OpError> {
            if listen {
                step(Step::AskingForAdmin);
                pause();
                if wants("no") {
                    return Err(OpError::AccessDenied);
                }
            }
            step(Step::Looking);
            pause();
            Ok(Tape {
                since: Instant::now(),
                listen,
            })
        }
        pub fn status(&mut self) -> Status {
            let ms = self.since.elapsed().as_millis() as usize;
            Status {
                busy: Some(ms < 1500),
                found: if self.listen { (ms / 50).min(31) } else { 0 },
                listening: self.listen,
            }
        }
        pub fn finish(self, step: &dyn Fn(Step)) -> Result<Output, OpError> {
            step(Step::Comparing);
            pause();
            let r = made_up("Harbor Sketch", "4.3", self.listen);
            with(|k| {
                k.retain(|(o, _)| o.app.id != r.app.id);
                k.insert(0, (r.clone(), Some(true)));
            });
            Ok(Output {
                records: vec![r],
                left_out: 3,
            })
        }
        pub fn discard(self) {}
    }

    pub fn recorded() -> Recorded {
        with(|k| k.clone())
    }
    pub fn forget(id: &str) -> Result<(), OpError> {
        with(|k| k.retain(|(r, _)| r.app.id != id));
        Ok(())
    }
    pub fn automatic() -> Automatic {
        AUTOMATIC.lock().unwrap().clone()
    }
    pub fn pick_up() -> usize {
        0
    }
    pub fn seen(id: &str) {
        with(|k| {
            for (r, _) in k.iter_mut().filter(|(r, _)| r.app.id == id) {
                r.unseen = false;
            }
        });
    }
    pub fn unfinished() -> Option<Unfinished> {
        let mut cut = CUT.lock().unwrap();
        cut.get_or_insert_with(|| wants("cut")).then(|| Unfinished {
            setup: Some("Harbor Sketch Setup.exe".into()),
            started_at: residue_core::time::rfc3339(SystemTime::now()),
        })
    }
    pub fn finish_unfinished() -> Result<Output, OpError> {
        discard_unfinished();
        Tape {
            since: Instant::now(),
            listen: true,
        }
        .finish(&|_| {})
    }
    pub fn discard_unfinished() {
        *CUT.lock().unwrap() = Some(false);
    }
}

pub use here::*;
