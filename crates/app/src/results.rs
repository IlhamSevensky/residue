//! The Results screen: a report as cards per app, in sections per label.

use residue_core::{EvidenceClass, EvidenceKind, Report, Target};
use residue_scan::summary::{format_size, initials, kind_label, summarize};
use slint::{Color, ModelRc, SharedString, VecModel};

use crate::{AppCard, Column, Item, MainWindow, Section};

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

pub fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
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
            kind: kind_label(f).into(),
            path: f.target.display().into(),
            reason: reason.into(),
            size: f.size_bytes.map(format_size).unwrap_or_default().into(),
            level: lvl,
            id: i as i32,
            folder: matches!(f.target, Target::Folder { .. }),
            blocked: match (&f.protected, &blocked[i]) {
                (None, Some(why)) => why.into(),
                _ => SharedString::new(),
            },
        }
    };
    let mut behind: Vec<Vec<usize>> = Vec::new();
    // One card per app and label, so a card's label and size only speak for
    // its own items: an app's safe entry and its likely-leftover folder sit
    // in their own sections.
    const LABEL: [&str; 3] = ["Safe to remove", "Likely leftovers", "Possible leftovers"];
    let mut sized: Vec<(i32, u64, AppCard)> = Vec::new();
    for g in &s.groups {
        let levels: Vec<i32> = {
            let mut v: Vec<i32> = g
                .items
                .iter()
                .map(|&i| level(report.findings[i].class))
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
                .filter(|&i| level(report.findings[i].class) == lvl)
                .collect();
            let items: Vec<Item> = mine
                .iter()
                .map(|&i| {
                    let f = &report.findings[i];
                    let why: Vec<&str> = f.evidence.iter().map(|e| e.detail.as_str()).collect();
                    item(i, lvl, format!("{}. {}", why.join(". "), f.verdict))
                })
                .collect();
            let mut kinds: Vec<&str> = Vec::new();
            for &i in &mine {
                let k = kind_label(&report.findings[i]);
                if !kinds.contains(&k) {
                    kinds.push(k);
                }
            }
            let mut sub = format!(
                "{} · {}",
                plural(mine.len(), "item", "items"),
                kinds.join(", ")
            );
            let others: Vec<&str> = levels
                .iter()
                .filter(|&&l| l != lvl)
                .map(|&l| LABEL[l as usize])
                .collect();
            if !others.is_empty() {
                sub.push_str(&format!(" · Also in {}", others.join(", ")));
            }
            let recent = mine.iter().any(|&i| {
                report.findings[i]
                    .evidence
                    .iter()
                    .any(|e| e.kind == EvidenceKind::RecentlyChanged)
            });
            if recent {
                sub.push_str(" · Recently changed");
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
                        format_size(bytes).into()
                    } else {
                        SharedString::from("0 bytes")
                    },
                    level: lvl,
                    items: ModelRc::new(VecModel::from(items)),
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
                item(i, 3, format!("Protected: {why}."))
            })
            .collect();
        behind.push(Vec::new());
        cards.push(AppCard {
            id: behind.len() as i32 - 1,
            app: "Protected items".into(),
            ini: "PR".into(),
            tint: Color::from_rgb_u8(0x52, 0x52, 0x5b),
            sub: "Used by Windows or shared components".into(),
            size: plural(items.len(), "item", "items").into(),
            level: 3,
            items: ModelRc::new(VecModel::from(items)),
            small: false,
        });
    }
    let count = |c: EvidenceClass| {
        report
            .findings
            .iter()
            .filter(|f| f.class == c && f.protected.is_none())
            .count()
    };
    app.set_counts(
        format!(
            "{} safe to remove · {} likely · {} possible · {} protected",
            count(EvidenceClass::Proof),
            count(EvidenceClass::Strong),
            count(EvidenceClass::Weak),
            s.protected.len()
        )
        .into(),
    );
    app.set_total_mb(s.total_bytes as f32 / 1_048_576.0);
    app.set_small_total(match s.total_bytes {
        0 => "0 bytes".into(),
        b if b < 1 << 20 => format_size(b).into(),
        _ => Default::default(),
    });
    app.set_app_count(s.groups.len() as i32);
    app.set_sections(ModelRc::new(VecModel::from(sections(cards))));
    behind
}

/// Deals cards into `n` columns, left to right, so reading across a row keeps
/// the biggest first.
fn columns(cards: &[AppCard], n: usize) -> ModelRc<Column> {
    let cols: Vec<Column> = (0..n)
        .map(|k| Column {
            cards: ModelRc::new(VecModel::from(
                cards.iter().skip(k).step_by(n).cloned().collect::<Vec<_>>(),
            )),
        })
        .collect();
    ModelRc::new(VecModel::from(cols))
}

/// Splits the app cards by label, in the order Safe to remove, Likely
/// leftovers, Possible leftovers, Protected. Possible leftovers under 1 MB get
/// a folded section of their own; Possible leftovers and Protected start
/// folded.
fn sections(cards: Vec<AppCard>) -> Vec<Section> {
    let model = |v: Vec<AppCard>| ModelRc::new(VecModel::from(v));
    let of = |lvl: i32, small: Option<bool>| -> Vec<AppCard> {
        cards
            .iter()
            .filter(|c| c.level == lvl && small.is_none_or(|s| c.small == s))
            .cloned()
            .collect()
    };
    let parts: [(&str, &str, i32, bool, Vec<AppCard>); 5] = [
        (
            "Safe to remove",
            "The app or file these point to no longer exists.",
            0,
            false,
            of(0, None),
        ),
        (
            "Likely leftovers",
            "Strong signs these belong to a removed app. Review before removing.",
            1,
            false,
            of(1, None),
        ),
        (
            "Possible leftovers",
            "No matching installed app was found. These may contain saved games or settings.",
            2,
            true,
            of(2, Some(false)),
        ),
        (
            "Other possible leftovers",
            "Under 1 MB each, or registry settings only.",
            2,
            true,
            of(2, Some(true)),
        ),
        (
            "Protected",
            "Used by Windows or shared components. Residue won't remove these.",
            3,
            true,
            of(3, None),
        ),
    ];
    parts
        .into_iter()
        .filter(|(.., mine)| !mine.is_empty())
        .map(|(title, note, lvl, folded, mine)| {
            // Protected is one card; its count is in items, not apps.
            let count = if lvl == 3 {
                mine[0].size.to_string()
            } else {
                plural(mine.len(), "app", "apps")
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
                cards: model(mine),
            }
        })
        .collect()
}
