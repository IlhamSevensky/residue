//! Who made what while a recording ran.
//!
//! Takes Windows' reports one by one and keeps only the outermost things that
//! are still there: a file inside a folder made during the recording goes with
//! that folder. So a game with a hundred thousand files is one line.

mod crew;

use std::collections::{BTreeMap, BTreeSet};

use residue_core::paths::{file_name, is_judgeable, is_within, normalize, parent};
use residue_core::trace::{Change, Event, Key, KeyChange};
use serde::{Deserialize, Serialize};

pub(crate) use crew::is_msiexec_service;
pub use crew::{is_msiexec, Crew, Trail};

/// More than this many separate things are not kept; the recording then says
/// that it is incomplete.
const MAX_THINGS: usize = 200_000;

/// The same for programs that started, and for lines of Installed apps that a setup asked
/// for again. Even the biggest installations stay far below.
const MAX_PROCS: usize = 10_000;
const MAX_REOPENED: usize = 500;

/// Longer names than any setup makes. They would only take up memory.
const MAX_NAME: usize = 1024;

/// One process, from its start to its end. Windows uses process numbers again,
/// so everything refers to the place in this list instead.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proc {
    pub pid: u32,
    pub parent: Option<usize>,
    /// Full path of the program; empty when Windows did not say.
    pub image: String,
    /// It ran before the recording started.
    pub before: bool,
    pub ended: bool,
    /// Milliseconds since 1970; 0 when that isn't known.
    #[serde(default)]
    pub at: u64,
}

/// A file or folder that was not there before.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Made {
    pub path: String,
    pub folder: bool,
    pub by: usize,
    /// Renamed from something that may have been there before, so what is in it
    /// can be older than the recording.
    pub moved: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MadeKey {
    pub key: Key,
    pub by: usize,
}

/// A new key of which only the end of the name is known: see [`Change::KeyEnd`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MadeEnd {
    pub end: String,
    pub by: usize,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ledger {
    pub procs: Vec<Proc>,
    /// Process number to its place in `procs`, for the ones that run now.
    live: BTreeMap<u32, usize>,
    paths: BTreeMap<String, Made>,
    #[serde(with = "as_list")]
    keys: BTreeMap<Key, MadeKey>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    ends: BTreeMap<String, MadeEnd>,
    /// Lines of Installed apps that were there and that a setup asked for again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    reopened: Vec<MadeKey>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    reopened_ends: Vec<MadeEnd>,
    /// Set when there was more than fits.
    pub overflow: bool,
}

/// JSON only takes text as a map's key, so the keys are written as a list.
mod as_list {
    use super::*;
    use serde::{Deserializer, Serializer};

    pub fn serialize<S: Serializer>(m: &BTreeMap<Key, MadeKey>, s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(m.values())
    }
    pub fn deserialize<'d, D: Deserializer<'d>>(d: D) -> Result<BTreeMap<Key, MadeKey>, D::Error> {
        let list = Vec::<MadeKey>::deserialize(d)?;
        Ok(list.into_iter().map(|m| (lower_key(&m.key), m)).collect())
    }
}

/// The part of a key's path that is an app's line in Installed apps. The path may be only
/// the end of the key's name.
pub fn entry_in(path: &str) -> Option<&str> {
    let mut at = 0;
    let mut before = ["", ""];
    for part in path.split('\\') {
        let end = at + part.len();
        let is = |i: usize, name: &str| before[i].eq_ignore_ascii_case(name);
        if !part.is_empty() && is(0, "currentversion") && is(1, "uninstall") {
            return Some(&path[..end]);
        }
        before = [before[1], part];
        at = end + 1;
    }
    None
}

/// What is below a folder in a path that is inside it. By parts and not by length: some
/// letters take more room in small than in capital.
fn after<'a>(path: &'a str, folder: &str) -> &'a str {
    let mut rest = path;
    for _ in folder.split('\\') {
        rest = rest.split_once('\\').map_or("", |(_, below)| below);
    }
    &path[path.len() - rest.len()..]
}

/// Whether the key is an app's line itself and not something in it.
fn is_entry(path: &str) -> bool {
    entry_in(path).is_some_and(|e| e.len() == path.len())
}

