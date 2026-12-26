//! Moving the selected items to Quarantine: the last question, the work and its result.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use residue_core::{EvidenceClass, Finding, Target};
use residue_removal::{
    in_order, Ended, Manifest, OpError, Outcome, Phase, Picked, State as Moved, Watch,
};
use residue_scan::summary::{format_size, kind_label};
use slint::{ComponentHandle, Model, SharedString, Weak};

use super::closing::{begin, over, show_closing, stop, Doing, BUSY};
use super::selection::{picked_now, refresh};
use super::{with, BEFORE};
use crate::desk::desk;
use crate::results::plural;
use crate::ui::list;
use crate::{life, MainWindow, ReviewRow, Screen, SkippedRow, WorkRow};

pub fn kind_of(t: &Target) -> &'static str {
    kind_label(&Finding::new(
        t.clone(),
        String::new(),
        EvidenceClass::Proof,
        0,
        vec![],
        String::new(),
    ))
}

/// The kind of an item that goes: a cache that goes alone is called that.
fn kind_of_pick(p: &Picked) -> &'static str {
    match p.part_of {
        Some(_) => "Cache",
        None => kind_of(&p.target),
    }
}

fn space_note(bytes: u64) -> String {
    if bytes == 0 {
        "These items contain no files, so no disk space is freed.".into()
    } else {
        format!(
            "Disk space ({}) is freed after you delete these items from Quarantine.",
            format_size(bytes)
        )
    }
}

pub(super) fn review(app: &MainWindow) {
    let desk = desk();
    let found = picked_now();
    if found.is_empty() {
        return;
    }
    let rows: Vec<ReviewRow> = found
        .iter()
        .map(|p| ReviewRow {
            app: p.app.clone().into(),
            kind: kind_of_pick(p).into(),
            path: p.target.display().into(),
            size: p.size_bytes.map(format_size).unwrap_or_default().into(),
            admin: desk.asks_for_admin(&p.target),
        })
        .collect();
    let admin = rows.iter().filter(|r| r.admin).count();
    app.set_review_heading(
        format!(
            "Move {} to Quarantine?",
            plural(found.len(), "item", "items")
        )
        .into(),
    );
    app.set_review_admin(match admin {
        0 => SharedString::new(),
        1 => "1 item requires administrator permission. Windows will ask once.".into(),
        n => format!("{n} items require administrator permission. Windows will ask once.").into(),
    });
    app.set_review_space(space_note(found.iter().filter_map(|f| f.size_bytes).sum()).into());
    app.set_review_rows(list(rows));
    app.set_review_open(true);
}

/// Reports a running removal to the window.
struct Live {
    app: Weak<MainWindow>,
    targets: Arc<Vec<Target>>,
    /// The records so far, for when the removal can't give an answer any more.
    records: Mutex<Vec<Manifest>>,
}

impl Watch for Live {
    fn phase(&self, p: Phase) {
        let note = match p {
            Phase::Checking => "Checking the selected items again…",
            Phase::AskingForAdmin => "Waiting for administrator permission…",
            Phase::Working => "",
        };
        let _ = self
            .app
            .upgrade_in_event_loop(move |app| app.set_work_note(note.into()));
    }

    fn progress(&self, m: &Manifest) {
        {
            let mut all = self.records.lock().unwrap_or_else(|e| e.into_inner());
            all.retain(|r| r.batch != m.batch);
            all.push(m.clone());
        }
        let changes: Vec<(usize, i32)> = m
            .items
            .iter()
            .filter_map(|i| {
                let row = self.targets.iter().position(|t| *t == i.target)?;
                Some((row, row_state(i.state)))
            })
            .collect();
        let _ = self.app.upgrade_in_event_loop(move |app| {
            let rows = app.get_work_rows();
            for (row, state) in changes {
                if let Some(mut r) = rows.row_data(row).filter(|r| r.state != state) {
                    r.state = state;
                    rows.set_row_data(row, r);
                }
            }
            let done = rows.iter().filter(|r| r.state >= 2).count();
            app.set_work_done(done as i32);
            show_closing(&app, Doing::Moving, done, rows.row_count());
        });
    }

    fn stop(&self) -> bool {
        stop().is_some()
    }
    fn why(&self) -> Ended {
        stop().clone().unwrap_or(Ended::Asked)
    }
}

fn row_state(s: Moved) -> i32 {
    match s {
        Moved::Pending => 0,
        Moved::Moving => 1,
        Moved::Skipped => 3,
        _ => 2,
    }
}

pub(super) fn start(app: &MainWindow, picked: Vec<Picked>) {
    // The order they are moved in, so the list fills from the top.
    let desk_now = desk();
    let mut picked = in_order(picked);
    picked.sort_by_key(|p| desk_now.asks_for_admin(&p.target));
    if picked.is_empty() || BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    begin(Doing::Moving);
    let rows: Vec<WorkRow> = picked
        .iter()
        .map(|p| WorkRow {
            app: p.app.clone().into(),
            kind: kind_of_pick(p).into(),
            state: 0,
        })
        .collect();
    app.set_work_rows(list(rows));
    app.set_work_heading("Moving to Quarantine".into());
    app.set_work_note(SharedString::new());
    app.set_work_done(0);
    app.set_work_can_stop(true);
    app.set_work_stopping(false);
    app.set_notice(SharedString::new());
    app.set_screen(Screen::Moving);
    let live = Live {
        app: app.as_weak(),
        targets: Arc::new(picked.iter().map(|p| p.target.clone()).collect()),
        records: Mutex::default(),
    };
    let of = with(|s| s.left.as_ref().map(|l| l.record.clone()));
    std::thread::spawn(move || {
        let all = picked.clone();
        let out = life::guard_work("removal", || desk().remove(of.as_ref(), picked, &live));
        // After an error inside Residue the records so far say what was moved.
        let broke = out.is_none();
        let out = out.unwrap_or_else(|| after_an_error(all, &live));
        let _ = live.app.upgrade_in_event_loop(move |app| {
            if over(&app) {
                return;
            }
            finished(&app, out);
            if broke {
                life::tell(
                    &app,
                    "The removal stopped. What was moved is in Quarantine and can be restored.",
                );
            }
        });
    });
}

