//! Moving the selected items to Quarantine: the last question, the work and its result.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use residue_core::{EvidenceClass, Finding, Target};
use residue_removal::{
    in_order, Ended, Manifest, OpError, Outcome, Phase, Picked, State as Moved, Watch,
};
use residue_scan::summary::kind_label;
use residue_text::{bytes as size_of, show, tr, trn};
use slint::{ComponentHandle, Model, SharedString, Weak};

use super::closing::{begin, over, show_closing, stop, Asked, Doing, BUSY};
use super::selection::{picked_now, refresh};
use super::{with, BEFORE};
use crate::desk::desk;
use crate::fold;
use crate::ui::{list, place};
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
fn kind_of_pick(p: &Picked) -> String {
    match p.part_of {
        Some(_) => tr!("Cache"),
        None => show(kind_of(&p.target)),
    }
}

/// The lines of a list of what goes, each with the places of its things in it.
fn lines_of(picked: &[Picked]) -> Vec<Vec<usize>> {
    fold::lines(picked, |p| &p.target, |a, b| a.app == b.app)
}

/// What a line is, and where.
fn words_of(picked: &[Picked], line: &[usize]) -> (String, String) {
    let p = &picked[line[0]];
    fold::words(line.iter().map(|&i| &picked[i].target))
        .unwrap_or_else(|| (kind_of_pick(p), place(&p.target)))
}

fn space_note(bytes: u64) -> String {
    if bytes == 0 {
        tr!("These items contain no files, so no disk space is freed.")
    } else {
        tr!(
            "Disk space ({0}) is freed after you delete these items from Quarantine.",
            size_of(bytes)
        )
    }
}

pub(super) fn review(app: &MainWindow) {
    let desk = desk();
    let found = picked_now();
    if found.is_empty() {
        return;
    }
    let rows: Vec<ReviewRow> = lines_of(&found)
        .iter()
        .map(|line| {
            let p = &found[line[0]];
            let (kind, path) = words_of(&found, line);
            ReviewRow {
                app: p.app.clone().into(),
                kind: kind.into(),
                path: path.into(),
                size: p.size_bytes.map(size_of).unwrap_or_default().into(),
                admin: line.iter().any(|&i| desk.asks_for_admin(&found[i].target)),
            }
        })
        .collect();
    let admin = rows.iter().filter(|r| r.admin).count();
    app.set_review_heading(
        tr!(
            "Move {0} to Quarantine?",
            trn!(rows.len(), "{n} item", "{n} items")
        )
        .into(),
    );
    app.set_review_admin(match admin {
        0 => SharedString::new(),
        n => trn!(
            n,
            "{n} item requires administrator permission. Windows will ask once.",
            "{n} items require administrator permission. Windows will ask once."
        )
        .into(),
    });
    app.set_review_space(space_note(found.iter().filter_map(|f| f.size_bytes).sum()).into());
    app.set_review_rows(list(rows));
    app.set_review_open(true);
}

/// Reports a running removal to the window.
struct Live {
    app: Weak<MainWindow>,
    /// What each line of the list stands for.
    lines: Arc<Vec<Vec<Target>>>,
    /// The records so far, for when the removal can't give an answer any more.
    records: Mutex<Vec<Manifest>>,
}

impl Watch for Live {
    fn phase(&self, p: Phase) {
        let note = match p {
            Phase::Checking => tr!("Checking the selected items again…"),
            Phase::AskingForAdmin => tr!("Waiting for administrator permission…"),
            Phase::Working => String::new(),
        };
        let _ = self
            .app
            .upgrade_in_event_loop(move |app| app.set_work_note(note.into()));
    }

