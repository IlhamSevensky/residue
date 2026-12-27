//! The Results screen: a report as cards per app, in sections per label.

use residue_core::app::RecordState;
use residue_core::{EvidenceClass, EvidenceKind, Finding, Report, Target};
use residue_scan::summary::{initials, kind_label, summarize};
use residue_text::{bytes as size_of, show, tr, trn};
use slint::{Color, ModelRc, SharedString};

use crate::fold;
use crate::removal::Left;
use crate::ui::{list, place};
use crate::{AppCard, Column, Item, MainWindow, Section};

/// The level of a developer cache's card.
const CACHES: i32 = 5;

fn level(c: EvidenceClass) -> i32 {
    match c {
        EvidenceClass::Proof => 0,
        EvidenceClass::Strong => 1,
        EvidenceClass::Weak => 2,
    }
}

/// A steady colour per app name for the card's badge.
pub fn tint(app: &str) -> Color {
    const TINTS: [(u8, u8, u8); 8] = [
        (0x3b, 0x6f, 0xe0),
        (0x0b, 0x7a, 0x70),
        (0xc2, 0x41, 0x0c),
        (0x7c, 0x3a, 0xed),
        (0xbe, 0x18, 0x5d),
        (0x04, 0x78, 0x57),
        (0xb4, 0x53, 0x09),
        (0x47, 0x55, 0x69),
    ];
    let h = app
        .bytes()
        .fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
    let (r, g, b) = TINTS[(h % TINTS.len() as u32) as usize];
    Color::from_rgb_u8(r, g, b)
}

/// One card per developer cache, biggest first.
fn cache_cards(
    report: &Report,
    caches: &[usize],
    item: &dyn Fn(usize, i32, String) -> Item,
    behind: &mut Vec<Vec<usize>>,
) -> Vec<AppCard> {
    let card = |&i: &usize| {
        let f = &report.findings[i];
        behind.push(vec![i]);
        AppCard {
            id: behind.len() as i32 - 1,
            app: f.app_guess.clone().into(),
            ini: initials(&f.app_guess).into(),
            tint: tint(&f.app_guess),
            sub: place(&f.target).into(),
            size: f.size_bytes.map(size_of).unwrap_or_default().into(),
            level: CACHES,
            items: list([item(i, CACHES, show(&f.verdict))]),
            small: false,
        }
    };
    caches.iter().map(card).collect()
}

/// Why an item is listed and what it is, as one text.
fn reasons(f: &Finding) -> String {
    let why = f.evidence.iter().map(|e| format!("{}. ", show(&e.detail)));
    why.chain([show(&f.verdict)]).collect()
}

