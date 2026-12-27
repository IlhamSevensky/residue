//! What the person set in Residue, and when it last asked for a new version.

use std::path::Path;
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use crate::keep;
use crate::release::{Newest, Version};
use crate::time::{rfc3339, seconds_between};

/// How long to wait before asking again by itself, and before a new version that was
/// put off with Later is shown again.
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Look for a new version once a day.
    pub check_for_updates: bool,
    /// Ask for administrator permission when Residue opens.
    pub start_as_admin: bool,
    /// `en` or `id`. The app falls back to English for one that it doesn't know.
    pub language: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<String>,
    /// The newest version at the last look.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub newest: Option<Newest>,
    /// When the graphics card last failed to draw the window.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drawing_failed_at: Option<String>,
    /// The version put off with Later, and when.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub later: Option<(Version, String)>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            check_for_updates: true,
            start_as_admin: true,
            language: "en".into(),
            checked_at: None,
            newest: None,
            drawing_failed_at: None,
            later: None,
        }
    }
}

/// Whether less than `days` have passed since `then`. A time in the future, from a
/// clock that was wrong, doesn't count.
fn within(days: u32, then: &str, now: SystemTime) -> bool {
    let time = (DAY * days).as_secs() as i64;
    seconds_between(then, now).is_some_and(|s| (0..time).contains(&s))
}

fn within_a_day(then: &str, now: SystemTime) -> bool {
    within(1, then, now)
}

impl Settings {
    /// The defaults when there is no file, or one that can't be read.
    pub fn load(dir: &Path) -> Self {
        keep::read(&dir.join(FILE), Self::parse).or_new()
    }

    fn parse(text: &[u8]) -> Option<Self> {
        serde_json::from_slice(text).ok()
    }

    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        let text = serde_json::to_vec_pretty(self)?;
        keep::write(&dir.join(FILE), &text, |b| Self::parse(b).is_some())
    }

    /// Whether to draw without the graphics card: for a week after it failed. By then
    /// the driver may work again.
    pub fn draw_simply(&self, now: SystemTime) -> bool {
        let failed = self.drawing_failed_at.as_deref();
        failed.is_some_and(|t| within(7, t, now))
    }

    /// Whether it is time to look for a new version without being asked.
    pub fn check_is_due(&self, now: SystemTime) -> bool {
        let lately = self
            .checked_at
            .as_deref()
            .is_some_and(|t| within_a_day(t, now));
        self.check_for_updates && !lately
    }

    /// Notes that Residue looked, and what it found. A look that failed counts too, so
    /// that it never asks more than once a day by itself.
    pub fn checked(&mut self, found: Option<Newest>, now: SystemTime) {
        self.checked_at = Some(rfc3339(now));
        if found.is_some() {
            self.newest = found;
        }
    }

    /// The new version to tell about, unless it was put off today.
    pub fn to_show(&self, mine: Version, now: SystemTime) -> Option<&Newest> {
        let newest = self.newest.as_ref().filter(|n| n.version > mine)?;
        let put_off = self
            .later
            .as_ref()
            .is_some_and(|(v, at)| *v == newest.version && within_a_day(at, now));
        (!put_off).then_some(newest)
    }
}

pub const FILE: &str = "settings.json";

#[cfg(test)]
mod tests {
    use super::*;

    fn newest(v: [u32; 3]) -> Newest {
        Newest {
            version: Version(v),
            setup: None,
            news: None,
        }
    }

    #[test]
    fn looks_once_a_day_and_only_when_on() {
        let now = SystemTime::now();
        let mut s = Settings::default();
        assert!(s.check_is_due(now));
        s.checked(Some(newest([0, 1, 0])), now);
        assert!(!s.check_is_due(now + DAY / 2));
        assert!(s.check_is_due(now + DAY + DAY / 24));
        // The clock was a year ahead at the last look.
        assert!(s.check_is_due(now - DAY));
        s.check_for_updates = false;
        assert!(!s.check_is_due(now + DAY * 9));
    }

    #[test]
    fn a_version_put_off_comes_back_the_next_day() {
        let now = SystemTime::now();
        let mine = Version([0, 1, 0]);
        let mut s = Settings::default();
        s.checked(Some(newest([0, 1, 0])), now);
        assert!(s.to_show(mine, now).is_none());
        s.checked(Some(newest([0, 2, 0])), now);
        assert!(s.to_show(mine, now).is_some());
        s.later = Some((Version([0, 2, 0]), rfc3339(now)));
        assert!(s.to_show(mine, now + DAY / 2).is_none());
        assert!(s.to_show(mine, now + DAY * 2).is_some());
        // A newer one than the one put off.
        s.checked(Some(newest([0, 3, 0])), now);
        assert!(s.to_show(mine, now).is_some());
    }

    #[test]
    fn a_damaged_file_gives_the_defaults() {
        let dir = std::env::temp_dir().join(format!("residue-settings-{}", std::process::id()));
        let s = Settings {
            start_as_admin: false,
            ..Default::default()
        };
        s.save(&dir).unwrap();
        assert_eq!(Settings::load(&dir), s);
        std::fs::write(dir.join(FILE), "{").unwrap();
        assert_eq!(Settings::load(&dir), Settings::default());
        std::fs::write(dir.join(FILE), r#"{"later":null,"new thing":1}"#).unwrap();
        assert_eq!(Settings::load(&dir), Settings::default());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn simple_drawing_lasts_a_week() {
        let at = |days: u64| SystemTime::UNIX_EPOCH + DAY * (20_000 + days as u32);
        let mut s = Settings::default();
        assert!(!s.draw_simply(at(0)));
        s.drawing_failed_at = Some(rfc3339(at(0)));
        assert!(s.draw_simply(at(0)) && s.draw_simply(at(6)));
        assert!(!s.draw_simply(at(8)));
    }
}