fn lower_key(k: &Key) -> Key {
    Key {
        hive: k.hive,
        path: normalize(&k.path),
    }
}

/// Everything in a map from a path down.
fn below<V>(map: &BTreeMap<String, V>, path: &str) -> Vec<String> {
    let inside = format!("{path}\\");
    let mut out: Vec<String> = map
        .range(inside.clone()..)
        .take_while(|(k, _)| k.starts_with(&inside))
        .map(|(k, _)| k.clone())
        .collect();
    if map.contains_key(path) {
        out.push(path.to_string());
    }
    out
}

impl Ledger {
    /// Starts with the programs that already run: number, parent's number, path.
    pub fn new(running: &[(u32, u32, String)]) -> Self {
        let mut l = Ledger::default();
        for (pid, _, image) in running {
            l.live.insert(*pid, l.procs.len());
            l.procs.push(Proc {
                pid: *pid,
                parent: None,
                image: image.clone(),
                before: true,
                ended: false,
                at: 0,
            });
        }
        for (i, (_, ppid, _)) in running.iter().enumerate() {
            l.procs[i].parent = l.live.get(ppid).copied().filter(|p| *p != i);
        }
        l
    }

    /// The process that has this number now, or had it last.
    pub fn find(&self, pid: u32) -> Option<usize> {
        self.live
            .get(&pid)
            .copied()
            .or_else(|| self.procs.iter().rposition(|p| p.pid == pid))
    }

    /// The first process with this number that started during the recording.
    pub fn first_new(&self, pid: u32) -> Option<usize> {
        self.procs.iter().position(|p| p.pid == pid && !p.before)
    }

    /// How many separate things are known, to notice a change.
    pub fn count(&self) -> usize {
        self.paths.len() + self.keys.len() + self.ends.len()
    }

