//! Picking up what the recording service wrote down. Only an administrator may read it,
//! and only the person whose installation it was gets it.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use residue_core::app::AppRecord;
use residue_core::paths::file_name;
use residue_core::system::SystemView;
use residue_watch::folder::Folder;
use residue_watch::note::{Kind, Note, Stage};
use residue_winops::{account, recorder};
use residue_winsys::WindowsView;

pub use recorder::State;

use crate::{auto, engine, Automatic};

fn is_mine(note: &Note, me: &str) -> bool {
    let own = residue_winsys::places::variable("USERPROFILE");
    own.is_some_and(|profile| note.is_of(me, &profile))
}

fn mine() -> Option<(Folder, String)> {
    // Another account's settings are not this person's.
    let may = WindowsView::new().is_elevated() && account::is_desktop_user();
    may.then_some(())?;
    Some((recorder::notes()?, account::own_sid().ok()?))
}

pub fn automatic() -> Automatic {
    match recorder::state() {
        State::Off => return Automatic::Off,
        State::On { runs: false } => return Automatic::Trouble,
        State::On { runs: true } => {}
    }
    let Some((folder, me)) = mine() else {
        return Automatic::On;
    };
    if folder.health().is_some_and(|h| h.trouble.is_some()) {
        return Automatic::Trouble;
    }
    let mut ids = folder.ids();
    ids.retain(|id| !folder.is_for_another(id, &me));
    let unfinished = ids.into_iter().rev().find_map(|id| {
        let n = folder.note(&id)?;
        (n.stage == Stage::Installing && n.kind == Kind::Setup && is_mine(&n, &me)).then_some(n)
    });
    unfinished.map_or(Automatic::On, |n| Automatic::Busy {
        setup: file_name(&n.setup).to_string(),
        since: n.started,
    })
}

/// Notes that gave nothing while a part of Installed apps couldn't be read. Any program can
/// make that last, and each try looks at the whole PC.
static LATER: Mutex<Vec<(String, Instant)>> = Mutex::new(Vec::new());

fn was_just_tried(id: &str) -> bool {
    const WAIT: Duration = Duration::from_secs(10 * 60);
    let mut all = LATER.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|(_, at)| at.elapsed() < WAIT);
    all.iter().any(|(i, _)| i == id)
}

fn try_later(id: &str) {
    let mut all = LATER.lock().unwrap_or_else(|e| e.into_inner());
    all.push((id.to_string(), Instant::now()));
}

/// Makes app records out of everything that is finished, and returns them. A note stays
/// until its records are saved.
pub fn pick_up() -> Vec<AppRecord> {
    let mut out = Vec::new();
    let (Some((folder, me)), Ok(files)) = (mine(), engine::Recorder::files()) else {
        return out;
    };
    let mut ids = folder.ids();
    ids.retain(|id| !folder.is_for_another(id, &me));
    // One that someone started by hand is about the same installation.
    if ids.is_empty() || files.active().is_some() {
        return out;
    }
    let view = WindowsView::new();
    let mut after = None;
    for id in ids {
        let note = match folder.look(&id) {
            Ok(Some(note)) => note,
            // Not one of ours, or damaged.
            Ok(None) => {
                let _ = folder.drop_note(&id);
                continue;
            }
            // It is being written, or Windows doesn't show it now.
            Err(_) => continue,
        };
        if note.stage != Stage::Done || !is_mine(&note, &me) {
            continue;
        }
        if was_just_tried(&id) {
            continue;
        }
        let after = after.get_or_insert_with(|| engine::look(&view));
        let known = files.records();
        // The record says what is in the folders, so only what the person may see.
        let build = || Ok(auto::build(&view, &note, after, &known, engine::own_dirs()));
        let Ok(found) = account::with_usual_rights(build) else {
            continue;
        };
        if found.records.is_empty() && after.misses_apps() {
            // It can be about one of those that couldn't be read now.
            try_later(&id);
            continue;
        }
        let saved = found.records.iter().all(|r| files.save(r.clone()).is_ok());
        if saved {
            let _ = folder.drop_note(&id);
            out.extend(found.records);
        }
    }
    out
}

/// Marks a recording as looked at.
pub fn seen(id: &str) {
    let Ok(files) = engine::Recorder::files() else {
        return;
    };
    let _ = files.mark_seen(id);
}
