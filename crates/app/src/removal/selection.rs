//! What is listed, and what of it is selected.

use std::collections::HashSet;

use residue_core::{EvidenceClass, Finding, Report, Target};
use residue_removal::{Ended, Entry, IgnoreList, Picked, Removal, Unfinished};
use residue_text::{bytes as size_of, show, tr, trn};
use slint::{ComponentHandle, SharedString};

use super::quarantine::show_quarantine;
use super::{ignore_list, with, Left, State};
use crate::desk::desk;
use crate::fold;
use crate::results::{show_left_items, show_report};
use crate::ui::list;
use crate::{MainWindow, Pick};

/// Whether an item was moved, deleted or ignored since its list was made.
fn hidden(s: &State, ignored: Option<&IgnoreList>, t: &Target) -> bool {
    held(&s.entries).contains(t) || s.deleted.contains(t) || ignored.is_some_and(|l| l.contains(t))
}

pub(super) fn held(entries: &[Entry]) -> Vec<Target> {
    entries
        .iter()
        .flat_map(|e| match e {
            Entry::Removal(r) => r.held().map(|(_, i)| i.target.clone()).collect(),
            Entry::Damaged { .. } => Vec::new(),
        })
        .collect()
}

/// How many items an uninstalled app left that can still go to Quarantine.
pub fn can_still_move(left: &Left) -> usize {
    let (desk, ignored) = (desk(), ignore_list());
    let findings = &left.report.findings;
    with(|s| {
        let open = findings
            .iter()
            .filter(|f| !hidden(s, ignored.as_ref(), &f.target))
            .filter(|f| desk.blocked(f, Some(&left.record)).is_none());
        fold::count(open.map(|f| &f.target))
    })
}

/// Takes over a newer look at what an app left. What is in Quarantine stays on
/// the list, so that it shows again when it is restored.
pub fn merge(old: &mut Report, new: Report) {
    let held = with(|s| held(&s.entries));
    let there: Vec<Target> = new.findings.iter().map(|f| f.target.clone()).collect();
    let before = std::mem::replace(old, new);
    old.findings.extend(
        before
            .findings
            .into_iter()
            .filter(|f| held.contains(&f.target) && !there.contains(&f.target)),
    );
    for (n, f) in old.findings.iter_mut().enumerate() {
        f.id = format!("u-{:04}", n + 1);
    }
}

pub(super) fn select_safe(s: &mut State) {
    let desk = desk();
    let of = s.left.as_ref().map(|l| &l.record);
    let report = s.left.as_ref().map(|l| &l.report).or(s.full.as_ref());
    s.picked = report
        .iter()
        .flat_map(|r| &r.findings)
        .filter(|f| f.would_preselect && desk.blocked(f, of).is_none())
        .map(|f| f.id.clone())
        .collect();
    s.seen.clear();
    s.only_cache.clear();
    s.last_group = None;
}

/// Back to the last scan's results. Its selection starts over.
pub(super) fn show_scan(app: &MainWindow) {
    let was = with(|s| {
        let was = s.left.take().is_some();
        if was {
            select_safe(s);
        }
        was
    });
    if was {
        refresh(app);
    }
}

