//! Selecting, removing, restoring and deleting: what the window's buttons do.
//! Everything that can take a while runs on a thread of its own.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::SystemTime;

use residue_core::app::AppRecord;
use residue_core::{EvidenceClass, EvidenceKind, Finding, FolderFacts, Report, Target};
use residue_removal::{
    in_order, Ended, Entry, IgnoreList, Manifest, OpError, Outcome, Phase, Picked, Removal, Scope,
    State as Moved, Unfinished, Watch, REMIND_AFTER_DAYS,
};
use residue_scan::summary::{format_size, initials, kind_label};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel, Weak};

use crate::desk::{desk, Desk, Trouble};
use crate::results::{plural, show_left_items, show_report, tint};
use crate::{
    life, win, Conflict, Details, InsideRow, MainWindow, Pick, QuarantineEntry, QuarantineItem,
    ReviewRow, SkippedRow, WorkRow,
};

/// What one app left behind, for the results screen.
#[derive(Clone)]
pub struct Left {
    pub record: AppRecord,
    pub report: Report,
    /// Bytes in its folders before and after.
    pub freed: (u64, u64),
    /// Other versions of it that are still installed.
    pub beside: Vec<String>,
}

#[derive(Default)]
struct State {
    /// The scan as it was; what is exported.
    full: Option<Report>,
    /// What an uninstalled app left, while the results screen shows that instead.
    left: Option<Left>,
    /// Deleted from Quarantine since these lists were made.
    deleted: Vec<Target>,
    /// Without what is in quarantine or ignored; what the screen shows. Numbers
    /// in the window are positions in here.
    shown: Vec<Finding>,
    blocked: Vec<Option<String>>,
    /// The findings behind each card.
    cards: Vec<Vec<usize>>,
    /// Ids of selected findings, and of folders whose details were viewed.
    picked: HashSet<String>,
    /// Ids of folders of which only the cache goes.
    only_cache: HashSet<String>,
    seen: HashSet<String>,
    entries: Vec<Entry>,
    details: Option<usize>,
    skipped: Vec<Picked>,
    last_group: Option<String>,
    conflict_copy: Option<PathBuf>,
    /// How many items of the restore at hand are back, and how many were asked for.
    progress: (usize, usize),
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

static BUSY: AtomicBool = AtomicBool::new(false);

/// Whether something is being moved right now.
pub fn is_busy() -> bool {
    BUSY.load(Ordering::SeqCst)
}

/// Why the job at hand should end after its item, once something asked for that.
static STOP: Mutex<Option<Ended>> = Mutex::new(None);

fn stop() -> MutexGuard<'static, Option<Ended>> {
    STOP.lock().unwrap_or_else(|e| e.into_inner())
}

/// Ends the job at hand after its item. The first reason counts.
pub fn ask_to_stop(why: Ended) {
    stop().get_or_insert(why);
}

/// What the job at hand is, for someone who closes the window in the middle of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Doing {
    Moving,
    Restoring,
    Deleting,
}

static DOING: Mutex<Option<Doing>> = Mutex::new(None);

fn doing() -> MutexGuard<'static, Option<Doing>> {
    DOING.lock().unwrap_or_else(|e| e.into_inner())
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

pub fn last_report() -> Option<Report> {
    with(|s| s.full.clone())
}

fn ignore_list() -> Option<IgnoreList> {
    desk().ignore_path().map(|p| IgnoreList::load(&p))
}

/// A scan has finished: only what is safe to remove starts selected.
pub fn new_report(app: &MainWindow, report: Report) {
    with(|s| {
        s.full = Some(report);
        s.left = None;
        s.deleted.clear();
        select_safe(s);
    });
    app.set_has_results(true);
    refresh(app);
}

/// Shows what an uninstalled app left, in place of the last scan.
pub fn show_left(app: &MainWindow, left: Left) {
    with(|s| {
        s.left = Some(left);
        select_safe(s);
    });
    refresh(app);
    app.set_screen(2);
}