/// Turns a report into the Results screen's cards. `blocked` says why a finding
/// can only be viewed. Returns the findings behind each card, by card number.
pub fn show_report(
    app: &MainWindow,
    report: &Report,
    blocked: &[Option<String>],
) -> Vec<Vec<usize>> {
    let s = summarize(report);
    let item = |i: usize, lvl: i32, reason: String| {
        let f = &report.findings[i];
        Item {
            kind: show(kind_label(f)).into(),
            path: place(&f.target).into(),
            reason: reason.into(),
            size: f.size_bytes.map(size_of).unwrap_or_default().into(),
            level: lvl,
            id: i as i32,
            folder: matches!(f.target, Target::Folder { .. }),
            blocked: match (&f.protected, &blocked[i]) {
                (None, Some(why)) => show(why).into(),
                _ => SharedString::new(),
            },
        }
    };
    let mut behind: Vec<Vec<usize>> = Vec::new();
    // One card per app and label, so a card's label and size only speak for
    // its own items: an app's safe entry and its likely-leftover folder sit
    // in their own sections.
    let labels = [
        tr!("Safe to remove"),
        tr!("Likely leftovers"),
        tr!("Possible leftovers"),
        tr!("Protected"),
        tr!("View only"),
    ];
    let level = |f: &Finding| match f.only_viewed() {
        true => 4,
        false => level(f.class),
    };
    let mut sized: Vec<(i32, u64, AppCard)> = Vec::new();
    for g in &s.groups {
        let levels: Vec<i32> = {
            let mut v: Vec<i32> = g
                .items
                .iter()
                .map(|&i| level(&report.findings[i]))
                .collect();
            v.sort();
            v.dedup();
            v
        };
        for &lvl in &levels {
            let mine: Vec<usize> = g
                .items
                .iter()
                .copied()
                .filter(|&i| level(&report.findings[i]) == lvl)
                .collect();
            let items: Vec<Item> = mine
                .iter()
                .map(|&i| {
                    let f = &report.findings[i];
                    item(i, lvl, reasons(f))
                })
                .collect();
            let mut kinds: Vec<String> = Vec::new();
            for &i in &mine {
                let k = show(kind_label(&report.findings[i]));
                if !kinds.contains(&k) {
                    kinds.push(k);
                }
            }
            let mut sub = format!(
                "{} · {}",
                trn!(mine.len(), "{n} item", "{n} items"),
                kinds.join(", ")
            );
            let others: Vec<&str> = levels
                .iter()
                .filter(|&&l| l != lvl)
                .map(|&l| labels[l as usize].as_str())
                .collect();
            if !others.is_empty() {
                sub = format!("{sub} · {}", tr!("Also in {0}", others.join(", ")));
            }
            let recent = mine.iter().any(|&i| {
                report.findings[i]
                    .evidence
                    .iter()
                    .any(|e| e.kind == EvidenceKind::RecentlyChanged)
            });
            if recent {
                sub = format!("{sub} · {}", tr!("Recently changed"));
            }
            let bytes: u64 = mine
                .iter()
                .filter_map(|&i| report.findings[i].size_bytes)
                .sum();
            behind.push(mine);
            sized.push((
                lvl,
                bytes,
                AppCard {
                    id: behind.len() as i32 - 1,
                    app: g.app.clone().into(),
                    ini: initials(&g.app).into(),
                    tint: tint(&g.app),
                    sub: sub.into(),
                    size: if bytes > 0 {
                        size_of(bytes).into()
                    } else {
                        tr!("0 bytes").into()
                    },
                    level: lvl,
                    items: list(items),
                    small: bytes < 1_048_576,
                },
            ));
        }
    }
    // Within a label, the biggest first.
    sized.sort_by_key(|(lvl, bytes, _)| (*lvl, std::cmp::Reverse(*bytes)));
    let mut cards: Vec<AppCard> = sized.into_iter().map(|(_, _, c)| c).collect();
    if !s.protected.is_empty() {
        let items: Vec<Item> = s
            .protected
            .iter()
            .map(|&i| {
                let why = report.findings[i].protected.clone().unwrap_or_default();
                item(i, 3, show(&format!("Protected: {why}.")))
            })
            .collect();
        behind.push(Vec::new());
        cards.push(AppCard {
            id: behind.len() as i32 - 1,
            app: tr!("Protected items").into(),
            ini: "PR".into(),
            tint: Color::from_rgb_u8(0x52, 0x52, 0x5b),
            sub: tr!("Used by Windows or shared components").into(),
            size: trn!(items.len(), "{n} item", "{n} items").into(),
            level: 3,
            items: list(items),
            small: false,
        });
    }
    cards.extend(cache_cards(report, &s.caches, &item, &mut behind));
    let count = |c: EvidenceClass| {
        report
            .findings
            .iter()
            .filter(|f| f.class == c && f.protected.is_none() && !f.only_viewed() && !f.is_cache())
            .count()
    };
    let viewed = match report.findings.iter().filter(|f| f.only_viewed()).count() {
        0 => String::new(),
        n => format!(" · {}", tr!("{0} view only", n)),
    };
    app.set_counts(
        tr!(
            "{0} safe to remove · {1} likely · {2} possible{3} · {4} protected",
            count(EvidenceClass::Proof),
            count(EvidenceClass::Strong),
            count(EvidenceClass::Weak),
            viewed,
            s.protected.len()
        )
        .into(),
    );
    app.set_total_mb(s.total_bytes as f32 / 1_048_576.0);
    app.set_small_total(match s.total_bytes {
        0 => tr!("0 bytes").into(),
        b if b < 1 << 20 => size_of(b).into(),
        _ => Default::default(),
    });
    app.set_app_count(s.groups.len() as i32);
    let cached = s
        .caches
        .iter()
        .filter_map(|&i| report.findings[i].size_bytes);
    app.set_sections(list(sections(cards, cached.sum())));
    behind
}

