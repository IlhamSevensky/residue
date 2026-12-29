//! The Quarantine screen: what is in it, restoring and deleting.

use std::sync::atomic::Ordering;
use std::sync::Mutex;
use std::time::SystemTime;

use residue_core::Target;
use residue_removal::{
    Ended, Entry, Fault, Manifest, OpError, Phase, Removal, Scope, State as Moved, Watch,
    REMIND_AFTER_DAYS,
};
use residue_text::{bytes as size_of, day, show, tr, trn};
use slint::{ComponentHandle, SharedString, Weak};

use super::closing::{begin, is_busy, over, show_closing, stop, Asked, Doing, BUSY};
use super::moving::kind_of;
use super::selection::{cut_text, refresh};
use super::with;
use crate::desk::{desk, Desk, Kept, Trouble};
use crate::fold;
use crate::ui::{list, place, said};
use crate::{
    life, win, Busy, BusyButton, Conflict, MainWindow, QuarantineEntry, QuarantineItem, Screen,
};

/// `Today, 19:42` or `26 Dec 2026, 19:42`.
pub fn when(rfc3339: &str) -> String {
    let Some([y, m, d, h, min]) = win::local_time(rfc3339) else {
        return rfc3339.to_string();
    };
    let now = win::local_time(&residue_core::time::rfc3339(SystemTime::now()));
    if now.is_some_and(|n| n[..3] == [y, m, d]) {
        return format!("{}, {h:02}:{min:02}", tr!("Today"));
    }
    format!("{}, {h:02}:{min:02}", day(y, m, d))
}

/// The time in a removal's name, `20261226-194205-7f3a`, as [`when`] shows it.
fn when_of(batch: &str) -> String {
    let n = |a: usize, b: usize| batch.get(a..b).unwrap_or_default();
    let (y, m, d) = (n(0, 4), n(4, 6), n(6, 8));
    let (h, min, s) = (n(9, 11), n(11, 13), n(13, 15));
    when(&format!("{y}-{m}-{d}T{h}:{min}:{s}Z"))
}

fn entry_row(desk: &dyn Desk, e: &Entry) -> QuarantineEntry {
    let r = match e {
        Entry::Removal(r) => r,
        Entry::Damaged {
            scope,
            why,
            batch,
            fault,
            ..
        } => {
            return QuarantineEntry {
                title: when_of(batch).into(),
                apps: match fault {
                    Fault::Newer => tr!("Can't be restored with this version"),
                    Fault::Lost => tr!("Can't be restored automatically"),
                    Fault::Unread => tr!("Can't be read right now"),
                }
                .into(),
                damaged: if *fault != Fault::Lost {
                    show(why).into()
                } else {
                    tr!("{0}, so Residue can't tell where everything belongs. The files are still here. Save a copy before you delete them.", show(why).trim_end_matches('.'))
                    .into()
                },
                newer: *fault != Fault::Lost,
                admin: *scope == Scope::Machine && *fault == Fault::Lost,
                ..Default::default()
            }
        }
    };
    let mut apps: Vec<&str> = Vec::new();
    for (_, i) in r.held() {
        if !apps.contains(&i.app.as_str()) {
            apps.push(&i.app);
        }
    }
    let more = apps.len().saturating_sub(4);
    let mut names = apps[..apps.len() - more].join(", ");
    if more > 0 {
        names = tr!("{0} and {1} more", names, more);
    }
    let days = r.days_old(SystemTime::now());
    let reminder = if let Some(u) = desk.unfinished(r) {
        cut_text(&u)
    } else if days >= REMIND_AFTER_DAYS {
        tr!("In Quarantine for {0} days. If you haven't needed these items, you can delete them permanently.", days)
    } else {
        String::new()
    };
    QuarantineEntry {
        title: when(&r.created_at).into(),
        newer: false,
        apps: names.into(),
        reminder: reminder.into(),
        damaged: SharedString::new(),
        admin: r.records.iter().any(|m| {
            m.items
                .iter()
                .any(|i| i.state.held() && desk.asks_for_admin(&i.target))
        }),
        items: list(lines_of(r).iter().map(|line| {
            let i = line[0].1;
            let folded = fold::words(line.iter().map(|(_, i)| &i.target));
            let (kind, path) =
                folded.unwrap_or_else(|| (show(kind_of(&i.target)), place(&i.target)));
            QuarantineItem {
                app: i.app.clone().into(),
                kind: kind.into(),
                path: path.into(),
                size: i.size_bytes.map(size_of).unwrap_or_default().into(),
            }
        })),
    }
}

