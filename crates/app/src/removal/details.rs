//! The pane with the details of one finding.

use residue_core::{EvidenceClass, EvidenceKind, Finding, FolderFacts, Target};
use residue_scan::summary::initials;
use residue_text::{bytes as size_of, show, tr, trn};
use slint::SharedString;

use super::selection::show_selection;
use super::with;
use crate::results::tint;
use crate::ui::{lines, list, place};
use crate::{Details, InsideRow, MainWindow};

fn count_files(c: Option<&FolderFacts>) -> String {
    match c {
        Some(c) if c.complete || c.files == 1 => trn!(c.files, "{n} file", "{n} files"),
        Some(c) => trn!(c.files, "More than {n} file", "More than {n} files"),
        None => String::new(),
    }
}

/// Files that are the person's own work, most likely.
pub fn personal_files(n: usize) -> String {
    trn!(
        n,
        "{n} document, photo, video or saved game that may be yours",
        "{n} documents, photos, videos or saved games that may be yours"
    )
}

/// Both sides of a finding: why it looks like a leftover, and why not.
fn details_of(id: usize, f: &Finding, blocked: Option<&String>, only_cache: bool) -> Details {
    let mut yes = Vec::new();
    let mut no = Vec::new();
    for e in &f.evidence {
        match e.kind {
            EvidenceKind::RecentlyChanged | EvidenceKind::SimilarName => no.push(show(&e.detail)),
            _ => yes.push(show(&e.detail)),
        }
    }
    let personal = f.contents.as_ref().map_or(0, |c| c.personal) as usize;
    if f.is_cache() {
        no.push(tr!(
            "Getting it all again takes time, and an internet connection for downloads"
        ));
    } else if personal > 0 {
        no.push(personal_files(personal));
    }
    let whole = f.contents.as_ref().map_or(0, |c| c.bytes);
    let cache = f.contents.as_ref().map_or(0, |c| c.inside.cache);
    if f.verdict.contains("saved games") {
        no.push(tr!("It may contain saved games or settings"));
    }
    Details {
        id: id as i32,
        app: f.app_guess.clone().into(),
        ini: initials(&f.app_guess).into(),
        tint: tint(&f.app_guess),
        path: place(&f.target).into(),
        level: match f.class {
            _ if f.is_cache() => 5,
            EvidenceClass::Proof => 0,
            EvidenceClass::Strong => 1,
            EvidenceClass::Weak => 2,
        },
        size: f
            .contents
            .as_ref()
            .map(|c| size_of(c.bytes))
            .unwrap_or_default()
            .into(),
        files: count_files(f.contents.as_ref()).into(),
        about: show(&f.verdict).into(),
        yes: lines(yes),
        no: lines(no),
        personal: match personal {
            _ if f.is_cache() => tr!("none expected. A cache holds copies.").into(),
            0 => tr!("None found").into(),
            n => trn!(n, "{n} file", "{n} files").into(),
        },
        blocked: blocked.map(|why| show(why)).unwrap_or_default().into(),
        folder: matches!(f.target, Target::Folder { .. }),
        cache: f.is_cache(),
        inside: list(inside_rows(f)),
        all_note: tr!("{0}, the whole folder", size_of(whole)).into(),
        cache_note: if cache > 0 && cache < whole && blocked.is_none() {
            tr!("{0}. Everything else stays.", size_of(cache)).into()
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
    let other = c.bytes.saturating_sub(i.cache + i.settings + i.personal);
    [
        (
            i.cache,
            tr!("Cache"),
            tr!("Copies the app could load again"),
        ),
        (
            i.settings,
            tr!("Settings and sign-in"),
            tr!("Your options and accounts in the app"),
        ),
        (
            i.personal,
            tr!("Personal files"),
            personal_files(c.personal as usize),
        ),
        (
            other,
            tr!("Other data"),
            tr!("Residue doesn't know what these files are"),
        ),
    ]
    .into_iter()
    .enumerate()
    .filter(|(_, (bytes, _, _))| *bytes > 0)
    .map(|(kind, (bytes, name, note))| InsideRow {
        kind: kind as i32,
        name: name.into(),
        note: note.into(),
        size: size_of(bytes).into(),
        share: bytes as f32 / c.bytes.max(1) as f32,
    })
    .collect()
}

pub(super) fn view(app: &MainWindow, i: usize) {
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

pub(super) fn viewed() -> Option<Finding> {
    with(|s| s.details.and_then(|i| s.shown.get(i).cloned()))
}

/// Everything, or only the cache, of the folder whose details are open.
pub(super) fn choose_only_cache(app: &MainWindow, on: bool) {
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