/// How many items of the app being reviewed can still be removed.
pub fn left_over() -> usize {
    with(|s| match s.left {
        Some(_) => s.blocked.iter().filter(|b| b.is_none()).count(),
        None => 0,
    })
}

/// Whether an item was moved, deleted or ignored since its list was made.
fn hidden(s: &State, ignored: Option<&IgnoreList>, t: &Target) -> bool {
    held(&s.entries).contains(t) || s.deleted.contains(t) || ignored.is_some_and(|l| l.contains(t))
}

fn held(entries: &[Entry]) -> Vec<Target> {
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
        findings
            .iter()
            .filter(|f| !hidden(s, ignored.as_ref(), &f.target))
            .filter(|f| desk.blocked(f, Some(&left.record)).is_none())
            .count()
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

/// Shows the newer list of the app under review, if there is one. What was
/// selected or viewed stays so.
pub fn update_left(app: &MainWindow, all: &[Left]) {
    let changed = with(|s| {
        let now = s.left.as_mut()?;
        let new = all
            .iter()
            .find(|l| l.record.app.id == now.record.app.id)?
            .clone();
        let targets =
            |r: &Report| -> Vec<Target> { r.findings.iter().map(|f| f.target.clone()).collect() };
        if targets(&now.report) == targets(&new.report) {
            return None;
        }
        let old = std::mem::replace(&mut now.report, new.report.clone()).findings;
        let moved = |ids: &HashSet<String>| -> HashSet<String> {
            let kept = |f: &&Finding| {
                old.iter()
                    .any(|o| o.target == f.target && ids.contains(&o.id))
            };
            let ids = new.report.findings.iter().filter(kept);
            ids.map(|f| f.id.clone()).collect()
        };
        s.picked = moved(&s.picked);
        s.only_cache = moved(&s.only_cache);
        s.seen = moved(&s.seen);
        Some(())
    });
    if changed.is_some() {
        refresh(app);
    }
}

fn select_safe(s: &mut State) {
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
fn show_scan(app: &MainWindow) {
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
fn refresh(app: &MainWindow) {
    let desk = desk();
    let entries = desk.list();
    let ignored = ignore_list();
    let held = held(&entries);
    show_quarantine(app, desk.as_ref(), &entries);
    let cut = cut_off(&entries).and_then(|r| desk.unfinished(r));
    app.set_interrupted_title(
        match &cut {
            Some(u) if u.restoring => "The last restore was interrupted",
            _ => "The last removal was interrupted",
        }
        .into(),
    );
    app.set_interrupted_action(
        match &cut {
            Some(u) if u.restoring && u.done < u.all => "Continue",
            Some(u) if !u.restoring && u.done > 0 => "Restore",
            _ => "",
        }
        .into(),
    );
    app.set_interrupted(cut.as_ref().map(cut_text).unwrap_or_default().into());
    app.set_account_note(if desk.is_own_account() {
        SharedString::new()
    } else {
        "Residue is running as another account, so items from your own account aren't shown. Start it without \"Run as administrator\" to see them.".into()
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
        format!(
            "{} hidden.",
            plural(hidden, "ignored item", "ignored items")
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
            let why =
                || "Its cache is in Quarantine. Scan again to choose what happens to the rest.";
            desk.blocked(f, of).or_else(|| was.then(|| why().into()))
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

fn cut_off(entries: &[Entry]) -> Option<&Removal> {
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
fn cut_text(u: &Unfinished) -> String {
    let why = match &u.why {
        Ended::Shutdown => "Windows restarted before it finished.".to_string(),
        Ended::Failed(why) => why.clone(),
        _ => "Residue was closed before it finished.".to_string(),
    };
    let rest = u.all - u.done;
    let what = match (u.restoring, u.done, rest) {
        (false, 0, _) => "No items were changed.".to_string(),
        (false, 1, 0) => "The item is in Quarantine.".to_string(),
        (false, n, 0) => format!("All {n} items are in Quarantine."),
        (false, n, 1) => format!(
            "{n} of {} items are in Quarantine. The other one wasn't changed.",
            u.all
        ),
        (false, n, r) => format!(
            "{n} of {} items are in Quarantine. The other {r} weren't changed.",
            u.all
        ),
        (true, _, 0) => "Everything is back in its place.".to_string(),
        (true, 0, 1) => "The item is still in Quarantine.".to_string(),
        (true, 0, r) => format!("All {r} items are still in Quarantine."),
        (true, n, 1) => format!(
            "{n} of {} items are back. The other one is still in Quarantine.",
            u.all
        ),
        (true, n, r) => format!(
            "{n} of {} items are back. The other {r} are still in Quarantine.",
            u.all
        ),
    };
    format!("{why} {what}")
}

/// 0 view only, 1 view it first, 2 can be selected.
fn can(s: &State, i: usize) -> i32 {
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

fn show_selection(app: &MainWindow) {
    let model = |v: Vec<i32>| ModelRc::new(VecModel::from(v));
    let pick = app.global::<Pick>();
    let (count, bytes) = with(|s| {
        let on = |i: usize| s.picked.contains(&s.shown[i].id);
        let n = s.shown.len();
        pick.set_can(model((0..n).map(|i| can(s, i)).collect()));
        pick.set_on(model((0..n).map(|i| if on(i) { 2 } else { 0 }).collect()));
        let open: Vec<Vec<usize>> = s
            .cards
            .iter()
            .map(|c| c.iter().copied().filter(|&i| can(s, i) == 2).collect())
            .collect();
        pick.set_card_can(ModelRc::new(VecModel::from(
            open.iter().map(|c| !c.is_empty()).collect::<Vec<_>>(),
        )));
        pick.set_card_on(model(
            open.iter()
                .map(|c| match c.iter().filter(|&&i| on(i)).count() {
                    0 => 0,
                    k if k == c.len() => 2,
                    _ => 1,
                })
                .collect(),
        ));
        let mine = (0..n).filter(|&i| on(i));
        mine.flat_map(|i| picks_of(s, &s.shown[i]))
            .fold((0usize, 0u64), |(c, b), p| {
                (c + 1, b + p.size_bytes.unwrap_or(0))
            })
    });
    let items = plural(count, "item", "items");
    app.set_can_review(count > 0);
    app.set_review_button(format!("Review {items}").into());
    app.set_selected(
        match (count, bytes) {
            (0, _) => "No items selected".to_string(),
            (_, 0) => format!("{items} selected"),
            _ => format!("{items} selected · {}", format_size(bytes)),
        }
        .into(),
    );
}

fn toggle(app: &MainWindow, i: usize) {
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

fn toggle_card(app: &MainWindow, card: usize) {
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

fn count_files(c: Option<&FolderFacts>) -> String {
    match c {
        Some(c) if c.files == 1 => "1 file".into(),
        Some(c) if c.complete => format!("{} files", grouped(c.files)),
        Some(c) => format!("More than {} files", grouped(c.files)),
        None => String::new(),
    }
}

/// `1,204`
fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(d);
    }
    out
}

/// Both sides of a finding: why it looks like a leftover, and why not.
fn details_of(id: usize, f: &Finding, blocked: Option<&String>, only_cache: bool) -> Details {
    let mut yes = Vec::new();
    let mut no = Vec::new();
    for e in &f.evidence {
        match e.kind {
            EvidenceKind::RecentlyChanged | EvidenceKind::SimilarName => no.push(e.detail.clone()),
            _ => yes.push(e.detail.clone()),
        }
    }
    let personal = f.contents.as_ref().map_or(0, |c| c.personal) as usize;
    if f.is_cache() {
        no.push("Getting it all again takes time, and an internet connection for downloads".into());
    } else if personal > 0 {
        no.push(format!(
            "{} that may be yours",
            plural(
                personal,
                "document, photo, video or saved game",
                "documents, photos, videos or saved games"
            )
        ));
    }
    let whole = f.contents.as_ref().map_or(0, |c| c.bytes);
    let cache = f.contents.as_ref().map_or(0, |c| c.inside.cache);
    if f.verdict.contains("saved games") {
        no.push("It may contain saved games or settings".into());
    }
    let list = |v: Vec<String>| {
        ModelRc::new(VecModel::from(
            v.into_iter().map(SharedString::from).collect::<Vec<_>>(),
        ))
    };
    Details {
        id: id as i32,
        app: f.app_guess.clone().into(),
        ini: initials(&f.app_guess).into(),
        tint: tint(&f.app_guess),
        path: f.target.display().into(),
        level: match f.class {
            _ if f.is_cache() => 5,
            EvidenceClass::Proof => 0,
            EvidenceClass::Strong => 1,
            EvidenceClass::Weak => 2,
        },
        size: f
            .contents
            .as_ref()
            .map(|c| format_size(c.bytes))
            .unwrap_or_default()
            .into(),
        files: count_files(f.contents.as_ref()).into(),
        about: f.verdict.clone().into(),
        yes: list(yes),
        no: list(no),
        personal: match personal {
            _ if f.is_cache() => "none expected. A cache holds copies.".into(),
            0 => "None found".into(),
            n => plural(n, "file", "files").into(),
        },
        blocked: blocked.cloned().unwrap_or_default().into(),
        folder: matches!(f.target, Target::Folder { .. }),
        cache: f.is_cache(),
        inside: ModelRc::new(VecModel::from(inside_rows(f))),
        all_note: format!("{}, the whole folder", format_size(whole)).into(),
        cache_note: if cache > 0 && cache < whole && blocked.is_none() {
            format!("{}. Everything else stays.", format_size(cache)).into()
        } else {
            SharedString::new()
        },
        only_cache,
    }
}

/// What a folder holds by kind. Empty when nothing in it is recognised: then the
/// size alone says as much.
fn inside_rows(f: &Finding) -> Vec<InsideRow> {
    let Some(c) = f.contents.as_ref().filter(|_| !f.is_cache()) else {
        return Vec::new();
    };
    let i = &c.inside;
    if i.is_empty() || !c.complete {
        return Vec::new();
    }
    let files = match c.personal {
        1 => "1 document, photo, video or saved game that may be yours".to_string(),
        n => format!("{n} documents, photos, videos or saved games that may be yours"),
    };
    let other = c.bytes.saturating_sub(i.cache + i.settings + i.personal);
    [
        (
            i.cache,
            "Cache",
            "Copies the app could load again".to_string(),
        ),
        (
            i.settings,
            "Settings and sign-in",
            "Your options and accounts in the app".to_string(),
        ),
        (i.personal, "Personal files", files),
        (
            other,
            "Other data",
            "Residue doesn't know what these files are".to_string(),
        ),
    ]
    .into_iter()
    .enumerate()
    .filter(|(_, (bytes, _, _))| *bytes > 0)
    .map(|(kind, (bytes, name, note))| InsideRow {
        kind: kind as i32,
        name: name.into(),
        note: note.into(),
        size: format_size(bytes).into(),
        share: bytes as f32 / c.bytes.max(1) as f32,
    })
    .collect()
}

fn view(app: &MainWindow, i: usize) {
    let details = with(|s| {
        let f = s.shown.get(i)?.clone();
        s.seen.insert(f.id.clone());
        s.details = Some(i);
        let only_cache = s.only_cache.contains(&f.id);
        Some(details_of(i, &f, s.blocked[i].as_ref(), only_cache))
    });
    if let Some(d) = details {
        show_selection(app);
        app.set_details(d);
        app.set_details_open(true);
    }
}

fn viewed() -> Option<Finding> {
    with(|s| s.details.and_then(|i| s.shown.get(i).cloned()))
}

/// Everything, or only the cache, of the folder whose details are open.
fn choose_only_cache(app: &MainWindow, on: bool) {
    let i = with(|s| {
        let i = s.details?;
        let id = s.shown.get(i)?.id.clone();
        if on {
            s.only_cache.insert(id);
        } else {
            s.only_cache.remove(&id);
        }
        Some(i)
    });
    if let Some(i) = i {
        view(app, i);
    }
}

fn picked_now() -> Vec<Picked> {
    with(|s| {
        s.shown
            .iter()
            .filter(|f| s.picked.contains(&f.id))
            .flat_map(|f| picks_of(s, f))
            .collect()
    })
}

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

fn review(app: &MainWindow) {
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
    app.set_review_rows(ModelRc::new(VecModel::from(rows)));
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

fn start(app: &MainWindow, picked: Vec<Picked>) {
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
    app.set_work_rows(ModelRc::new(VecModel::from(rows)));
    app.set_work_heading("Moving to Quarantine".into());
    app.set_work_note(SharedString::new());
    app.set_work_done(0);
    app.set_work_can_stop(true);
    app.set_work_stopping(false);
    app.set_notice(SharedString::new());
    app.set_screen(3);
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

/// Starts to follow a job. The caller has set [`BUSY`].
fn begin(what: Doing) {
    *stop() = None;
    *doing() = Some(what);
}

/// The job is over. Returns whether the window closes now, because it waited for that.
fn over(app: &MainWindow) -> bool {
    BUSY.store(false, Ordering::SeqCst);
    *doing() = None;
    if app.get_closing_open() {
        let _ = app.hide();
        let _ = slint::quit_event_loop();
        return true;
    }
    false
}

/// Drive letter of Quarantine, for the message that it is full.
fn full_drive(m: &Manifest) -> String {
    match desk().drive_of(m) {
        Some(letter) => format!("Drive {letter} is full"),
        None => "The drive is full".into(),
    }
}

/// The reason of an item that was never tried, as the store writes it down.
const BEFORE: &str = "Stopped before this item.";

fn finished(app: &MainWindow, out: Outcome) {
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
    app.set_result_skipped(ModelRc::new(VecModel::from(
        skipped
            .iter()
            .map(|(p, why)| SkippedRow {
                app: p.app.clone().into(),
                path: p.target.display().into(),
                why: why.into(),
            })
            .collect::<Vec<_>>(),
    )));
    app.set_result_can_retry(untried || !skipped.is_empty());
    app.set_result_can_undo(moved > 0);
    with(|s| {
        s.skipped = again;
        s.last_group = (moved > 0).then(|| out.group.clone());
    });
    refresh(app);
    app.set_screen(4);
    crate::apps::look_again(app);
}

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
        items: ModelRc::new(VecModel::from(
            r.held()
                .map(|(_, i)| QuarantineItem {
                    app: i.app.clone().into(),
                    kind: kind_of(&i.target).into(),
                    path: i.target.display().into(),
                    size: i.size_bytes.map(format_size).unwrap_or_default().into(),
                })
                .collect::<Vec<_>>(),
        )),
    }
}

fn show_quarantine(app: &MainWindow, desk: &dyn Desk, entries: &[Entry]) {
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
    app.set_quarantine(ModelRc::new(VecModel::from(
        entries
            .iter()
            .map(|e| entry_row(desk, e))
            .collect::<Vec<_>>(),
    )));
}

/// Follows a restore or deletion.
struct Note {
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
fn run<T: Send + 'static>(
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

fn restore(app: &MainWindow, r: Removal, which: Option<Vec<(Scope, u32)>>) {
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
                if app.get_screen() == 4 {
                    app.set_screen(2);
                }
            } else {
                show_conflict(app, &r, &troubles);
            }
        },
    );
}

/// Keeps the dialog up to date that shows while the window waits to close.
fn show_closing(app: &MainWindow, what: Doing, done: usize, all: usize) {
    if !app.get_closing_open() {
        return;
    }
    let left = all.saturating_sub(done + 1);
    app.set_closing_text(closing_text(what, left).into());
    app.set_closing_note(
        match what {
            _ if all < 2 => String::new(),
            Doing::Moving => format!("{done} of {all} items moved"),
            Doing::Restoring => format!("{done} of {all} items restored"),
            Doing::Deleting => String::new(),
        }
        .into(),
    );
    app.set_closing_share(done as f32 / all.max(1) as f32);
}

fn closing_text(what: Doing, left: usize) -> String {
    match (what, left) {
        (Doing::Moving, 0) => "Residue closes by itself when this item is in Quarantine.".into(),
        (Doing::Moving, 1) => "Residue closes by itself when this item is in Quarantine. The other one stays where it is.".into(),
        (Doing::Moving, n) => format!("Residue closes by itself when this item is in Quarantine. The other {n} stay where they are."),
        (Doing::Restoring, 0) => "Residue closes by itself when this item is back in its place.".into(),
        (Doing::Restoring, 1) => "Residue closes by itself when this item is back in its place. The other one stays in Quarantine, and you can restore it later.".into(),
        (Doing::Restoring, n) => format!("Residue closes by itself when this item is back in its place. The other {n} stay in Quarantine, and you can restore them later."),
        (Doing::Deleting, _) => "Residue closes by itself when these items are deleted. That can take a moment.".into(),
    }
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

fn save_copy(app: &MainWindow, scope: Scope, batch: String) {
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

fn removal_at(entry: i32) -> Option<Removal> {
    with(|s| match s.entries.get(entry as usize) {
        Some(Entry::Removal(r)) => Some(r.clone()),
        _ => None,
    })
}

fn problem(app: &MainWindow, what: &str, r: Result<(), OpError>, done: &str) {
    app.set_notice(match r {
        Ok(()) => done.into(),
        Err(e) => format!("{what} {e}").into(),
    });
}

/// Connects the window's buttons.
pub fn connect(app: &MainWindow) {
    macro_rules! on {
        ($obj:expr, $set:ident, |$app:ident $(, $arg:ident)*| $body:expr) => {{
            let weak = app.as_weak();
            $obj.$set(move |$($arg),*| {
                if let Some($app) = weak.upgrade() {
                    let $app = &$app;
                    $body;
                }
            });
        }};
    }
    let pick = app.global::<Pick>();
    on!(pick, on_toggle, |app, i| toggle(app, i as usize));
    on!(pick, on_toggle_card, |app, i| toggle_card(app, i as usize));
    on!(pick, on_view, |app, i| view(app, i as usize));
    on!(app, on_review, |app| review(app));
    on!(app, on_details_only_cache, |app, on| choose_only_cache(
        app, on
    ));
    on!(app, on_details_ignore, |app| {
        if let (Some(f), Some(mut list)) = (viewed(), ignore_list()) {
            let saved = list
                .add(&f.target, &f.app_guess)
                .map_err(|e| OpError::Io(e.to_string()));
            refresh(app);
            problem(
                app,
                "Couldn't save this.",
                saved,
                &format!(
                    "{} is ignored and won't appear in later scans.",
                    f.app_guess
                ),
            );
        }
    });
    on!(app, on_stop_ignoring, |app| {
        if let Some(mut list) = ignore_list() {
            for i in list.items.clone() {
                let _ = list.remove(&i.target);
            }
            refresh(app);
        }
    });
    app.on_details_open_folder(|| {
        if let Some(Target::Folder { path }) = viewed().map(|f| f.target) {
            win::open_folder(path.as_ref());
        }
    });
    on!(app, on_start_removal, |app| start(app, picked_now()));
    on!(app, on_retry_removal, |app| {
        let again = with(|s| s.skipped.clone());
        start(app, again)
    });
    on!(app, on_stop_removal, |app| {
        ask_to_stop(Ended::Asked);
        app.set_work_stopping(true)
    });
    on!(app, on_keep_going, |app| {
        *stop() = None;
        app.set_closing_open(false)
    });
    on!(app, on_save_copy, |app, e| {
        let of = with(|s| match s.entries.get(e as usize) {
            Some(Entry::Damaged { scope, batch, .. }) => Some((*scope, batch.clone())),
            _ => None,
        });
        if let Some((scope, batch)) = of {
            save_copy(app, scope, batch);
        }
    });
    on!(app, on_undo_removal, |app| {
        let last = with(|s| {
            let g = s.last_group.clone()?;
            s.entries.iter().find_map(|e| match e {
                Entry::Removal(r) if r.group == g => Some(r.clone()),
                _ => None,
            })
        });
        if let Some(r) = last {
            restore(app, r, None);
        }
    });
    on!(app, on_back_to_results, |app| {
        if !is_busy() {
            app.set_notice(SharedString::new());
            if app.get_of_app() && left_over() == 0 {
                app.invoke_back_to_apps();
            } else {
                app.set_screen(2);
            }
        }
    });
    on!(app, on_show_leftovers, |app| {
        if !is_busy() && app.get_screen() != 1 {
            app.set_notice(SharedString::new());
            show_scan(app);
            app.set_screen(if app.get_has_results() { 2 } else { 0 });
        }
    });
    on!(app, on_show_quarantine, |app| {
        if !is_busy() && app.get_screen() != 1 {
            app.set_notice(SharedString::new());
            refresh(app);
            app.set_screen(5);
        }
    });
    on!(app, on_restore_item, |app, e, n| {
        if let Some(r) = removal_at(e) {
            let item = r.held().nth(n as usize).map(|(s, i)| (s, i.n));
            if let Some(item) = item {
                restore(app, r, Some(vec![item]));
            }
        }
    });
    on!(app, on_restore_removal, |app, e| {
        if let Some(r) = removal_at(e) {
            restore(app, r, None);
        }
    });
    on!(app, on_delete_removal, |app, e| {
        let Some(entry) = with(|s| s.entries.get(e as usize).cloned()) else {
            return;
        };
        let gone: Vec<Target> = match &entry {
            Entry::Removal(r) => r.held().map(|(_, i)| i.target.clone()).collect(),
            Entry::Damaged { .. } => Vec::new(),
        };
        run(
            app,
            Doing::Deleting,
            0,
            "Deleting…",
            move |note| match &entry {
                Entry::Removal(r) => desk().delete(r, note),
                Entry::Damaged { scope, batch, .. } => desk().discard(*scope, batch, note),
            },
            move |app, r| {
                if r.is_ok() {
                    // Else the lists would show them again: they are no longer
                    // in Quarantine, and nothing was scanned since.
                    with(|s| s.deleted.extend(gone));
                    refresh(app);
                }
                problem(
                    app,
                    "Couldn't delete everything.",
                    r,
                    "Deleted permanently.",
                )
            },
        )
    });
    app.on_open_quarantined(|e| {
        let folder = with(|s| match s.entries.get(e as usize) {
            Some(Entry::Damaged { folder, .. }) => Some(folder.clone()),
            _ => None,
        });
        if let Some(f) = folder {
            win::open_folder(&f);
        }
    });
    app.on_open_conflict_copy(|| {
        if let Some(p) = with(|s| s.conflict_copy.clone()) {
            win::open_folder(&p);
        }
    });
    let interrupted = || with(|s| cut_off(&s.entries).cloned());
    on!(app, on_interrupted_restore, |app| {
        if let Some(r) = interrupted() {
            // A restore goes on with what it was asked for, and nothing else.
            let left = r.to_restore();
            // There it shows how far it is; the other screens don't.
            app.set_screen(5);
            app.set_interrupted(SharedString::new());
            restore(app, r, (!left.is_empty()).then_some(left));
        }
    });
    on!(app, on_interrupted_dismiss, |app| {
        if let Some(r) = interrupted() {
            run(
                app,
                Doing::Restoring,
                0,
                "",
                move |note| desk().settle(&r, note),
                |app, r| problem(app, "Couldn't update the record.", r, ""),
            );
        }
    });
    refresh(app);
}

/// Whether the window has to stay for now. Closing it in the middle of an item would
/// leave that one undone, so the job stops after it and the window closes then.
pub fn keeps_open(app: &MainWindow) -> bool {
    let what = *doing();
    let Some(what) = what.filter(|_| is_busy()) else {
        return false;
    };
    if !app.get_closing_open() {
        ask_to_stop(Ended::Closed);
        app.set_closing_keep(
            match what {
                Doing::Moving => "Keep moving",
                Doing::Restoring => "Keep restoring",
                Doing::Deleting => "",
            }
            .into(),
        );
        app.set_closing_open(true);
        let (done, all) = match what {
            Doing::Moving => (
                app.get_work_done() as usize,
                app.get_work_rows().row_count(),
            ),
            _ => with(|s| s.progress),
        };
        show_closing(app, what, done, all);
    }
    true
}

#[cfg(all(test, not(windows)))]
mod tests {
    use super::*;
    use residue_core::app::{AppIdentity, AppSource, RecordOrigin};

    struct Quiet;
    impl Watch for Quiet {}

    fn report(paths: &[&str]) -> Report {
        let finding = |(n, p): (usize, &&str)| {
            let target = Target::Folder { path: (*p).into() };
            let class = EvidenceClass::Strong;
            let mut f = Finding::new(target, "Reel".into(), class, 60, vec![], String::new());
            f.id = format!("u-{:04}", n + 1);
            f
        };
        Report {
            schema_version: residue_core::SCHEMA_VERSION,
            tool_version: String::new(),
            channel: residue_core::channel::Channel::Staging,
            scanned_at: String::new(),
            machine: residue_core::MachineInfo {
                os: String::new(),
                elevated: false,
            },
            coverage: vec![],
            findings: paths.iter().enumerate().map(finding).collect(),
        }
    }

    #[test]
    fn what_is_in_quarantine_is_not_left_to_review_until_it_is_back() {
        std::env::set_var("RESIDUE_PREVIEW_PACE", "0");
        let app = AppIdentity {
            id: "HKLM:64:Reel".into(),
            name: "Reel".into(),
            publisher: "Pinecone Studio".into(),
            version: String::new(),
            source: AppSource::Classic,
            all_users: true,
        };
        let (own, data) = (r"C:\Program Files\Pinecone\Reel", r"C:\ProgramData\Reel");
        let up = r"C:\Program Files\Pinecone";
        let mut left = Left {
            record: AppRecord::new(app, RecordOrigin::BeforeUninstall, String::new()),
            report: report(&[own, data]),
            freed: (0, 0),
            beside: vec![],
        };
        assert_eq!(can_still_move(&left), 2);
        let all = left.report.findings.iter().map(Picked::from).collect();
        assert_eq!(desk().remove(None, all, &Quiet).records.len(), 1);
        with(|s| s.entries = desk().list());
        assert_eq!(can_still_move(&left), 0, "all of it was moved");

        // The new look finds the emptied parent, and keeps what can come back.
        merge(&mut left.report, report(&[up]));
        let ids: Vec<&str> = left.report.findings.iter().map(|f| f.id.as_str()).collect();
        assert_eq!(ids, ["u-0001", "u-0002", "u-0003"]);
        assert_eq!(can_still_move(&left), 1);
        with(|s| s.entries.clear());
        assert_eq!(can_still_move(&left), 3, "restored");

        // Deleted for good: not found and not in Quarantine.
        merge(&mut left.report, report(&[]));
        assert_eq!(can_still_move(&left), 0);
    }
}