/// What is held of a removal, line by line.
fn lines_of(r: &Removal) -> Vec<Vec<(Scope, &residue_removal::Item)>> {
    let held: Vec<_> = r.held().collect();
    fold::lines(&held, |(_, i)| &i.target, |a, b| a.1.app == b.1.app)
        .into_iter()
        .map(|line| line.into_iter().map(|n| held[n]).collect())
        .collect()
}

/// Puts back what one line of a removal stands for.
pub(super) fn restore_line(app: &MainWindow, r: Removal, line: usize) {
    let of_line = |l: &Vec<(Scope, &residue_removal::Item)>| -> Vec<(Scope, u32)> {
        l.iter().map(|(s, i)| (*s, i.n)).collect()
    };
    let which = lines_of(&r).get(line).map(of_line);
    if which.is_some() {
        restore(app, r, which);
    }
}

pub(super) fn show_quarantine(app: &MainWindow, desk: &dyn Desk, entries: &[Entry]) {
    let removals = || {
        entries.iter().filter_map(|e| match e {
            Entry::Removal(r) => Some(r),
            _ => None,
        })
    };
    let bytes: u64 = removals().map(Removal::held_bytes).sum();
    let count: usize = removals().map(|r| lines_of(r).len()).sum();
    app.set_quarantine_count(count as i32);
    app.set_quarantine_total(
        match (entries.len(), bytes) {
            (0, _) => tr!("Empty"),
            (n, 0) if count == 0 => trn!(n, "{n} removal", "{n} removals"),
            (_, 0) => tr!("0 bytes"),
            _ => size_of(bytes),
        }
        .into(),
    );
    app.set_quarantine_hint(
        match (entries.len(), bytes) {
            (0, _) => tr!("Quarantine is empty. Removed items appear here so you can restore them."),
            (_, 0) if count == 0 => tr!("Residue can't put these files back by itself."),
            (_, 0) => tr!("You can restore these items at any time."),
            _ => tr!("Items here still use disk space. Restore them, or delete them permanently to free it."),
        }
        .into(),
    );
    app.set_quarantine(list(entries.iter().map(|e| entry_row(desk, e))));
}

/// Follows a restore or deletion.
pub(super) struct Note {
    app: Weak<MainWindow>,
    /// How many items were asked for.
    all: usize,
    /// For each record, how many of its items were back before, and are now.
    back: Mutex<Vec<(String, usize, usize)>>,
}

impl Watch for Note {
    fn phase(&self, p: Phase) {
        if p == Phase::AskingForAdmin {
            let _ = self.app.upgrade_in_event_loop(|app| {
                app.set_notice(tr!("Waiting for administrator permission…").into())
            });
        }
    }
    fn progress(&self, m: &Manifest) {
        let restored = m.items.iter().filter(|i| i.state == Moved::Restored);
        let now = restored.count();
        let done = {
            let mut back = self.back.lock().unwrap_or_else(|e| e.into_inner());
            match back.iter_mut().find(|(batch, ..)| *batch == m.batch) {
                Some((.., last)) => *last = now,
                None => back.push((m.batch.clone(), now, now)),
            }
            back.iter().map(|(_, first, last)| last - first).sum()
        };
        let all = self.all;
        let _ = self.app.upgrade_in_event_loop(move |app| {
            with(|s| s.progress = (done, all));
            show_closing(&app, Doing::Restoring, done, all);
        });
    }
    fn stop(&self) -> bool {
        stop().is_some()
    }
    fn why(&self) -> Ended {
        stop().clone().unwrap_or(Ended::Asked)
    }
}

