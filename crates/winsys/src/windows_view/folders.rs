//! Folder listing and sizes for the leftover-folder check. Junctions,
//! symbolic links and cloud placeholders are never followed or offered.

use std::collections::HashMap;
use std::fs::{DirEntry, ReadDir};
use std::os::windows::fs::MetadataExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use residue_core::inside::{self, CacheFolder, Kind};
use residue_core::system::{self, SourceError};
use residue_core::FolderFacts;
use windows::Win32::Foundation::{ERROR_NO_TOKEN, HANDLE};
use windows::Win32::Security::{TOKEN_IMPERSONATE, TOKEN_QUERY};
use windows::Win32::System::Threading::{GetCurrentThread, OpenThreadToken, SetThreadToken};

const REPARSE_POINT: u32 = 0x400;
const OFFLINE: u32 = 0x1000;
const RECALL_ON_OPEN: u32 = 0x40000;
const RECALL_ON_DATA_ACCESS: u32 = 0x400000;
const NOT_LOCAL: u32 = REPARSE_POINT | OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS;

/// Stop measuring a folder after this many entries; the size is then unknown.
const MAX_ENTRIES: usize = 200_000;
/// The same for a developer tool's cache, which holds many small files.
const MAX_CACHE_ENTRIES: usize = 3_000_000;
/// A walk that sees more entries than this is shared by several workers.
const ALONE: usize = 1_000;
const MAX_WORKERS: usize = 8;
/// How many entries of one folder a worker takes at once.
const AT_ONCE: usize = 256;

fn days_since(t: SystemTime) -> Option<u32> {
    SystemTime::now()
        .duration_since(t)
        .ok()
        .map(|d| (d.as_secs() / 86_400) as u32)
}

/// The folders directly in `root`, links included and marked as such.
pub fn list(root: &str) -> Result<Vec<system::DirEntry>, SourceError> {
    let entries = std::fs::read_dir(root).map_err(|e| SourceError::new(e.to_string()))?;
    let mut out = Vec::new();
    for e in entries.flatten() {
        // What the folder says of an entry is enough to pass over the files in it.
        let is_file =
            |m: &std::fs::Metadata| !m.is_dir() && m.file_attributes() & REPARSE_POINT == 0;
        if e.metadata().is_ok_and(|m| is_file(&m)) {
            continue;
        }
        let Ok(md) = std::fs::symlink_metadata(e.path()) else {
            continue;
        };
        let is_link = md.file_attributes() & NOT_LOCAL != 0;
        if !is_link && !md.is_dir() {
            continue;
        }
        out.push(system::DirEntry {
            path: e.path().to_string_lossy().to_string(),
            name: e.file_name().to_string_lossy().to_string(),
            is_link,
        });
    }
    Ok(out)
}

/// Days since a folder, or anything directly in it, last changed.
pub fn idle_days(path: &str) -> Option<u32> {
    let md = std::fs::symlink_metadata(path).ok()?;
    let mut newest = md.modified().ok();
    if md.file_attributes() & NOT_LOCAL == 0 {
        let children = std::fs::read_dir(path).into_iter().flatten().flatten();
        for c in children.take(5_000) {
            newest = newest.max(c.metadata().and_then(|m| m.modified()).ok());
        }
    }
    newest.and_then(days_since)
}

/// Where in the folder the walk is.
#[derive(Clone, PartialEq)]
enum Within {
    App,
    /// In the cache folder with this path.
    Cache(Arc<str>),
    Settings,
}

#[derive(Default)]
struct Part {
    bytes: u64,
    files: u64,
    newest: Option<SystemTime>,
    /// Something is in it that a cache doesn't have, so it isn't taken for one.
    doubt: bool,
}

/// What one worker saw. Every number is a sum or the latest time, so it doesn't matter
/// which worker saw what.
#[derive(Default)]
struct Seen {
    facts: FolderFacts,
    newest: Option<SystemTime>,
    /// The latest time that a file was written.
    written: Option<SystemTime>,
    parts: HashMap<Arc<str>, Part>,
    /// Something could not be read.
    gap: bool,
}

impl Seen {
    fn part(&mut self, within: &Within) -> Option<&mut Part> {
        match within {
            Within::Cache(path) => Some(self.parts.entry(path.clone()).or_default()),
            _ => None,
        }
    }

    fn missed(&mut self, within: &Within) {
        self.gap = true;
        if let Some(part) = self.part(within) {
            part.doubt = true;
        }
    }