/// Reads the quarantine again and redraws both lists.
pub(super) fn refresh(app: &MainWindow) {
    let desk = desk();
    let entries = desk.list();
    let ignored = ignore_list();
    let held = held(&entries);
    show_quarantine(app, desk.as_ref(), &entries);
    let cut = cut_off(&entries).and_then(|r| desk.unfinished(r));
    app.set_interrupted_title(
        match &cut {
            Some(u) if u.restoring => tr!("The last restore was interrupted"),
            _ => tr!("The last removal was interrupted"),
        }
        .into(),
    );
    app.set_interrupted_action(
        match &cut {
            Some(u) if u.restoring && u.done < u.all => tr!("Continue"),
            Some(u) if !u.restoring && u.done > 0 => tr!("Restore"),
            _ => String::new(),
        }
        .into(),
    );
    app.set_interrupted(cut.as_ref().map(cut_text).unwrap_or_default().into());
    app.set_account_note(if desk.is_own_account() {
        SharedString::new()
    } else {
        tr!("Residue is running as another account, so items from your own account aren't shown. Start it without \"Run as administrator\" to see them.").into()
    });
    let (report, left, deleted) = with(|s| {
        s.entries = entries;
        let report = s.left.as_ref().map(|l| &l.report).or(s.full.as_ref());
        (report.cloned(), s.left.clone(), s.deleted.clone())
    });
    app.set_of_app(left.is_some());
    app.set_partly_read(left.is_none() && report.as_ref().is_some_and(Report::needs_admin));
    crate::apps::show_pending(app);
    let Some(mut report) = report else { return };
    let is_ignored = |f: &Finding| ignored.as_ref().is_some_and(|l| l.contains(&f.target));
    let hidden = report.findings.iter().filter(|f| is_ignored(f)).count();
    app.set_ignored_note(if hidden == 0 {
        SharedString::new()
    } else {
        tr!(
            "{0} hidden.",
            trn!(hidden, "{n} ignored item", "{n} ignored items")
        )
        .into()
    });
    report
        .findings
        .retain(|f| ![&held, &deleted].iter().any(|l| l.contains(&f.target)) && !is_ignored(f));
    let of = left.as_ref().map(|l| &l.record);
    let blocked: Vec<Option<String>> = report
        .findings
        .iter_mut()
        .map(|f| {
            let was = take_out_caches(f, &held);
            let why = || {
                "Its cache is in Quarantine. Scan again to choose what happens to the rest.".into()
            };
            desk.blocked(f, of).or_else(|| was.then(why))
        })
        .collect();
    let cards = match &left {
        None => show_report(app, &report, &blocked),
        Some(l) => show_left_items(app, l, &report, &blocked),
    };
    with(|s| {
        s.shown = report.findings;
        s.blocked = blocked;
        s.cards = cards;
        let there: HashSet<&String> = s.shown.iter().map(|f| &f.id).collect();
        s.picked.retain(|id| there.contains(id));
    });
    show_selection(app);
}

/// Leaves out of a folder's sizes the caches of it that are in Quarantine. Returns
/// whether there were any.
fn take_out_caches(f: &mut Finding, held: &[Target]) -> bool {
    let Some(c) = f.contents.as_mut() else {
        return false;
    };
    let is_held = |p: &str| {
        held.iter()
            .any(|t| matches!(t, Target::Folder { path } if path == p))
    };
    let (gone, left): (Vec<_>, Vec<_>) = std::mem::take(&mut c.inside.cache_folders)
        .into_iter()
        .partition(|p| is_held(&p.path));
    c.inside.cache_folders = left;
    let bytes: u64 = gone.iter().map(|p| p.bytes).sum();
    c.inside.cache = c.inside.cache.saturating_sub(bytes);
    c.bytes = c.bytes.saturating_sub(bytes);
    c.files = c
        .files
        .saturating_sub(gone.iter().map(|p| p.files).sum::<u64>());
    f.size_bytes = f.size_bytes.map(|b| b.saturating_sub(bytes));
    !gone.is_empty()
}

/// What of a selected finding goes: all of it, or only its caches.
fn picks_of(s: &State, f: &Finding) -> Vec<Picked> {
    let caches = if s.only_cache.contains(&f.id) {
        Picked::caches_of(f)
    } else {
        Vec::new()
    };
    if caches.is_empty() {
        vec![Picked::from(f)]
    } else {
        caches
    }
}

pub(super) fn cut_off(entries: &[Entry]) -> Option<&Removal> {
    entries.iter().find_map(|e| match e {
        Entry::Removal(r) if r.was_cut() => Some(r),
        _ => None,
    })
}

/// Whether something was being moved when Residue ended the last time.
pub fn was_cut_off() -> bool {
    with(|s| cut_off(&s.entries).is_some())
}