/// Runs `job` on a thread, then `after` in the window.
pub(super) fn run<T: Send + 'static>(
    app: &MainWindow,
    what: Doing,
    all: usize,
    asked: Asked,
    job: impl FnOnce(&Note) -> T + Send + 'static,
    after: impl FnOnce(&MainWindow, T) + Send + 'static,
) {
    if BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    begin(app, what, asked);
    app.set_notice(app.global::<Busy>().get_what());
    with(|s| s.progress = (0, all));
    let note = Note {
        app: app.as_weak(),
        all,
        back: Mutex::default(),
    };
    std::thread::spawn(move || {
        let kind = match what {
            Doing::Deleting => "deletion",
            Doing::Copying => "copy",
            _ => "restore",
        };
        let result = life::guard_work(kind, || job(&note));
        let _ = note.app.upgrade_in_event_loop(move |app| {
            if over(&app) {
                return;
            }
            app.set_notice(SharedString::new());
            refresh(&app);
            match result {
                Some(r) => after(&app, r),
                None => life::tell(
                    &app,
                    tr!("What isn't back in its place is still in Quarantine."),
                ),
            }
            crate::apps::look_again(&app);
        });
    });
}

pub(super) fn restore(app: &MainWindow, r: Removal, which: Option<Vec<(Scope, u32)>>) {
    let mine = r.clone();
    let all = which.as_ref().map_or(r.held().count(), Vec::len);
    // The lines that are asked for, by their place in the list.
    let asked_for = |(s, i): &(Scope, &residue_removal::Item)| {
        which.as_ref().is_none_or(|w| w.contains(&(*s, i.n)))
    };
    let of_r = lines_of(&r);
    let lines: Vec<(usize, String)> = of_r
        .iter()
        .enumerate()
        .filter(|(_, l)| l.iter().any(asked_for))
        .map(|(n, l)| (n, l[0].1.app.clone()))
        .collect();
    let count = lines.len();
    let line = lines.first().filter(|_| which.is_some() && count == 1);
    let (item, only) = (line.map(|l| l.0), line.map(|l| l.1.clone()));
    let entry = with(|s| {
        let is_it = |e: &Entry| matches!(e, Entry::Removal(o) if o.group == r.group);
        s.entries.iter().position(is_it)
    });
    let asked = Asked {
        entry: entry.map_or(-1, |e| e as i32),
        button: match item {
            Some(_) => BusyButton::Restore,
            None => BusyButton::RestoreAll,
        },
        item: item.map_or(-1, |i| i as i32),
    };
    run(
        app,
        Doing::Restoring,
        all,
        asked,
        move |note| desk().restore(&mine, which.as_deref(), note),
        move |app, troubles| {
            if app.get_interrupted() != "" {
                // It stopped early, and the bar says so.
            } else if troubles.is_empty() {
                app.set_notice(
                    match only {
                        Some(name) => tr!("{0} was restored to its original location.", name),
                        None if count == 1 => {
                            tr!("The item was restored to its original location.")
                        }
                        None => tr!(
                            "{0} items were restored to their original locations.",
                            count
                        ),
                    }
                    .into(),
                );
                if app.get_screen() == Screen::Moved {
                    app.set_screen(Screen::Results);
                }
            } else {
                show_conflict(app, &r, &troubles);
            }
        },
    );
}

/// Finishes deletions that were cut off, without anyone waiting for it.
pub fn tidy(app: &MainWindow) {
    if !desk().needs_tidying() {
        return;
    }
    app.set_tidy_note(tr!("Finishing an earlier deletion…").into());
    let weak = app.as_weak();
    std::thread::spawn(move || {
        life::guard_work("tidying up", || desk().tidy());
        let _ = weak.upgrade_in_event_loop(|app| {
            app.set_tidy_note(SharedString::new());
            if !is_busy() {
                refresh(&app);
            }
        });
    });
}

/// Copies files out of Quarantine; `entry` is the removal whose button asked for it.
pub(super) fn save_copy(app: &MainWindow, what: Kept, entry: Option<i32>) {
    let title = tr!("Choose where to save the copy");
    let to = match win::Ask::folder(&title, &crate::documents()).show(app) {
        Ok(Some(to)) => to,
        Ok(None) => return,
        Err(e) => {
            app.set_notice(e.into());
            return;
        }
    };
    let shown = to.clone();
    run(
        app,
        Doing::Copying,
        0,
        entry.map_or(Asked::ELSEWHERE, |entry| Asked {
            entry,
            button: BusyButton::Copy,
            item: -1,
        }),
        move |_| desk().save_copy(&what, &to),
        move |app, r| {
            let note = match r {
                Ok((0, 0)) => tr!("There were no files to copy."),
                Ok((0, left)) => tr!(
                    "Couldn't save a copy. {0} couldn't be read. Run Residue as administrator, then try again.",
                    trn!(left, "{n} file", "{n} files")
                ),
                Ok((n, 0)) => tr!(
                    "{0} copied to {1}.",
                    trn!(n as usize, "{n} file", "{n} files"),
                    shown.display()
                ),
                Ok((n, left)) => tr!(
                    "{0} copied to {1}. {2} couldn't be read and stayed in Quarantine.",
                    trn!(n as usize, "{n} file", "{n} files"),
                    shown.display(),
                    trn!(left, "{n} file", "{n} files")
                ),
                Err(e) => format!("{} {}", tr!("Couldn't save a copy."), said(&e)),
            };
            app.set_notice(note.into());
        },
    );
}

