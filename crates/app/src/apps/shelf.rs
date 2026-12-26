//! What the Apps screens need: the real thing on Windows, made-up apps elsewhere.
use residue_core::app::*;
use residue_core::Report;
use residue_removal::{Before, OpError, Uninstalled};
use residue_scan::apps::AppList;

/// What these screens need: the real thing on Windows, made-up apps elsewhere.
pub(super) trait Shelf {
    fn apps(&self) -> AppList;
    fn before(&self, app: &InstalledApp) -> Before;
    fn run(
        &self,
        app: &InstalledApp,
        record: &mut AppRecord,
        stop: &dyn Fn() -> bool,
    ) -> Result<Uninstalled, OpError>;
    fn without_uninstaller(&self, record: &mut AppRecord) -> Result<(), OpError>;
    fn report(&self, record: &AppRecord) -> Report;
    fn freed(&self, record: &AppRecord) -> (u64, u64);
    /// Other versions of the app that are still installed.
    fn beside(&self, record: &AppRecord) -> Vec<String>;
    fn catch_up(&self) -> Vec<AppRecord>;
}

#[cfg(windows)]
impl Shelf for residue_removal::Uninstaller {
    fn apps(&self) -> AppList {
        self.apps()
    }
    fn before(&self, app: &InstalledApp) -> Before {
        self.before(app)
    }
    fn run(
        &self,
        app: &InstalledApp,
        record: &mut AppRecord,
        stop: &dyn Fn() -> bool,
    ) -> Result<Uninstalled, OpError> {
        self.run(app, record, stop)
    }
    fn without_uninstaller(&self, record: &mut AppRecord) -> Result<(), OpError> {
        self.without_uninstaller(record)
    }
    fn report(&self, record: &AppRecord) -> Report {
        self.report(record)
    }
    fn freed(&self, record: &AppRecord) -> (u64, u64) {
        self.freed(record)
    }
    fn beside(&self, record: &AppRecord) -> Vec<String> {
        self.others(record).beside
    }
    fn catch_up(&self) -> Vec<AppRecord> {
        self.catch_up()
    }
}

#[cfg(windows)]
pub(super) fn shelf() -> Option<impl Shelf> {
    residue_removal::Uninstaller::new()
}

#[cfg(not(windows))]
pub(super) fn shelf() -> Option<impl Shelf> {
    Some(super::fake::Fake)
}