/// What an item of an uninstalled app is called.
fn item_name(f: &Finding) -> String {
    if f.evidence
        .iter()
        .any(|e| e.kind == EvidenceKind::EmptyFolder)
    {
        return tr!("Empty folder");
    }
    let install = f
        .evidence
        .iter()
        .any(|e| e.kind == EvidenceKind::InstallFolder);
    match &f.target {
        Target::Folder { .. } if install => tr!("Install folder"),
        Target::Folder { .. } => tr!("App data folder"),
        _ => show(kind_label(f)),
    }
}

/// Turns what one app left into cards, one per item. Returns the finding behind
/// each card, like [`show_report`].
pub fn show_left_items(
    app: &MainWindow,
    left: &Left,
    report: &Report,
    blocked: &[Option<String>],
) -> Vec<Vec<usize>> {
    let name = &left.record.app.name;
    let forced = matches!(
        left.record.state,
        RecordState::Gone {
            without_uninstaller: true
        }
    );
    let mut cards = Vec::new();
    let mut behind = Vec::new();
    let alike = |a: &Finding, b: &Finding| {
        let stays = |f: &Finding| (f.protected.clone(), f.view_only.clone());
        a.class == b.class && stays(a) == stays(b)
    };
    for line in fold::lines(&report.findings, |f| &f.target, alike) {
        let i = line[0];
        let f = &report.findings[i];
        let folded = fold::words(line.iter().map(|&i| &report.findings[i].target));
        let lvl = match &f.protected {
            Some(_) => 3,
            None if f.view_only.is_some() => 4,
            None => level(f.class),
        };
        let (title, path) = match folded.clone() {
            Some((title, names)) => (title, names),
            None => (item_name(f), place(&f.target)),
        };
        let size: SharedString = f.size_bytes.map(size_of).unwrap_or_default().into();
        cards.push(AppCard {
            id: behind.len() as i32,
            ini: match folded {
                Some(_) => SharedString::from(".*"),
                None => initials(&title).into(),
            },
            tint: tint(&title),
            app: title.into(),
            sub: match folded {
                Some(_) => fold::only(name).into(),
                None => path.clone().into(),
            },
            size: size.clone(),
            level: lvl,
            items: list([Item {
                kind: show(kind_label(f)).into(),
                path: path.into(),
                reason: match &f.protected {
                    Some(why) => format!("{}.", show(why)),
                    None if folded.is_some() => fold::why(),
                    None => reasons(f),
                }
                .into(),
                size,
                level: lvl,
                id: i as i32,
                folder: matches!(f.target, Target::Folder { .. }),
                blocked: match (&f.protected, &blocked[i]) {
                    (None, Some(why)) => show(why).into(),
                    _ => SharedString::new(),
                },
            }]),
            small: false,
        });
        behind.push(if f.protected.is_some() || f.view_only.is_some() {
            Vec::new()
        } else {
            line
        });
    }
    let of =
        |lvl: i32| -> Vec<AppCard> { cards.iter().filter(|c| c.level == lvl).cloned().collect() };
    let parts = [
        (
            tr!("Safe to remove"),
            if forced {
                tr!("Named by the app's own entry.")
            } else {
                tr!("Dead entries, the app's own folder and empty folders.")
            },
            0,
        ),
        (
            tr!("Likely leftovers"),
            tr!("These hold the app's settings and data. Keep them if you plan to reinstall it."),
            1,
        ),
        (
            tr!("Possible leftovers"),
            tr!("These may contain your own files."),
            2,
        ),
        (
            tr!("View only"),
            tr!("Residue can't remove these. Each one says why."),
            4,
        ),
        (tr!("Protected"), tr!("These stay. Each one says why."), 3),
    ];
    let sections: Vec<Section> = parts
        .into_iter()
        .map(|(title, note, lvl)| (title, note, lvl, of(lvl)))
        .filter(|(.., mine)| !mine.is_empty())
        .map(|(title, note, lvl, mine)| Section {
            title: title.into(),
            note: note.into(),
            count: trn!(mine.len(), "{n} item", "{n} items").into(),
            level: lvl,
            folded: false,
            cols2: columns(&mine, 2),
            cols3: columns(&mine, 3),
            cols4: columns(&mine, 4),
            cards: list(mine),
        })
        .collect();
    let bytes: u64 = report
        .findings
        .iter()
        .filter(|f| f.protected.is_none())
        .filter_map(|f| f.size_bytes)
        .sum();
    app.set_app_eyebrow(
        if forced {
            tr!("Remove {0} without its uninstaller", name)
        } else {
            tr!("{0} was uninstalled", name)
        }
        .into(),
    );
    let (then, now) = left.freed;
    let removed = then.saturating_sub(now);
    app.set_freed_note(if forced || removed == 0 {
        SharedString::new()
    } else {
        tr!(
            "The uninstaller removed {0}. {1} stayed behind.",
            size_of(removed),
            size_of(now)
        )
        .into()
    });
    app.set_total_suffix(match forced {
        true => SharedString::new(),
        false => format!(" {}", tr!("left")).into(),
    });
    app.set_freed_share(removed as f32 / then.max(1) as f32);
    let open = behind.iter().filter(|line| !line.is_empty()).count();
    app.set_counts(
        match open {
            0 => tr!("Nothing else can be removed here."),
            n => tr!(
                "{0} can be moved to Quarantine.",
                trn!(n, "{n} item", "{n} items")
            ),
        }
        .into(),
    );
    app.set_total_mb(bytes as f32 / 1_048_576.0);
    app.set_small_total(match bytes {
        0 => trn!(open, "{n} item", "{n} items").into(),
        b if b < 1 << 20 => size_of(b).into(),
        _ => Default::default(),
    });
    app.set_app_count(1);
    app.set_sections(list(sections));
    behind
}

