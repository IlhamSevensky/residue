//! The Quarantine screen: what is in it, restoring and deleting.

use std::sync::atomic::Ordering;
use std::sync::Mutex;
use std::time::SystemTime;

use residue_removal::{
    Ended, Entry, Manifest, OpError, Phase, Removal, Scope, State as Moved, Watch,
    REMIND_AFTER_DAYS,
};
use residue_scan::summary::format_size;
use slint::{ComponentHandle, SharedString, Weak};

use super::closing::{begin, is_busy, over, show_closing, stop, Doing, BUSY};
use super::moving::kind_of;
use super::selection::{cut_text, refresh};
use super::with;
use crate::desk::{desk, Desk, Trouble};
use crate::results::plural;
use crate::ui::list;
use crate::{life, win, Conflict, MainWindow, QuarantineEntry, QuarantineItem, Screen};

/// `26 Dec 2026`
pub fn day(y: u16, m: u16, d: u16) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let month = MONTHS
        .get((m as usize).wrapping_sub(1))
        .copied()
        .unwrap_or_default();
    format!("{d} {month} {y}")
}

/// `Today, 19:42` or `26 Dec 2026, 19:42`.
pub fn when(rfc3339: &str) -> String {
    let Some([y, m, d, h, min]) = win::local_time(rfc3339) else {
        return rfc3339.to_string();
    };
    let now = win::local_time(&residue_core::time::rfc3339(SystemTime::now()));
    if now.is_some_and(|n| n[..3] == [y, m, d]) {
        return format!("Today, {h:02}:{min:02}");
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
            newer,
            ..
        } => {
            return QuarantineEntry {
                title: when_of(batch).into(),
                apps: if *newer {
                    "Can't be restored with this version"
                } else {
                    "Can't be restored automatically"
                }
                .into(),
                damaged: if *newer {
                    why.into()
                } else {
                    format!(
                        "{}, so Residue can't tell where everything belongs. The files are still here. Save a copy before you delete them.",
                        why.trim_end_matches('.')
                    )
                    .into()
                },
                newer: *newer,
                admin: *scope == Scope::Machine && !*newer,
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
        names.push_str(&format!(" and {more} more"));
    }
    let days = r.days_old(SystemTime::now());
    let reminder = if let Some(u) = desk.unfinished(r) {
        cut_text(&u)
    } else if days >= REMIND_AFTER_DAYS {
        format!("In Quarantine for {days} days. If you haven't needed these items, you can delete them permanently.")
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
        items: list(r.held().map(|(_, i)| QuarantineItem {
            app: i.app.clone().into(),
            kind: kind_of(&i.target).into(),
            path: i.target.display().into(),
            size: i.size_bytes.map(format_size).unwrap_or_default().into(),
        })),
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
    let count: usize = removals().map(|r| r.held().count()).sum();
    app.set_quarantine_count(count as i32);
    app.set_quarantine_total(
        match (entries.len(), bytes) {
            (0, _) => "Empty".to_string(),
            (n, 0) if count == 0 => plural(n, "removal", "removals"),
            (_, 0) => "0 bytes".to_string(),
            _ => format_size(bytes),
        }
        .into(),
    );
    app.set_quarantine_hint(
        match (entries.len(), bytes) {
            (0, _) => "Quarantine is empty. Removed items appear here so you can restore them.",
            (_, 0) if count == 0 => "Residue can't put these files back by itself.",
            (_, 0) => "You can restore these items at any time.",
            _ => "Items here still use disk space. Restore them, or delete them permanently to free it.",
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
                app.set_notice("Waiting for administrator permission…".into())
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
    saying: &str,
    job: impl FnOnce(&Note) -> T + Send + 'static,
    after: impl FnOnce(&MainWindow, T) + Send + 'static,
) {
    if BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    begin(what);
    app.set_notice(saying.into());
    with(|s| s.progress = (0, all));
    let note = Note {
        app: app.as_weak(),
        all,
        back: Mutex::default(),
    };
    std::thread::spawn(move || {
        let kind = match what {
            Doing::Deleting => "deletion",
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
                None => life::tell(&app, "What isn't back in its place is still in Quarantine."),
            }
            crate::apps::look_again(&app);
        });
    });
}

pub(super) fn restore(app: &MainWindow, r: Removal, which: Option<Vec<(Scope, u32)>>) {
    let mine = r.clone();
    let count = which.as_ref().map_or(r.held().count(), Vec::len);
    let only = which
        .as_ref()
        .filter(|w| w.len() == 1)
        .and_then(|w| r.held().find(|(s, i)| (*s, i.n) == w[0]))
        .map(|(_, i)| i.app.clone());
    run(
        app,
        Doing::Restoring,
        count,
        "Restoring…",
        move |note| desk().restore(&mine, which.as_deref(), note),
        move |app, troubles| {
            if app.get_interrupted() != "" {
                // It stopped early, and the bar says so.
            } else if troubles.is_empty() {
                app.set_notice(
                    match only {
                        Some(name) => format!("{name} was restored to its original location."),
                        None if count == 1 => {
                            "The item was restored to its original location.".into()
                        }
                        None => format!("{count} items were restored to their original locations."),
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
    app.set_tidy_note("Finishing an earlier deletion…".into());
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

pub(super) fn save_copy(app: &MainWindow, scope: Scope, batch: String) {
    let start = crate::data_dir().unwrap_or_default();
    let Some(to) = win::ask_folder(app, &start) else {
        return;
    };
    let shown = to.clone();
    run(
        app,
        Doing::Deleting,
        0,
        "Saving a copy…",
        move |_| desk().save_copy(scope, &batch, &to),
        move |app, r| {
            let note = match r {
                Ok((0, _)) => "There were no files to copy.".to_string(),
                Ok((n, 0)) => format!(
                    "{} copied to {}.",
                    plural(n as usize, "file", "files"),
                    shown.display()
                ),
                Ok((n, left)) => format!(
                    "{} copied to {}. {} couldn't be read and stayed in Quarantine.",
                    plural(n as usize, "file", "files"),
                    shown.display(),
                    plural(left, "file", "files")
                ),
                Err(e) => format!("Couldn't save a copy. {e}"),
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
        (1, Some(i)) => format!("Can't restore {}", i.app),
        (1, None) => "Can't restore these items".into(),
        (n, _) => format!("Can't restore {n} items"),
    };
    let paths: Vec<String> = known.iter().take(5).map(|i| i.target.display()).collect();
    let note = if first.why == OpError::Exists {
        "Residue never overwrites anything. Move or rename what is there now, then restore again."
    } else {
        "It stays in Quarantine."
    };
    app.set_conflict(Conflict {
        title: title.into(),
        text: first.why.to_string().into(),
        path: paths.join("\n").into(),
        note: note.into(),
        can_open: copy.is_some(),
    });
    with(|s| s.conflict_copy = copy);
    app.set_conflict_open(true);
}

pub(super) fn removal_at(entry: i32) -> Option<Removal> {
    with(|s| match s.entries.get(entry as usize) {
        Some(Entry::Removal(r)) => Some(r.clone()),
        _ => None,
    })
}

pub(super) fn problem(app: &MainWindow, what: &str, r: Result<(), OpError>, done: &str) {
    app.set_notice(match r {
        Ok(()) => done.into(),
        Err(e) => format!("{what} {e}").into(),
    });
}