    fn add(&mut self, other: Seen) {
        let (a, b) = (&mut self.facts, other.facts);
        a.bytes += b.bytes;
        a.files += b.files;
        a.cloud += b.cloud;
        a.personal += b.personal;
        a.inside.personal += b.inside.personal;
        a.inside.settings += b.inside.settings;
        self.newest = self.newest.max(other.newest);
        self.written = self.written.max(other.written);
        self.gap |= other.gap;
        for (path, b) in other.parts {
            let a = self.parts.entry(path).or_default();
            a.bytes += b.bytes;
            a.files += b.files;
            a.newest = a.newest.max(b.newest);
            a.doubt |= b.doubt;
        }
    }
}

enum Job {
    Folder(PathBuf, Within),
    /// Some of a folder's entries, for one that holds many.
    Entries(Vec<DirEntry>, Within),
}

#[derive(Default)]
struct Jobs {
    waiting: Vec<Job>,
    /// How many workers are on a job, which can still bring new ones.
    busy: usize,
}

/// One walk through a folder, by one or more workers.
struct Walk {
    /// It is a developer tool's cache.
    cache: bool,
    limit: usize,
    seen: AtomicUsize,
    jobs: Mutex<Jobs>,
    more: Condvar,
}

/// A worker is on a job for as long as this is there.
struct Busy<'a>(&'a Walk);

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        let mut jobs = self.0.jobs();
        jobs.busy -= 1;
        if jobs.busy == 0 && jobs.waiting.is_empty() {
            self.0.more.notify_all();
        }
    }
}

impl Walk {
    fn jobs(&self) -> MutexGuard<'_, Jobs> {
        self.jobs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn add(&self, job: Job) {
        self.jobs().waiting.push(job);
        self.more.notify_one();
    }