fn show_conflict(app: &MainWindow, r: &Removal, troubles: &[Trouble]) {
    let item = |t: &Trouble| {
        r.held()
            .find(|(s, i)| *s == t.scope && Some(i.n) == t.n)
            .map(|(_, i)| i.clone())
    };
    let first = &troubles[0];
    let known: Vec<_> = troubles.iter().filter_map(item).collect();
    let copy = first
        .n
        .and_then(|n| desk().copy_of(r, first.scope, n))
        .filter(|p| p.is_dir());
    let title = match (troubles.len(), known.first()) {
        (1, Some(i)) => tr!("Can't restore {0}", i.app),
        (1, None) => tr!("Can't restore these items"),
        (n, _) => tr!("Can't restore {0} items", n),
    };
    let paths: Vec<String> = known.iter().take(5).map(|i| place(&i.target)).collect();
    // Something new is in the way. The old files can still be had next to it.
    let files = |t: &&Trouble| {
        let i = item(t);
        let is_file =
            i.is_some_and(|i| matches!(i.target, Target::File { .. } | Target::Folder { .. }));
        t.scope == first.scope && t.why == OpError::Exists && is_file
    };
    let blocked: Vec<u32> = troubles.iter().filter(files).filter_map(|t| t.n).collect();
    let record = r.records.iter().find(|m| m.scope == first.scope);
    let kept = record.filter(|_| !blocked.is_empty()).map(|m| Kept {
        scope: first.scope,
        batch: m.batch.clone(),
        items: Some(blocked),
    });
    let note = if kept.is_some() {
        tr!("Residue never overwrites anything. You can save a copy of the old files somewhere else, or move what is there now and restore again.")
    } else if first.why == OpError::Exists {
        tr!("Residue never overwrites anything. Move or rename what is there now, then restore again.")
    } else {
        tr!("It stays in Quarantine.")
    };
    app.set_conflict(Conflict {
        title: title.into(),
        text: said(&first.why).into(),
        path: paths.join("\n").into(),
        note: note.into(),
        can_open: copy.is_some(),
        can_copy: kept.is_some(),
    });
    with(|s| {
        s.conflict_copy = copy;
        s.conflict_kept = kept;
    });
    app.set_conflict_open(true);
}

/// A restore that something new is in the way of, for the pictures of the preview.
#[cfg(not(windows))]
pub fn show_refused(app: &MainWindow) {
    let kept = residue_removal::Item {
        n: 1,
        state: Moved::Moved,
        target: Target::Folder {
            path: r"C:\Users\Ann\AppData\Roaming\Harbor Mail".into(),
        },
        app: "Harbor Mail".into(),
        class: residue_core::EvidenceClass::Weak,
        size_bytes: Some(48 << 20),
        saved_sha256: None,
        open_to_others: None,
        open_programs: Vec::new(),
        homes: Vec::new(),
        note: None,
    };
    let mut r = with(|s| {
        s.entries.iter().find_map(|e| match e {
            Entry::Removal(r) => Some(r.clone()),
            _ => None,
        })
    });
    if let Some(r) = &mut r {
        r.records.truncate(1);
        r.records[0].items = vec![kept];
        let why = Trouble {
            scope: r.records[0].scope,
            n: Some(1),
            why: OpError::Exists,
        };
        show_conflict(app, r, &[why]);
    }
}

pub(super) fn removal_at(entry: i32) -> Option<Removal> {
    with(|s| match s.entries.get(entry as usize) {
        Some(Entry::Removal(r)) => Some(r.clone()),
        _ => None,
    })
}

pub(super) fn problem(app: &MainWindow, what: String, r: Result<(), OpError>, done: String) {
    app.set_notice(match r {
        Ok(()) => done.into(),
        Err(e) => format!("{what} {}", said(&e)).into(),
    });
}
