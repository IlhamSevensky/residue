//! Residue's own releases: what GitHub says about the newest one, and the file that
//! installs it.
//!
//! The setup file is the program itself, with the recorder behind it and a short ending.
//! The ending says that it is a setup, and holds the fingerprints of both. What gets
//! installed is that program without the rest, so an installed Residue and the portable
//! one are the same file, byte for byte.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Where the project lives. Everything about releases starts with this.
pub const PROJECT: &str = "https://github.com/IlhamSevensky/residue";
/// The newest release; GitHub leaves out drafts and pre-releases here.
pub const FEED: &str = "https://api.github.com/repos/IlhamSevensky/residue/releases/latest";

const MARK: &[u8; 16] = b"RESIDUE-SETUP-02";
/// Both fingerprints, the size of the recorder, and the mark.
pub const ENDING: usize = 32 + 32 + 8 + MARK.len();
/// Far more than Residue has; a bigger file is not one of ours.
pub const MAX_SETUP: u64 = 200 * 1024 * 1024;

/// `1.2.3`. What comes after the numbers, as in staging builds, doesn't count.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Version(pub [u32; 3]);

impl Version {
    pub fn parse(text: &str) -> Option<Self> {
        let plain = text.split(['-', '+']).next()?;
        let mut parts = plain.split('.').map(|p| {
            let digits = !p.is_empty() && p.len() <= 6 && p.bytes().all(|b| b.is_ascii_digit());
            digits.then(|| p.parse().ok()).flatten()
        });
        let v = [parts.next()??, parts.next()??, parts.next()??];
        parts.next().is_none().then_some(Version(v))
    }

    /// This build's.
    pub fn current() -> Self {
        Self::parse(env!("CARGO_PKG_VERSION")).unwrap_or_default()
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let [a, b, c] = self.0;
        write!(f, "{a}.{b}.{c}")
    }
}

impl From<Version> for String {
    fn from(v: Version) -> String {
        v.to_string()
    }
}

impl TryFrom<String> for Version {
    type Error = String;
    fn try_from(s: String) -> Result<Self, String> {
        Version::parse(&s).ok_or_else(|| format!("not a version: {s}"))
    }
}

/// One file of a release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Download {
    pub url: String,
    pub size: u64,
    /// As GitHub counted it when the file was uploaded, in hex.
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Newest {
    pub version: Version,
    #[serde(default)]
    pub setup: Option<Download>,
    /// `whats-new.json` of that version.
    #[serde(default)]
    pub news: Option<Download>,
}

impl Newest {
    /// The release's page.
    pub fn page(&self) -> String {
        format!("{PROJECT}/releases/tag/v{}", self.version)
    }

    /// The text about what is new, only from its own place in this release. This record is
    /// kept in the person's settings, where any program can write another address.
    pub fn news_from(&self, base: &str) -> Option<&Download> {
        let place = format!("{base}/releases/download/v{}/whats-new.json", self.version);
        self.news.as_ref().filter(|d| d.url == place)
    }
}

/// The setup file's name in a release.
pub fn setup_name(v: Version) -> String {
    format!("Residue-Setup-{v}.exe")
}

/// The portable program's name in a release.
pub fn portable_name(v: Version) -> String {
    format!("Residue-Portable-{v}.exe")
}

/// Reads GitHub's answer. Files are taken only by their exact name and only from
/// below `base`, which is the project's address except in tests.
pub fn read(answer: &str, base: &str) -> Result<Newest, String> {
    #[derive(Deserialize)]
    struct Asset {
        name: String,
        #[serde(default)]
        size: u64,
        #[serde(default)]
        digest: Option<String>,
        browser_download_url: String,
    }
    #[derive(Deserialize)]
    struct Release {
        tag_name: String,
        #[serde(default)]
        draft: bool,
        #[serde(default)]
        prerelease: bool,
        #[serde(default)]
        assets: Vec<Asset>,
    }
    let r: Release = serde_json::from_str(answer).map_err(|_| "an answer Residue can't read")?;
    let version = r
        .tag_name
        .strip_prefix('v')
        .and_then(Version::parse)
        .filter(|v| r.tag_name == format!("v{v}") && !r.draft && !r.prerelease)
        .ok_or("no released version")?;
    let from = format!("{base}/releases/download/{}/", r.tag_name);
    let file = |name: &str| {
        let a = r.assets.iter().find(|a| a.name == name)?;
        let sha256 = a.digest.as_deref()?.strip_prefix("sha256:")?;
        let hex = sha256.len() == 64 && sha256.bytes().all(|b| b.is_ascii_hexdigit());
        let ours = a.browser_download_url == format!("{from}{name}");
        (hex && ours && a.size > 0 && a.size <= MAX_SETUP).then(|| Download {
            url: a.browser_download_url.clone(),
            size: a.size,
            sha256: sha256.to_lowercase(),
        })
    };
    Ok(Newest {
        version,
        setup: file(&setup_name(version)),
        news: file("whats-new.json"),
    })
}

pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// What [`hex`] made a text of. `None` for anything else.
pub fn unhex(text: &str) -> Option<Vec<u8>> {
    let pairs = (0..text.len()).step_by(2);
    pairs
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect()
}

