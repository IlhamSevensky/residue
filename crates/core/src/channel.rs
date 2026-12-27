//! Staging and production builds look different and keep their data apart, so a
//! test build on the same PC can never mix its reports, history or quarantine
//! with the real app's.
//!
//! Only the Release workflow sets `RESIDUE_CHANNEL=prod`. Every other build,
//! local ones included, is staging.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    Staging,
    Prod,
}

impl Channel {
    /// The channel this binary was built for.
    pub const fn current() -> Self {
        match option_env!("RESIDUE_CHANNEL") {
            Some(c) if is_prod(c) => Channel::Prod,
            _ => Channel::Staging,
        }
    }

    /// Name shown to people: window title, CLI header, About.
    pub const fn app_name(self) -> &'static str {
        match self {
            Channel::Prod => "Residue",
            Channel::Staging => "Residue Staging",
        }
    }

    /// Folder under %LOCALAPPDATA% for reports, history and quarantine.
    pub const fn data_dir_name(self) -> &'static str {
        self.app_name()
    }

    /// Name of the service that records apps, for Windows and in the name of its account.
    pub const fn service_name(self) -> &'static str {
        match self {
            Channel::Prod => "ResidueRecorder",
            Channel::Staging => "ResidueStagingRecorder",
        }
    }

    /// File name of the service's program, which lies next to Residue's.
    pub const fn recorder_name(self) -> &'static str {
        match self {
            Channel::Prod => "residue-recorder.exe",
            Channel::Staging => "residue-recorder-staging.exe",
        }
    }

    /// File name of the program as it is shipped.
    pub const fn exe_name(self) -> &'static str {
        match self {
            Channel::Prod => "residue.exe",
            Channel::Staging => "residue-staging.exe",
        }
    }
}

const fn is_prod(c: &str) -> bool {
    let b = c.as_bytes();
    b.len() == 4 && b[0] == b'p' && b[1] == b'r' && b[2] == b'o' && b[3] == b'd'
}

/// Version as shown and written to reports: `0.1.0` for prod,
/// `0.1.0-staging+abc1234` for staging (`+local` when built outside CI).
pub fn version() -> String {
    let base = env!("CARGO_PKG_VERSION");
    match Channel::current() {
        Channel::Prod => base.to_string(),
        Channel::Staging => {
            let commit = option_env!("RESIDUE_COMMIT").unwrap_or("local");
            let short: String = commit.chars().take(7).collect();
            format!("{base}-staging+{short}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_builds_are_staging() {
        // Tests never run with RESIDUE_CHANNEL=prod outside the Release workflow,
        // which only checks that prod builds name themselves Residue.
        match Channel::current() {
            Channel::Staging => {
                assert_eq!(Channel::current().app_name(), "Residue Staging");
                assert!(version().contains("-staging+"));
            }
            Channel::Prod => {
                assert_eq!(Channel::current().app_name(), "Residue");
                assert!(!version().contains("staging"));
            }
        }
        assert_eq!(Channel::Prod.exe_name(), "residue.exe");
        assert_eq!(Channel::Staging.data_dir_name(), "Residue Staging");
        assert!(is_prod("prod") && !is_prod("production") && !is_prod("staging"));
    }
}
