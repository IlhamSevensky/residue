//! The pane with the details of one finding.

use residue_core::{EvidenceClass, EvidenceKind, Finding, FolderFacts, Target};
use residue_scan::summary::{format_size, initials};
use slint::SharedString;

use super::selection::show_selection;
use super::with;
use crate::results::{plural, tint};
use crate::ui::{lines, list};
use crate::{Details, InsideRow, MainWindow};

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
        yes: lines(yes),
        no: lines(no),
        personal: match personal {
            _ if f.is_cache() => "none expected. A cache holds copies.".into(),
            0 => "None found".into(),
            n => plural(n, "file", "files").into(),
        },
        blocked: blocked.cloned().unwrap_or_default().into(),
        folder: matches!(f.target, Target::Folder { .. }),
        cache: f.is_cache(),
        inside: list(inside_rows(f)),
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