/// `Windows restarted before it finished. 5 of 14 items are in Quarantine. The other 9
/// weren't changed.`
pub(super) fn cut_text(u: &Unfinished) -> String {
    let why = match &u.why {
        Ended::Shutdown => tr!("Windows restarted before it finished."),
        Ended::Failed(why) => show(why),
        _ => tr!("Residue was closed before it finished."),
    };
    let rest = u.all - u.done;
    let what = match (u.restoring, u.done, rest) {
        (false, 0, _) => tr!("No items were changed."),
        (false, 1, 0) => tr!("The item is in Quarantine."),
        (false, n, 0) => tr!("All {0} items are in Quarantine.", n),
        (false, n, 1) => tr!(
            "{0} of {1} items are in Quarantine. The other one wasn't changed.",
            n,
            u.all
        ),
        (false, n, r) => tr!(
            "{0} of {1} items are in Quarantine. The other {2} weren't changed.",
            n,
            u.all,
            r
        ),
        (true, _, 0) => tr!("Everything is back in its place."),
        (true, 0, 1) => tr!("The item is still in Quarantine."),
        (true, 0, r) => tr!("All {0} items are still in Quarantine.", r),
        (true, n, 1) => tr!(
            "{0} of {1} items are back. The other one is still in Quarantine.",
            n,
            u.all
        ),
        (true, n, r) => tr!(
            "{0} of {1} items are back. The other {2} are still in Quarantine.",
            n,
            u.all,
            r
        ),
    };
    format!("{why} {what}")
}

/// 0 view only, 1 view it first, 2 can be selected.
pub(super) fn can(s: &State, i: usize) -> i32 {
    let f = &s.shown[i];
    if s.blocked[i].is_some() {
        0
    } else if f.class != EvidenceClass::Proof
        && matches!(f.target, Target::Folder { .. })
        && !s.seen.contains(&f.id)
    {
        1
    } else {
        2
    }
}

pub(super) fn show_selection(app: &MainWindow) {
    let pick = app.global::<Pick>();
    let (count, bytes) = with(|s| {
        let on = |i: usize| s.picked.contains(&s.shown[i].id);
        let n = s.shown.len();
        pick.set_can(list((0..n).map(|i| can(s, i))));
        pick.set_on(list((0..n).map(|i| if on(i) { 2 } else { 0 })));
        let open: Vec<Vec<usize>> = s
            .cards
            .iter()
            .map(|c| c.iter().copied().filter(|&i| can(s, i) == 2).collect())
            .collect();
        pick.set_card_can(list(open.iter().map(|c| !c.is_empty())));
        pick.set_card_on(list(open.iter().map(
            |c| match c.iter().filter(|&&i| on(i)).count() {
                0 => 0,
                k if k == c.len() => 2,
                _ => 1,
            },
        )));
        let mine = (0..n).filter(|&i| on(i));
        let mine: Vec<Picked> = mine.flat_map(|i| picks_of(s, &s.shown[i])).collect();
        let bytes: u64 = mine.iter().filter_map(|p| p.size_bytes).sum();
        (fold::count(mine.iter().map(|p| &p.target)), bytes)
    });
    let items = trn!(count, "{n} item", "{n} items");
    app.set_can_review(count > 0);
    app.set_review_button(tr!("Review {0}", items).into());
    app.set_selected(
        match (count, bytes) {
            (0, _) => tr!("No items selected"),
            (_, 0) => tr!("{0} selected", items),
            _ => format!("{} · {}", tr!("{0} selected", items), size_of(bytes)),
        }
        .into(),
    );
}

pub(super) fn toggle(app: &MainWindow, i: usize) {
    with(|s| {
        if i < s.shown.len() && can(s, i) == 2 {
            let id = s.shown[i].id.clone();
            if !s.picked.remove(&id) {
                s.picked.insert(id);
            }
        }
    });
    show_selection(app);
}

pub(super) fn toggle_card(app: &MainWindow, card: usize) {
    with(|s| {
        let Some(items) = s.cards.get(card) else {
            return;
        };
        let ids: Vec<String> = items
            .iter()
            .filter(|&&i| can(s, i) == 2)
            .map(|&i| s.shown[i].id.clone())
            .collect();
        if ids.iter().all(|id| s.picked.contains(id)) {
            ids.iter().for_each(|id| {
                s.picked.remove(id);
            });
        } else {
            s.picked.extend(ids);
        }
    });
    show_selection(app);
}

pub(super) fn picked_now() -> Vec<Picked> {
    with(|s| {
        s.shown
            .iter()
            .filter(|f| s.picked.contains(&f.id))
            .flat_map(|f| picks_of(s, f))
            .collect()
    })
}
