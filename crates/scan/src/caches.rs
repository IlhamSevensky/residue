//! Caches of developer tools: shown apart from the leftovers, never selected.

use residue_core::caches::CACHES;
use residue_core::paths::{file_name, is_within, parent};
use residue_core::*;

use crate::Scan;

/// A cache smaller than this isn't worth a line.
const WORTH: u64 = 1024 * 1024;

pub(crate) fn detect(s: &mut Scan) {
    let mut items = 0;
    for c in CACHES {
        let Some(base) = s.view.env(c.base.variable()).filter(|b| !b.is_empty()) else {
            continue;
        };
        let path = c.full_path(&base);
        // Listed as a leftover already, itself or the folder it is in.
        let listed =
            |f: &Finding| matches!(&f.target, Target::Folder { path: p } if is_within(&path, p));
        if s.findings.iter().any(listed) || !is_plain_folder(s, &path, &base) {
            continue;
        }
        let facts = s.facts(&path);
        if facts
            .as_ref()
            .is_some_and(|f| f.complete && f.bytes < WORTH)
        {
            continue;
        }
        items += 1;
        let mut f = Finding::new(
            Target::Folder { path },
            c.tool.to_string(),
            EvidenceClass::Weak,
            0,
            vec![Evidence {
                kind: EvidenceKind::CacheOfTool,
                detail: format!("{} keeps copies here and can make them again", c.tool),
            }],
            c.again.to_string(),
        );
        f.group = Some(Group::DeveloperCache);
        f.size_bytes = facts.as_ref().filter(|c| c.complete).map(|c| c.bytes);
        f.contents = facts;
        s.add_with(f, None);
    }
    s.coverage.push(Coverage {
        source: "developer_caches".into(),
        status: CoverageStatus::Read,
        items,
        reason: None,
    });
}

/// Whether the folder is there, and neither it nor a folder between it and `base`
/// is a link.
fn is_plain_folder(s: &Scan, path: &str, base: &str) -> bool {
    let mut at = path.to_string();
    while at.len() > base.trim_end_matches('\\').len() {
        let Some(up) = parent(&at) else { return false };
        let name = file_name(&at);
        let there = s.view.list_dirs(&up).is_ok_and(|dirs| {
            dirs.iter()
                .any(|d| !d.is_link && d.name.eq_ignore_ascii_case(name))
        });
        if !there {
            return false;
        }
        at = up;
    }
    true
}