/// What became of a removal that broke off with an error inside Residue.
fn after_an_error(picked: Vec<Picked>, live: &Live) -> Outcome {
    let records = std::mem::take(&mut *live.records.lock().unwrap_or_else(|e| e.into_inner()));
    let records: Vec<Manifest> = records
        .into_iter()
        .map(|m| desk().settled(&m).unwrap_or(m))
        .map(|mut m| {
            let why = "Something went wrong inside Residue.";
            m.ended.get_or_insert(Ended::Failed(why.into()));
            m
        })
        .collect();
    let known = |p: &Picked| {
        let mut items = records.iter().flat_map(|m| &m.items);
        items.any(|i| i.target == p.target)
    };
    let why = OpError::Refused(BEFORE.into());
    Outcome {
        group: records.first().map(|m| m.group.clone()).unwrap_or_default(),
        refused: picked
            .into_iter()
            .filter(|p| !known(p))
            .map(|p| (p, why.clone()))
            .collect(),
        records,
    }
}

/// Drive letter of Quarantine, for the message that it is full.
fn full_drive(m: &Manifest) -> String {
    match desk().drive_of(m) {
        Some(letter) => format!("Drive {letter} is full"),
        None => "The drive is full".into(),
    }
}

pub(super) fn finished(app: &MainWindow, out: Outcome) {
    let items = || out.records.iter().flat_map(|m| &m.items);
    let end = out.records.iter().find_map(|m| Some((m, m.ended.clone()?)));
    let moved = items().filter(|i| i.state.held()).count();
    let bytes: u64 = out.records.iter().map(Manifest::held_bytes).sum();
    let mut skipped: Vec<(Picked, String)> = out
        .refused
        .iter()
        .map(|(p, why)| (p.clone(), why.to_string()))
        .collect();
    let picked = with(|s| {
        s.shown
            .iter()
            .flat_map(|f| [vec![Picked::from(f)], Picked::caches_of(f)].concat())
            .chain(s.skipped.iter().cloned())
            .collect::<Vec<_>>()
    });
    for i in items().filter(|i| !i.state.held()) {
        if let Some(p) = picked.iter().find(|p| p.target == i.target) {
            skipped.push((p.clone(), i.note.clone().unwrap_or_else(|| BEFORE.into())));
        }
    }
    let again: Vec<Picked> = skipped.iter().map(|(p, _)| p.clone()).collect();
    // Nothing was even started when there was no room for the first record.
    let no_room = out.refused.iter().any(|(_, why)| *why == OpError::Full);
    let full = no_room || matches!(end, Some((_, Ended::Full)));
    let waiting = skipped.iter().filter(|(_, why)| why == BEFORE).count();
    let rest = match skipped.len() {
        0 => String::new(),
        1 if moved > 0 => "The other item wasn't changed.".to_string(),
        n if moved > 0 => format!("The other {n} items weren't changed."),
        _ => "Nothing on this PC was changed.".to_string(),
    };
    let (title, text) = match &end {
        _ if full => (
            end.as_ref()
                .map_or("The drive is full".into(), |(m, _)| full_drive(m)),
            if moved > 0 {
                format!("{rest} Free up some space, then try again.")
            } else {
                "Free up some space, then try again.".into()
            },
        ),
        Some((_, Ended::Failed(why))) => (
            "Residue couldn't go on".to_string(),
            format!("{why} {rest}"),
        ),
        _ => Default::default(),
    };
    if !title.is_empty() {
        // One reason for all of them is enough.
        skipped.retain(|(_, why)| why != BEFORE && *why != OpError::Full.to_string());
    }
    let untried = waiting > 0 || full;
    app.set_result_stop_title(title.into());
    app.set_result_stop_text(text.into());
    app.set_result_full(full);
    app.set_result_heading(if end.is_some() || full {
        "Removal stopped".into()
    } else {
        "Removal complete".into()
    });
    app.set_result_big(format!("{moved} moved").into());
    app.set_result_note(if moved == 0 {
        "No items were changed.".into()
    } else if full {
        "They are in Quarantine and can be restored.".into()
    } else {
        space_note(bytes).into()
    });
    app.set_result_skipped_title(
        format!("{} skipped", plural(skipped.len(), "item", "items")).into(),
    );
    app.set_result_skipped(list(skipped.iter().map(|(p, why)| SkippedRow {
        app: p.app.clone().into(),
        path: p.target.display().into(),
        why: why.into(),
    })));
    app.set_result_can_retry(untried || !skipped.is_empty());
    app.set_result_can_undo(moved > 0);
    with(|s| {
        s.skipped = again;
        s.last_group = (moved > 0).then(|| out.group.clone());
    });
    refresh(app);
    app.set_screen(Screen::Moved);
    crate::apps::look_again(app);
}