/// What a setup file holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Packed<'a> {
    pub program: &'a [u8],
    /// The service that records apps on its own.
    pub recorder: &'a [u8],
}

/// Makes the setup file out of the programs.
pub fn pack(p: Packed) -> Vec<u8> {
    let size = (p.recorder.len() as u64).to_le_bytes();
    let prints = [sha256(p.program), sha256(p.recorder)].concat();
    [p.program, p.recorder, &prints, &size, MARK].concat()
}

/// Whether these last bytes of a file say that it is a setup.
pub fn is_setup(ending: &[u8]) -> bool {
    ending.len() >= ENDING && ending.ends_with(MARK)
}

/// The programs inside a setup file. `None` when it isn't a setup or is damaged.
pub fn unpack(setup: &[u8]) -> Option<Packed<'_>> {
    if !is_setup(setup) {
        return None;
    }
    let (programs, ending) = setup.split_at(setup.len() - ENDING);
    let size = u64::from_le_bytes(ending[64..72].try_into().ok()?);
    let at = programs.len().checked_sub(usize::try_from(size).ok()?)?;
    let (program, recorder) = programs.split_at(at);
    let whole = |bytes: &[u8], print: &[u8]| bytes.starts_with(b"MZ") && print == sha256(bytes);
    let good = whole(program, &ending[..32]) && whole(recorder, &ending[32..64]);
    good.then_some(Packed { program, recorder })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number() {
        let v = |s: &str| Version::parse(s).unwrap();
        assert!(v("0.10.0") > v("0.9.9"));
        assert!(v("1.0.0") > v("0.99.0"));
        assert_eq!(v("0.1.0-staging+abc1234"), v("0.1.0"));
        for bad in [
            "",
            "1.2",
            "1.2.3.4",
            "v1.2.3",
            "1.2.x",
            "1..2",
            "1.2.99999999",
        ] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
    }

    fn answer(tag: &str, name: &str, url: &str, digest: &str) -> String {
        format!(
            r#"{{"tag_name":"{tag}","draft":false,"prerelease":false,"assets":[
            {{"name":"{name}","size":9,"digest":"{digest}","browser_download_url":"{url}"}}]}}"#
        )
    }

    #[test]
    fn only_the_projects_own_files_count() {
        let sha = "ab".repeat(32);
        let good = format!("sha256:{sha}");
        let name = "Residue-Setup-0.2.0.exe";
        let url = format!("{PROJECT}/releases/download/v0.2.0/{name}");
        let n = read(&answer("v0.2.0", name, &url, &good), PROJECT).unwrap();
        assert_eq!(n.version, Version([0, 2, 0]));
        assert_eq!(n.setup.as_ref().unwrap().sha256, sha);
        assert_eq!(n.page(), format!("{PROJECT}/releases/tag/v0.2.0"));
        let news = |url: String| {
            let mut n = n.clone();
            n.news = Some(Download {
                url,
                size: 9,
                sha256: sha.clone(),
            });
            n.news_from(PROJECT).is_some()
        };
        assert!(news(format!(
            "{PROJECT}/releases/download/v0.2.0/whats-new.json"
        )));
        assert!(!news("https://orbit.example/whats-new.json".into()));
        assert!(!news(format!(
            "{PROJECT}/releases/download/v0.1.0/whats-new.json"
        )));
        let none = |tag, name, url: &str, digest: &str| {
            read(&answer(tag, name, url, digest), PROJECT)
                .unwrap()
                .setup
                .is_none()
        };
        // Another place, another name, no fingerprint.
        assert!(none("v0.2.0", name, "https://example.com/x.exe", &good));
        assert!(none("v0.2.0", "Residue-Setup-0.3.0.exe", &url, &good));
        assert!(none("v0.2.0", name, &url, "md5:12"));
        assert!(none("v0.2.0", name, &url, "sha256:12"));
        for bad in ["0.2.0", "v0.2.0-beta", "latest"] {
            assert!(read(&answer(bad, name, &url, &good), PROJECT).is_err());
        }
        assert!(read("{}", PROJECT).is_err() && read("no", PROJECT).is_err());
        let early = answer("v0.2.0", name, &url, &good)
            .replace(r#""prerelease":false"#, r#""prerelease":true"#);
        assert!(read(&early, PROJECT).is_err());
    }

    #[test]
    fn a_setup_holds_both_programs_exactly() {
        let inside = Packed {
            program: b"MZ the program",
            recorder: b"MZ the service",
        };
        let setup = pack(inside);
        assert_eq!(unpack(&setup), Some(inside));
        assert!(is_setup(&setup[setup.len() - ENDING..]));
        assert!(!is_setup(inside.program) && unpack(inside.program).is_none());
        // Somewhere in one of the programs, in the size, or cut off at the front.
        for i in [
            5,
            inside.program.len() + 5,
            setup.len() - 24,
            setup.len() - 17,
        ] {
            let mut damaged = setup.clone();
            damaged[i] ^= 1;
            assert!(is_setup(&damaged) && unpack(&damaged).is_none(), "{i}");
        }
        assert!(unpack(&setup[1..]).is_none());
        assert!(unpack(&setup[setup.len() - ENDING..]).is_none());
    }
}
