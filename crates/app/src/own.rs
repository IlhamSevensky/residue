//! What the window needs to install, update and remove Residue itself: the real thing
//! on Windows, and a made-up one elsewhere, so the screens can be worked on anywhere.

#[cfg(windows)]
pub use residue_removal::own::*;

#[cfg(not(windows))]
pub use fake::*;

/// The dates of the real one are kept out of the pictures: only words and pauses.
#[cfg(not(windows))]
#[allow(dead_code)]
mod fake {
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use residue_core::release::{self, Download, Newest, Version};
    use residue_removal::{Held, OpError, Watch};

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Role {
        Setup,
        Installed,
        Portable,
    }

    #[derive(Debug, Clone)]
    pub struct Installed {
        pub dir: String,
        pub version: String,
    }

    impl Installed {
        pub fn exe(&self) -> PathBuf {
            Path::new(&self.dir).join("residue.exe")
        }
        pub fn is_there(&self) -> bool {
            set("RESIDUE_PREVIEW_DRIVE_GONE").is_none()
        }
        pub fn drive_is_there(&self) -> bool {
            self.is_there()
        }
    }

    #[derive(Debug, Clone)]
    pub struct Place {
        pub dir: String,
        pub free: Option<u64>,
        pub note: Option<String>,
    }

    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub struct Holding {
        pub items: usize,
        pub removals: usize,
        pub bytes: u64,
    }

    pub struct Open;

    /// A made-up situation, from the environment.
    fn set(name: &str) -> Option<String> {
        std::env::var(name).ok()
    }

    pub fn role() -> Role {
        match set("RESIDUE_PREVIEW_ROLE").as_deref() {
            Some("setup") => Role::Setup,
            Some("installed") => Role::Installed,
            _ => Role::Portable,
        }
    }
    pub fn installed() -> Option<Installed> {
        set("RESIDUE_PREVIEW_INSTALLED").map(|version| Installed {
            dir: r"C:\Program Files\Residue".into(),
            version,
        })
    }
    pub fn is_running_in(_: &str) -> bool {
        set("RESIDUE_PREVIEW_OPEN").is_some()
    }
    pub fn usual_place() -> String {
        r"C:\Program Files\Residue".into()
    }
    pub fn place_in(chosen: &str) -> Result<Place, OpError> {
        if chosen.starts_with('E') {
            return Err(OpError::Refused("Drive E is formatted as exFAT, which can't keep other programs from changing Residue. Choose a drive formatted as NTFS.".into()));
        }
        let elsewhere = chosen.starts_with('D');
        Ok(Place {
            dir: if elsewhere {
                r"D:\Residue".into()
            } else {
                chosen.into()
            },
            free: Some(if elsewhere { 412 } else { 83 } << 30),
            note: elsewhere.then(|| {
                r"Other programs can change D:\Apps, so Residue goes in D:\Residue instead.".into()
            }),
        })
    }
    pub fn no_older(_: &str) -> Result<(), OpError> {
        Ok(())
    }
    pub fn can_ask() -> bool {
        false
    }
    pub fn is_elevated() -> bool {
        set("RESIDUE_PREVIEW_ADMIN").is_some()
    }
    pub fn restart_as_admin(_: &str) -> Result<bool, OpError> {
        Ok(false)
    }
    pub fn start_again(_: &Path, _: &str) -> Result<(), OpError> {
        Ok(())
    }
    pub fn open_program(_: &Path) -> Result<(), OpError> {
        Ok(())
    }
    pub fn open(_: &str) -> Result<(), OpError> {
        Ok(())
    }
    pub fn mark_open() -> Option<Open> {
        Some(Open)
    }
    pub fn another_is_open() -> bool {
        false
    }
    pub fn stays() -> Option<String> {
        set("RESIDUE_PREVIEW_STAYS")
    }
    pub fn has_machine_part() -> bool {
        true
    }
    pub fn holding() -> Holding {
        match set("RESIDUE_PREVIEW_HELD") {
            Some(_) => Holding {
                items: 14,
                removals: 3,
                bytes: 3_435_973_836,
            },
            None => Holding::default(),
        }
    }
    pub fn delete_own_file(_: Role) -> Result<(), OpError> {
        Ok(())
    }

    fn work(watch: &dyn Watch, steps: &[&str]) -> Result<(), OpError> {
        for (i, s) in steps.iter().enumerate() {
            watch.share((i + 1) as f32 / (steps.len() + 1) as f32, s);
            std::thread::sleep(Duration::from_millis(700));
        }
        match set("RESIDUE_PREVIEW_TROUBLE") {
            Some(why) => Err(OpError::Refused(why)),
            None => Ok(()),
        }
    }
    /// What was chosen in setup.
    #[derive(Debug, Clone, Copy)]
    pub struct Wanted<'a> {
        pub dir: &'a str,
        pub desktop: bool,
        pub record: Option<bool>,
    }
    pub fn install(wanted: &Wanted, watch: &dyn Watch) -> Result<Option<OpError>, OpError> {
        let mut steps = vec!["Copying the program…", "Adding Residue to the Start menu…"];
        if wanted.record == Some(true) {
            steps.push("Starting the recorder…");
        }
        work(watch, &steps)?;
        let not_recording = || OpError::Refused("The recorder doesn't start.".into());
        Ok(set("RESIDUE_PREVIEW_NOT_RECORDING").map(|_| not_recording()))
    }
    pub fn record_apps(on: bool, _: &dyn Watch) -> Result<(), OpError> {
        use residue_record::Automatic;
        std::thread::sleep(Duration::from_millis(700));
        crate::tape::pretend(if on { Automatic::On } else { Automatic::Off });
        Ok(())
    }
    pub fn uninstall(
        _: Role,
        _: Held,
        _: Option<Holding>,
        _: bool,
        watch: &dyn Watch,
    ) -> Result<(), OpError> {
        work(watch, &["Closing Residue…", "Removing Residue…"])
    }
    pub fn update(watch: &dyn Watch) -> Result<(), OpError> {
        work(watch, &["Downloading the new version…"])
    }

    pub fn can_update() -> bool {
        set("RESIDUE_PREVIEW_NEWEST").is_some()
    }
    pub fn look() -> Result<Option<Newest>, OpError> {
        std::thread::sleep(Duration::from_millis(300));
        let version = set("RESIDUE_PREVIEW_NEWEST").and_then(|v| Version::parse(&v));
        let file = Download {
            url: release::PROJECT.into(),
            size: 1,
            sha256: String::new(),
        };
        Ok(version.map(|version| Newest {
            version,
            setup: Some(file.clone()),
            news: Some(file),
        }))
    }
    pub fn news_of(n: &Newest) -> Result<String, OpError> {
        Ok(format!(
            r#"{{"releases":[{{"version":"{}","released":true,"date":"2027-01-20","added":[{{"en":"Scan results can be searched by app name.","id":"Hasil pemindaian bisa dicari berdasarkan nama aplikasi."}}],"fixed":[{{"en":"A folder that was open in another program is no longer reported as missing.","id":"Folder yang sedang dibuka program lain tidak lagi dilaporkan hilang."}}]}}]}}"#,
            n.version
        ))
    }
}