    /// The next job; none when everything is done.
    fn next(&self) -> Option<(Job, Busy<'_>)> {
        let mut jobs = self.jobs();
        loop {
            if let Some(job) = jobs.waiting.pop() {
                jobs.busy += 1;
                return Some((job, Busy(self)));
            }
            if jobs.busy == 0 {
                return None;
            }
            jobs = self.more.wait(jobs).unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn is_over_limit(&self) -> bool {
        self.seen.load(Relaxed) > self.limit
    }

    /// Works until nothing is left, or until it has seen `enough` entries.
    fn work(&self, enough: usize) -> Seen {
        let mut out = Seen::default();
        while self.seen.load(Relaxed) < enough {
            let Some((job, _busy)) = self.next() else {
                break;
            };
            match job {
                // Left in the queue, it would keep the others going.
                _ if self.is_over_limit() => {}
                Job::Folder(path, within) => match std::fs::read_dir(&path) {
                    Ok(entries) => self.folder(entries, &within, &mut out),
                    Err(_) => out.missed(&within),
                },
                Job::Entries(entries, within) => {
                    for e in entries {
                        self.entry(&e, &within, &mut out);
                    }
                }
            }
        }
        out
    }

    fn folder(&self, entries: ReadDir, within: &Within, out: &mut Seen) {
        let mut few = Vec::new();
        for e in entries {
            if self.seen.fetch_add(1, Relaxed) >= self.limit {
                return;
            }
            match e {
                Ok(e) => few.push(e),
                Err(_) => out.missed(within),
            }
            if few.len() == AT_ONCE {
                self.add(Job::Entries(std::mem::take(&mut few), within.clone()));
            }
        }
        for e in few {
            self.entry(&e, within, out);
        }
    }

    fn entry(&self, e: &DirEntry, within: &Within, out: &mut Seen) {
        // What the folder itself says about a file is much faster to read than the file,
        // and good enough for a cache.
        let md = match self.cache {
            true => e.metadata(),
            false => std::fs::symlink_metadata(e.path()),
        };
        let Ok(md) = md else {
            return out.missed(within);
        };
        let changed = md.modified().ok();
        out.newest = out.newest.max(changed);
        if let Some(part) = out.part(within) {
            part.newest = part.newest.max(changed);
        }
        if md.file_attributes() & NOT_LOCAL != 0 {
            if let Some(part) = out.part(within) {
                part.doubt = true;
            }
            // A junction or symbolic link is only a pointer; the rest is a file that has
            // to be downloaded first.
            if !md.is_symlink() {
                out.facts.cloud += 1;
            }
            return;
        }
        let name = e.file_name();
        let name = name.to_string_lossy();
        if md.is_dir() {
            let deeper = match within {
                Within::App if !self.cache => {
                    let here = e.path().to_string_lossy().into_owned();
                    let there = |p: &str| std::path::Path::new(p).is_dir();
                    if inside::is_cache(&here, &there) {
                        let cache = Within::Cache(here.into());
                        if let Some(part) = out.part(&cache) {
                            part.newest = changed;
                        }
                        cache
                    } else if inside::is_settings_folder(&name) {
                        Within::Settings
                    } else {
                        Within::App
                    }
                }
                same => same.clone(),
            };
            return self.add(Job::Folder(e.path(), deeper));
        }
        out.written = out.written.max(changed);
        out.facts.files += 1;
        out.facts.bytes += md.len();
        let kind = inside::kind_of_file(&name);
        if kind == Kind::Personal {
            out.facts.personal += 1;
            out.facts.inside.personal += md.len();
        } else if *within == Within::Settings
            || (*within == Within::App && kind == Kind::Settings && !self.cache)
        {
            out.facts.inside.settings += md.len();
        }
        if let Some(part) = out.part(within) {
            part.files += 1;
            match kind {
                Kind::Personal => part.doubt = true,
                _ => part.bytes += md.len(),
            }
        }
    }
}

/// What is inside a folder right now.
pub fn facts(path: &str) -> Option<FolderFacts> {
    // What is behind a link is somewhere else, and can be another person's.
    if std::fs::symlink_metadata(path).ok()?.is_symlink() {
        return None;
    }
    // A folder that can't be opened at all has no facts.
    let first = std::fs::read_dir(path).ok()?;
    let cache = residue_core::caches::at(path, &crate::places::variable).is_some();
    let walk = Walk {
        cache,
        limit: if cache {
            MAX_CACHE_ENTRIES
        } else {
            MAX_ENTRIES
        },
        seen: AtomicUsize::new(0),
        jobs: Mutex::default(),
        more: Condvar::new(),
    };
    let mut all = Seen::default();
    walk.folder(first, &Within::App, &mut all);
    // Most folders are small and done before other workers would have started.
    all.add(walk.work(ALONE));
    if !walk.jobs().waiting.is_empty() {
        let workers = std::thread::available_parallelism().map_or(1, |n| n.get().min(MAX_WORKERS));
        // They read with the rights that this thread has now, which can be less than the
        // program's own.
        let rights = &Rights::now();
        let walk = &walk;
        std::thread::scope(|s| {
            let others: Vec<_> = (1..workers)
                .map(|_| {
                    s.spawn(move || match rights.take() {
                        true => walk.work(usize::MAX),
                        false => Seen::default(),
                    })
                })
                .collect();
            all.add(walk.work(usize::MAX));
            for other in others {
                match other.join() {
                    Ok(seen) => all.add(seen),
                    Err(_) => all.gap = true,
                }
            }
        });
    }
    Some(sum_up(path, all, walk.is_over_limit()))
}

/// The rights that a thread has for now instead of the program's own, for another thread.
enum Rights {
    Own,
    Borrowed(OwnedHandle),
    /// Windows didn't say.
    Unknown,
}

impl Rights {
    fn now() -> Self {
        let mut token = HANDLE::default();
        // SAFETY: a live out pointer, and a handle that Windows made for us.
        unsafe {
            let access = TOKEN_QUERY | TOKEN_IMPERSONATE;
            match OpenThreadToken(GetCurrentThread(), access, true, &mut token) {
                Ok(()) => Rights::Borrowed(OwnedHandle::from_raw_handle(token.0)),
                Err(e) if e.code() == ERROR_NO_TOKEN.to_hresult() => Rights::Own,
                Err(_) => Rights::Unknown,
            }
        }
    }

    /// Whether this thread has them now.
    fn take(&self) -> bool {
        match self {
            Rights::Own => true,
            // SAFETY: a live token; it ends with the thread.
            Rights::Borrowed(t) => unsafe {
                SetThreadToken(None, Some(HANDLE(t.as_raw_handle()))).is_ok()
            },
            Rights::Unknown => false,
        }
    }
}

fn sum_up(path: &str, all: Seen, over_limit: bool) -> FolderFacts {
    let itself = std::fs::symlink_metadata(path).and_then(|m| m.modified());
    let mut out = all.facts;
    out.complete = !all.gap && !over_limit;
    out.changed_at = all.newest.max(itself.ok()).map(residue_core::time::rfc3339);
    out.written_at = all.written.map(residue_core::time::rfc3339);
    // A folder that wasn't read to its end may hold something else as well.
    let mut parts: Vec<_> = all.parts.into_iter().collect();
    parts.retain(|(_, p)| !p.doubt && p.bytes > 0 && out.complete);
    parts.sort_by_key(|(path, _)| path.to_lowercase());
    out.inside.cache = parts.iter().map(|(_, p)| p.bytes).sum();
    out.inside.cache_folders = parts
        .into_iter()
        .map(|(path, p)| CacheFolder {
            path: path.to_string(),
            bytes: p.bytes,
            files: p.files,
            changed_at: p.newest.map(residue_core::time::rfc3339),
        })
        .collect();
    out
}
