//! Picking up what the recording service wrote down. Only an administrator may read it,
//! and only the person whose installation it was gets it.

use residue_core::app::AppRecord;
use residue_core::paths::file_name;
use residue_core::system::SystemView;
use residue_watch::folder::Folder;
use residue_watch::note::{Kind, Note, Stage};
use residue_winops::{account, recorder};
use residue_winsys::WindowsView;

pub use recorder::State;

use crate::{auto, baseline, engine, Automatic};

fn is_mine(note: &Note, me: &str) -> bool {
    let whose = note.person.as_deref();
    whose.is_none_or(|p| p.eq_ignore_ascii_case(me))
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
    let unfinished = folder.ids().into_iter().rev().find_map(|id| {
        let n = folder.note(&id)?;
        (n.stage == Stage::Installing && n.kind == Kind::Setup && is_mine(&n, &me)).then_some(n)
    });
    unfinished.map_or(Automatic::On, |n| Automatic::Busy {
        setup: file_name(&n.setup).to_string(),
        since: n.started,
    })
}

/// Makes app records out of everything that is finished, and returns them. A note stays
/// until its records are saved.
pub fn pick_up() -> Vec<AppRecord> {
    let mut out = Vec::new();
    let (Some((folder, me)), Ok(files)) = (mine(), engine::Recorder::files()) else {
        return out;
    };
    let ids = folder.ids();
    // One that someone started by hand is about the same installation.
    if ids.is_empty() || files.active().is_some() {
        return out;
    }
    let view = WindowsView::new();
    let mut after = None;
    for id in ids {
        let Some(note) = folder.note(&id) else {
            // Not one of ours, or damaged.
            let _ = folder.drop_note(&id);
            continue;
        };
        if note.stage != Stage::Done || !is_mine(&note, &me) {
            continue;
        }
        let after = after.get_or_insert_with(|| baseline::take(&view));
        let known = files.records();
        let found = auto::build(&view, &note, after, &known, engine::own_dirs());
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