    fn progress(&self, m: &Manifest) {
        let states: Vec<i32> = {
            let mut all = self.records.lock().unwrap_or_else(|e| e.into_inner());
            all.retain(|r| r.batch != m.batch);
            all.push(m.clone());
            self.lines.iter().map(|l| line_state(l, &all)).collect()
        };
        let _ = self.app.upgrade_in_event_loop(move |app| {
            let rows = app.get_work_rows();
            for (row, state) in states.into_iter().enumerate() {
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

/// A line is done when all it stands for is.
fn line_state(line: &[Target], records: &[Manifest]) -> i32 {
    let of = |t: &Target| {
        let mut items = records.iter().flat_map(|m| &m.items);
        items
            .find(|i| i.target == *t)
            .map_or(0, |i| row_state(i.state))
    };
    let all: Vec<i32> = line.iter().map(of).collect();
    match (all.iter().min(), all.iter().max()) {
        (Some(&first), Some(&last)) if first >= 2 => last,
        (_, Some(0)) | (_, None) => 0,
        _ => 1,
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
    begin(app, Doing::Moving, Asked::ELSEWHERE);
    let lines = lines_of(&picked);
    let rows: Vec<WorkRow> = lines
        .iter()
        .map(|line| WorkRow {
            app: picked[line[0]].app.clone().into(),
            kind: words_of(&picked, line).0.into(),
            state: 0,
        })
        .collect();
    app.set_work_rows(list(rows));
    app.set_work_heading(tr!("Moving to Quarantine").into());
    app.set_work_note(SharedString::new());
    app.set_work_done(0);
    app.set_work_can_stop(true);
    app.set_work_stopping(false);
    app.set_notice(SharedString::new());
    app.set_screen(Screen::Moving);
    let live = Live {
        app: app.as_weak(),
        lines: Arc::new(
            lines
                .iter()
                .map(|l| l.iter().map(|&i| picked[i].target.clone()).collect())
                .collect(),
        ),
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
                    tr!(
                        "The removal stopped. What was moved is in Quarantine and can be restored."
                    ),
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
        Some(letter) => tr!("Drive {0} is full", letter),
        None => tr!("The drive is full"),
    }
}

/// What came of a removal, with what was left out and why, in English.
pub(super) struct Done {
    out: Outcome,
    skipped: Vec<(Picked, String)>,
}

pub(super) fn finished(app: &MainWindow, out: Outcome) {
    let items = || out.records.iter().flat_map(|m| &m.items);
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
    with(|s| {
        s.skipped = skipped.iter().map(|(p, _)| p.clone()).collect();
        let moved = items().any(|i| i.state.held());
        s.last_group = moved.then(|| out.group.clone());
    });
    let done = Done { out, skipped };
    show_done(app, &done);
    with(|s| s.done = Some(done));
    refresh(app);
    app.set_screen(Screen::Moved);
    crate::apps::look_again(app);
}

pub(super) fn show_done(app: &MainWindow, done: &Done) {
    let (out, mut skipped) = (&done.out, done.skipped.clone());
    let items = out.records.iter().flat_map(|m| &m.items);
    let end = out.records.iter().find_map(|m| Some((m, m.ended.clone()?)));
    let moved = fold::count(items.filter(|i| i.state.held()).map(|i| &i.target));
    let bytes: u64 = out.records.iter().map(Manifest::held_bytes).sum();
    // Nothing was even started when there was no room for the first record.
    let no_room = out.refused.iter().any(|(_, why)| *why == OpError::Full);
    let full = no_room || matches!(end, Some((_, Ended::Full)));
    let waiting = skipped.iter().filter(|(_, why)| why == BEFORE).count();
    let alike = |a: &(Picked, String), b: &(Picked, String)| a.1 == b.1 && a.0.app == b.0.app;
    let rest = match fold::lines(&skipped, |s| &s.0.target, alike).len() {
        0 => String::new(),
        n if moved > 0 => trn!(
            n,
            "The other item wasn't changed.",
            "The other {n} items weren't changed."
        ),
        _ => tr!("Nothing on this PC was changed."),
    };
    let (title, text) = match &end {
        _ if full => (
            end.as_ref()
                .map_or_else(|| tr!("The drive is full"), |(m, _)| full_drive(m)),
            if moved > 0 {
                format!("{rest} {}", tr!("Free up some space, then try again."))
            } else {
                tr!("Free up some space, then try again.")
            },
        ),
        Some((_, Ended::Failed(why))) => (
            tr!("Residue couldn't go on"),
            format!("{} {rest}", show(why)),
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
        tr!("Removal stopped").into()
    } else {
        tr!("Removal complete").into()
    });
    app.set_result_big(tr!("{0} moved", moved).into());
    app.set_result_note(if moved == 0 {
        tr!("No items were changed.").into()
    } else if full {
        tr!("They are in Quarantine and can be restored.").into()
    } else {
        space_note(bytes).into()
    });
    let lines = fold::lines(&skipped, |s| &s.0.target, alike);
    app.set_result_skipped_title(
        tr!("{0} skipped", trn!(lines.len(), "{n} item", "{n} items")).into(),
    );
    app.set_result_skipped(list(lines.iter().map(|line| {
        let (p, why) = &skipped[line[0]];
        let folded = fold::words(line.iter().map(|&i| &skipped[i].0.target));
        SkippedRow {
            app: p.app.clone().into(),
            path: folded
                .map_or_else(|| place(&p.target), |(_, names)| names)
                .into(),
            why: show(why).into(),
        }
    })));
    app.set_result_can_retry(untried || !skipped.is_empty());
    app.set_result_can_undo(moved > 0);
}