    /// Whether the setup, or something it started, still runs. An app that the
    /// setup installed doesn't count: people leave it open.
    pub fn anyone_running(&self, trail: &Trail) -> bool {
        self.crew(trail).ours.iter().any(|&i| {
            let p = &self.procs[i];
            let installed = self
                .maker_of(&p.image)
                .is_some_and(|m| !normalize(&m.path).contains(r"\temp\"));
            !p.ended && !p.before && !installed && !is_msiexec_service(p, &self.procs)
        })
    }

    /// The process with this number. `None` when no more of them fit.
    fn who(&mut self, pid: u32) -> Option<usize> {
        if let Some(i) = self.live.get(&pid) {
            return Some(*i);
        }
        if self.is_full() {
            return None;
        }
        if let Some(i) = self.find(pid) {
            return Some(i);
        }
        // Its start was missed, so nothing is known about it.
        self.live.insert(pid, self.procs.len());
        self.procs.push(Proc {
            pid,
            parent: None,
            image: String::new(),
            before: true,
            ended: false,
            at: 0,
        });
        Some(self.procs.len() - 1)
    }

    fn is_full(&mut self) -> bool {
        let full = self.procs.len() >= MAX_PROCS;
        self.overflow |= full;
        full
    }

    pub fn take(&mut self, e: Event) {
        let too_long = match &e.change {
            Change::Created { path, .. } | Change::Renamed { to: path, .. } => path,
            Change::KeyCreated { key } | Change::KeyReopened { key } => &key.path,
            Change::KeyEnd { end, .. } => end,
            _ => "",
        };
        if too_long.len() > MAX_NAME {
            self.overflow = true;
            return;
        }
        match e.change {
            Change::Started { parent, image } => {
                // The same start can be reported and be in the first list.
                if let Some(&i) = self.live.get(&e.pid) {
                    let p = &self.procs[i];
                    if p.before && p.image.eq_ignore_ascii_case(&image) && !p.ended {
                        return;
                    }
                }
                if self.is_full() {
                    // Its number may have been another program's.
                    self.live.remove(&e.pid);
                    return;
                }
                let parent = self.live.get(&parent).copied();
                self.live.insert(e.pid, self.procs.len());
                self.procs.push(Proc {
                    pid: e.pid,
                    parent,
                    image,
                    before: false,
                    ended: false,
                    at: e.at,
                });
            }
            Change::Ended => {
                if let Some(i) = self.live.get(&e.pid) {
                    self.procs[*i].ended = true;
                }
            }
            Change::Created { path, folder } => {
                let Some(by) = self.who(e.pid) else { return };
                self.made(Made {
                    path,
                    folder,
                    by,
                    moved: false,
                });
            }
            Change::Renamed { from, to } => {
                let Some(by) = self.who(e.pid) else { return };
                self.renamed(from.as_deref(), &to, by);
            }
            Change::Deleted { path } => {
                for k in below(&self.paths, &normalize(&path)) {
                    self.paths.remove(&k);
                }
            }
            Change::KeyCreated { key } => {
                let Some(by) = self.who(e.pid) else { return };
                let k = lower_key(&key);
                // An app's line counts for itself, also when the list is new as well.
                if self.key_above(&k).is_none() || is_entry(&k.path) {
                    if self.keys.len() >= MAX_THINGS {
                        self.overflow = true;
                        return;
                    }
                    self.keys.insert(k, MadeKey { key, by });
                }
            }
            Change::KeyDeleted { key } => {
                let k = lower_key(&key);
                let gone = |x: &Key| x.hive == k.hive && is_within(&x.path, &k.path);
                self.keys.retain(|x, _| !gone(x));
                self.reopened.retain(|x| !gone(&x.key));
            }
            Change::KeyReopened { key } => {
                if self.reopened.len() >= MAX_REOPENED {
                    self.overflow = true;
                } else if entry_in(&key.path).is_some()
                    && !self.reopened.iter().any(|m| m.key == key)
                {
                    let Some(by) = self.who(e.pid) else { return };
                    self.reopened.push(MadeKey { key, by });
                }
            }
            Change::KeyEnd { what, end } => self.end(e.pid, what, end),
        }
    }

    fn end(&mut self, pid: u32, what: KeyChange, end: String) {
        let n = normalize(&end);
        let above = |all: &BTreeMap<String, MadeEnd>| {
            let mut up = n.as_str();
            while let Some(i) = up.rfind('\\') {
                up = &up[..i];
                if all.contains_key(up) {
                    return true;
                }
            }
            false
        };
        match what {
            KeyChange::Created if above(&self.ends) && !is_entry(&n) => {}
            KeyChange::Created if self.ends.len() >= MAX_THINGS => self.overflow = true,
            KeyChange::Created => {
                let Some(by) = self.who(pid) else { return };
                self.ends.insert(n, MadeEnd { end, by });
            }
            KeyChange::Deleted => {
                self.ends.retain(|x, _| !is_within(x, &n));
                self.reopened_ends.retain(|x| !is_within(&x.end, &n));
            }
            KeyChange::Reopened if self.reopened_ends.len() >= MAX_REOPENED => {
                self.overflow = true;
            }
            KeyChange::Reopened => {
                let known = self.reopened_ends.iter().any(|m| m.end == end);
                if entry_in(&end).is_some() && !known {
                    let Some(by) = self.who(pid) else { return };
                    self.reopened_ends.push(MadeEnd { end, by });
                }
            }
        }
    }

    fn made(&mut self, m: Made) {
        let k = normalize(&m.path);
        if self.above(&k).is_some() {
            return;
        }
        if self.paths.len() >= MAX_THINGS {
            self.overflow = true;
            return;
        }
        self.paths.insert(k, m);
    }

    /// The made folder that `path` (normalized) is in, not `path` itself. A folder
    /// that was only renamed doesn't count: what is new in it is kept apart.
    fn above(&self, path: &str) -> Option<&Made> {
        let mut p = parent(path);
        while let Some(dir) = p {
            if let Some(m) = self.paths.get(&normalize(&dir)).filter(|m| !m.moved) {
                return Some(m);
            }
            p = parent(&dir);
        }
        None
    }

    fn key_above(&self, key: &Key) -> Option<&MadeKey> {
        let mut k = key.clone();
        while let Some(i) = k.path.rfind('\\') {
            k.path.truncate(i);
            if let Some(m) = self.keys.get(&k) {
                return Some(m);
            }
        }
        None
    }

    fn renamed(&mut self, from: Option<&str>, to: &str, by: usize) {
        let to_n = normalize(to);
        // What the new name replaces is gone.
        for k in below(&self.paths, &to_n) {
            self.paths.remove(&k);
        }
        let from_n = from.map(normalize);
        // Something made during the recording keeps its maker under its new name.
        let known = from_n.as_ref().and_then(|f| self.paths.get(f)).cloned();
        let inside = from_n.as_ref().and_then(|f| self.above(f)).cloned();
        if let Some(f) = &from_n {
            for k in below(&self.paths, f) {
                let old = self.paths.remove(&k);
                // Parts of an older folder that were made now move along with it.
                if let (Some(mut m), None) = (old, &known) {
                    m.path = format!(r"{to}\{}", after(&m.path, f));
                    self.made(m);
                }
            }
        }
        let (by, folder, moved) = match (&known, &inside) {
            (Some(m), _) => (m.by, m.folder, m.moved),
            (None, Some(m)) => (m.by, false, m.moved),
            (None, None) => (by, false, true),
        };
        self.made(Made {
            path: to.to_string(),
            folder,
            by,
            moved,
        });
    }

    pub fn paths(&self) -> impl Iterator<Item = &Made> {
        self.paths.values()
    }

    pub fn keys(&self) -> impl Iterator<Item = &MadeKey> {
        self.keys.values()
    }

    pub fn ends(&self) -> impl Iterator<Item = &MadeEnd> {
        self.ends.values()
    }

    /// Lines of Installed apps that a program asked for again.
    pub fn reopened(&self) -> impl Iterator<Item = &MadeKey> {
        self.reopened.iter()
    }

    pub fn reopened_ends(&self) -> impl Iterator<Item = &MadeEnd> {
        self.reopened_ends.iter()
    }

    /// Gives the keys of which only the end is known their place, where `place` knows
    /// it. The rest stays as it is.
    pub fn place(&mut self, place: impl Fn(&str) -> Option<Key>) {
        self.ends.retain(|_, m| match place(&m.end) {
            Some(key) => {
                let by = m.by;
                self.keys
                    .entry(lower_key(&key))
                    .or_insert(MadeKey { key, by });
                false
            }
            None => true,
        });
        self.reopened_ends.retain(|m| match place(&m.end) {
            Some(key) => {
                self.reopened.push(MadeKey { key, by: m.by });
                false
            }
            None => true,
        });
    }

    /// Adds a folder that `by` is known to have made, though nobody saw it.
    pub fn add_folder(&mut self, path: String, by: usize) {
        for k in below(&self.paths, &normalize(&path)) {
            self.paths.remove(&k);
        }
        self.made(Made {
            path,
            folder: true,
            by,
            moved: false,
        });
    }

    /// Forgets what lies outside this PC's own drives, such as a shared folder. For a
    /// ledger that comes from a file, whose paths will be looked at.
    pub fn keep_local(&mut self) {
        self.paths.retain(|_, m| is_judgeable(&m.path));
    }

    /// Whether every place that is named in it exists, and no program is its own ancestor.
    /// For a ledger that comes from a file.
    pub fn holds_together(&self) -> bool {
        let n = self.procs.len();
        let known = |i: usize| i < n;
        let by = self.paths.values().map(|m| m.by);
        let by = by.chain(self.keys.values().map(|m| m.by));
        let by = by.chain(self.ends.values().map(|m| m.by));
        let by = by.chain(self.reopened.iter().map(|m| m.by));
        let mut by = by.chain(self.reopened_ends.iter().map(|m| m.by));
        let sound = |start: usize| {
            let mut at = self.procs[start].parent;
            for _ in 0..256 {
                match at {
                    None => return true,
                    Some(p) if known(p) => at = self.procs[p].parent,
                    Some(_) => return false,
                }
            }
            false
        };
        by.all(known) && self.live.values().all(|i| known(*i)) && (0..n).all(sound)
    }

    /// Goes on after a break: programs that still run keep their place, the others have
    /// ended, and their numbers can be anyone's from now on.
    pub fn resume(&mut self, running: &[(u32, u32, String)]) {
        self.live.clear();
        for p in self.procs.iter_mut() {
            let same = |r: &&(u32, u32, String)| {
                r.0 == p.pid && file_name(&r.2).eq_ignore_ascii_case(file_name(&p.image))
            };
            if p.ended || !running.iter().any(|r| same(&r)) {
                p.ended = true;
                p.pid = u32::MAX;
            }
        }
        for (i, p) in self.procs.iter().enumerate().filter(|(_, p)| !p.ended) {
            self.live.insert(p.pid, i);
        }
        for (pid, _, image) in running {
            if !self.live.contains_key(pid) {
                self.live.insert(*pid, self.procs.len());
                self.procs.push(Proc {
                    pid: *pid,
                    parent: None,
                    image: image.clone(),
                    before: true,
                    ended: false,
                    at: 0,
                });
            }
        }
        for (pid, up, _) in running {
            let (Some(&i), up) = (self.live.get(pid), self.live.get(up).copied()) else {
                continue;
            };
            if self.procs[i].before && self.procs[i].parent.is_none() {
                self.procs[i].parent = up.filter(|u| *u != i);
            }
        }
    }

    /// Only what these programs made, and `setup`'s place in it. What everyone else did
    /// in the meantime is nobody's business. Programs of Windows Installer stay, because
    /// they tell whether it worked for someone else too.
    pub fn only(&self, crew: &Crew, setup: Option<usize>) -> (Ledger, Option<usize>) {
        let mine = |i: usize| crew.ours.contains(&i) || crew.shared.contains(&i);
        let mut keep: BTreeSet<usize> = (0..self.procs.len())
            .filter(|&i| mine(i) || is_msiexec(&self.procs[i].image))
            .collect();
        for i in keep.clone() {
            // The service manager, which tells Windows Installer's service from a client.
            keep.extend(
                self.procs[i].parent.filter(|&p| {
                    file_name(&self.procs[p].image).eq_ignore_ascii_case("services.exe")
                }),
            );
        }
        let place: BTreeMap<usize, usize> = keep
            .iter()
            .enumerate()
            .map(|(new, old)| (*old, new))
            .collect();
        let at = |i: usize| place.get(&i).copied();
        let made = |by: usize| at(by).filter(|_| mine(by));
        let out = Ledger {
            procs: keep
                .iter()
                .map(|&i| Proc {
                    parent: self.procs[i].parent.and_then(at),
                    ..self.procs[i].clone()
                })
                .collect(),
            live: self
                .live
                .iter()
                .filter_map(|(pid, i)| Some((*pid, at(*i)?)))
                .collect(),
            paths: self
                .paths
                .iter()
                .filter_map(|(k, m)| {
                    let by = made(m.by)?;
                    Some((k.clone(), Made { by, ..m.clone() }))
                })
                .collect(),
            keys: self
                .keys
                .iter()
                .filter_map(|(k, m)| {
                    let by = made(m.by)?;
                    Some((k.clone(), MadeKey { by, ..m.clone() }))
                })
                .collect(),
            ends: self
                .ends
                .iter()
                .filter_map(|(k, m)| {
                    let by = made(m.by)?;
                    Some((k.clone(), MadeEnd { by, ..m.clone() }))
                })
                .collect(),
            reopened: self
                .reopened
                .iter()
                .filter_map(|m| {
                    let by = made(m.by)?;
                    Some(MadeKey { by, ..m.clone() })
                })
                .collect(),
            reopened_ends: self
                .reopened_ends
                .iter()
                .filter_map(|m| {
                    let by = made(m.by)?;
                    Some(MadeEnd { by, ..m.clone() })
                })
                .collect(),
            overflow: self.overflow,
        };
        (out, setup.and_then(at))
    }

    /// Who made `path`, or the folder it is in.
    pub fn maker_of(&self, path: &str) -> Option<&Made> {
        let k = normalize(path);
        self.paths.get(&k).or_else(|| self.above(&k))
    }

    pub fn key_maker(&self, key: &Key) -> Option<&MadeKey> {
        let k = lower_key(key);
        self.keys.get(&k).or_else(|| self.key_above(&k))
    }
}

#[cfg(test)]
mod tests;