/// Deals cards into `n` columns, left to right, so reading across a row keeps
/// the biggest first.
fn columns(cards: &[AppCard], n: usize) -> ModelRc<Column> {
    let cols: Vec<Column> = (0..n)
        .map(|k| Column {
            cards: list(cards.iter().skip(k).step_by(n).cloned()),
        })
        .collect();
    list(cols)
}

/// Splits the app cards by label, in the order Safe to remove, Likely
/// leftovers, Possible leftovers, View only, Protected, Developer caches. Possible leftovers under 1 MB get
/// a folded section of their own; Possible leftovers, Protected and Developer caches
/// start folded. `cached` is what those caches take together.
fn sections(cards: Vec<AppCard>, cached: u64) -> Vec<Section> {
    let of = |lvl: i32, small: Option<bool>| -> Vec<AppCard> {
        cards
            .iter()
            .filter(|c| c.level == lvl && small.is_none_or(|s| c.small == s))
            .cloned()
            .collect()
    };
    let parts = [
        (
            tr!("Safe to remove"),
            tr!("The app or file these point to no longer exists."),
            0,
            false,
            of(0, None),
        ),
        (
            tr!("Likely leftovers"),
            tr!("Strong signs these belong to a removed app. Review before removing."),
            1,
            false,
            of(1, None),
        ),
        (
            tr!("Possible leftovers"),
            tr!("No matching installed app was found. These may contain saved games or settings."),
            2,
            true,
            of(2, Some(false)),
        ),
        (
            tr!("Other possible leftovers"),
            tr!("Under 1 MB each, or registry settings only."),
            2,
            true,
            of(2, Some(true)),
        ),
        (
            tr!("View only"),
            tr!("Residue can't remove these. Each one says why."),
            4,
            false,
            of(4, None),
        ),
        (
            tr!("Protected"),
            tr!("Used by Windows or shared components. Residue won't remove these."),
            3,
            true,
            of(3, None),
        ),
        (
            tr!("Developer caches"),
            tr!("Not leftovers. Tools you may still use keep copies here and download or build them again when needed, so the next build or install takes longer."),
            CACHES,
            true,
            of(CACHES, None),
        ),
    ];
    parts
        .into_iter()
        .filter(|(.., mine)| !mine.is_empty())
        .map(|(title, note, lvl, folded, mine)| {
            // Protected is one card; its count is in items, not apps.
            let count = if lvl == 3 {
                mine[0].size.to_string()
            } else if lvl == CACHES {
                let n = trn!(mine.len(), "{n} cache", "{n} caches");
                format!("{n} · {}", size_of(cached))
            } else {
                trn!(mine.len(), "{n} app", "{n} apps")
            };
            Section {
                title: title.into(),
                note: note.into(),
                count: count.into(),
                level: lvl,
                folded,
                cols2: columns(&mine, 2),
                cols3: columns(&mine, 3),
                cols4: columns(&mine, 4),
                cards: list(mine),
            }
        })
        .collect()
}
