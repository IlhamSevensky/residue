//! Folder listing and sizes for the leftover-folder check. Junctions,
//! symbolic links and cloud placeholders are never followed or offered.

use std::os::windows::fs::MetadataExt;
use std::time::SystemTime;

use residue_core::inside::{self, CacheFolder, Kind};
use residue_core::system::*;
use residue_core::FolderFacts;

const REPARSE_POINT: u32 = 0x400;
const OFFLINE: u32 = 0x1000;
const RECALL_ON_OPEN: u32 = 0x40000;
const RECALL_ON_DATA_ACCESS: u32 = 0x400000;
const NOT_LOCAL: u32 = REPARSE_POINT | OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS;

/// Stop measuring a folder after this many entries; the size is then unknown.
const MAX_ENTRIES: usize = 200_000;
/// The same for a developer tool's cache, which holds many small files.
const MAX_CACHE_ENTRIES: usize = 3_000_000;

fn days_since(t: SystemTime) -> Option<u32> {
    SystemTime::now()
        .duration_since(t)
        .ok()
        .map(|d| (d.as_secs() / 86_400) as u32)
}

/// The folders directly in `root`, links included and marked as such.
pub fn list(root: &str) -> Result<Vec<DirEntry>, SourceError> {
    let entries = std::fs::read_dir(root).map_err(|e| SourceError::new(e.to_string()))?;
    let mut out = Vec::new();
    for e in entries.flatten() {
        let Ok(md) = std::fs::symlink_metadata(e.path()) else {
            continue;
        };
        if !md.is_dir() && md.file_attributes() & REPARSE_POINT == 0 {
            continue;
        }
        let is_link = md.file_attributes() & NOT_LOCAL != 0;
        if !is_link && !md.is_dir() {
            continue;
        }
        // Newest change of the folder or anything directly in it.
        let mut newest = md.modified().ok();
        if !is_link {
            if let Ok(children) = std::fs::read_dir(e.path()) {
                for c in children.flatten().take(5_000) {
                    if let Ok(t) = c.metadata().and_then(|m| m.modified()) {
                        newest = Some(newest.map_or(t, |n| n.max(t)));
                    }
                }
            }
        }
        out.push(DirEntry {
            path: e.path().to_string_lossy().to_string(),
            name: e.file_name().to_string_lossy().to_string(),
            idle_days: newest.and_then(days_since),
            is_link,
        });
    }
    Ok(out)
}

/// Where in the folder the walk is.
#[derive(Clone, Copy, PartialEq)]
enum Within {
    App,
    /// In the cache folder with this number.
    Cache(usize),
    Settings,
}

#[derive(Default)]
struct Part {
    path: String,
    bytes: u64,
    files: u64,
    newest: Option<SystemTime>,
    /// Something is in it that a cache doesn't have, so it isn't taken for one.
    doubt: bool,
}

fn later(a: Option<SystemTime>, b: SystemTime) -> SystemTime {
    a.map_or(b, |a| a.max(b))
}

/// What is inside a folder right now.
pub fn facts(path: &str) -> Option<FolderFacts> {
    let first = std::fs::read_dir(path).ok()?;
    let cache = residue_core::caches::at(path, &|n| std::env::var(n).ok()).is_some();
    let limit = if cache {
        MAX_CACHE_ENTRIES
    } else {
        MAX_ENTRIES
    };
    let mut out = FolderFacts {
        complete: true,
        ..Default::default()
    };
    let mut newest = std::fs::symlink_metadata(path)
        .ok()
        .and_then(|m| m.modified().ok());
    let mut seen = 0usize;
    let mut parts: Vec<Part> = Vec::new();
    let mut open = Some((first, Within::App));
    let mut stack: Vec<(std::path::PathBuf, Within)> = Vec::new();
    while let Some((entries, within)) = open {
        let part = match within {
            Within::Cache(i) => Some(i),
            _ => None,
        };
        for e in entries {
            seen += 1;
            if seen > limit {
                out.complete = false;
                break;
            }
            // What the folder itself says about a file is much faster to read than
            // the file, and good enough for a cache.
            let of = |e: &std::fs::DirEntry| match cache {
                true => e.metadata(),
                false => std::fs::symlink_metadata(e.path()),
            };
            let Some((e, md)) = e.ok().and_then(|e| of(&e).ok().map(|m| (e, m))) else {
                out.complete = false;
                if let Some(i) = part {
                    parts[i].doubt = true;
                }
                continue;
            };
            if let Ok(t) = md.modified() {
                newest = Some(later(newest, t));
                if let Some(i) = part {
                    parts[i].newest = Some(later(parts[i].newest, t));
                }
            }
            let attrs = md.file_attributes();
            if attrs & NOT_LOCAL != 0 {
                if let Some(i) = part {
                    parts[i].doubt = true;
                }
                // A junction or symbolic link is only a pointer; the rest is
                // a file that has to be downloaded first.
                if !md.is_symlink() {
                    out.cloud += 1;
                }
            } else if md.is_dir() {
                let here = e.path().to_string_lossy().into_owned();
                let there = |p: &str| std::path::Path::new(p).is_dir();
                let deeper = match within {
                    Within::App if cache => Within::App,
                    Within::App if inside::is_cache(&here, &there) => {
                        parts.push(Part {
                            path: here,
                            newest: md.modified().ok(),
                            ..Default::default()
                        });
                        Within::Cache(parts.len() - 1)
                    }
                    Within::App if inside::is_settings_folder(&e.file_name().to_string_lossy()) => {
                        Within::Settings
                    }
                    same => same,
                };
                stack.push((e.path(), deeper));
            } else {
                out.files += 1;
                out.bytes += md.len();
                let kind = inside::kind_of_file(&e.file_name().to_string_lossy());
                if kind == Kind::Personal {
                    out.personal += 1;
                    out.inside.personal += md.len();
                } else if let Some(i) = part {
                    parts[i].bytes += md.len();
                } else if within == Within::Settings || (kind == Kind::Settings && !cache) {
                    out.inside.settings += md.len();
                }
                if let Some(i) = part {
                    parts[i].files += 1;
                    parts[i].doubt |= kind == Kind::Personal;
                }
            }
        }
        open = None;
        if seen > limit {
            break;
        }
        while let Some((dir, w)) = stack.pop() {
            match std::fs::read_dir(&dir) {
                Ok(r) => {
                    open = Some((r, w));
                    break;
                }
                Err(_) => {
                    out.complete = false;
                    if let Within::Cache(i) = w {
                        parts[i].doubt = true;
                    }
                }
            }
        }
    }
    // A folder that wasn't read to its end may hold something else as well.
    parts.retain(|p| !p.doubt && p.bytes > 0 && out.complete);
    parts.sort_by_key(|p| p.path.to_lowercase());
    out.inside.cache = parts.iter().map(|p| p.bytes).sum();
    out.inside.cache_folders = parts
        .into_iter()
        .map(|p| CacheFolder {
            path: p.path,
            bytes: p.bytes,
            files: p.files,
            changed_at: p.newest.map(residue_core::time::rfc3339),
        })
        .collect();
    out.changed_at = newest.map(residue_core::time::rfc3339);
    Some(out)
}
