//! Groups a report's findings by app for the Results screen, and words for
//! sizes and item kinds. Pure Rust, so it is tested on any OS.

use residue_core::protect::{
    class_part, is_event_sound, is_firewall_rule, trace, ClassPart, Trace,
};
use residue_core::{EvidenceClass, Finding, Report, Target};

/// One card on the Results screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppGroup {
    pub app: String,
    /// The strongest class among the group's items.
    pub class: EvidenceClass,
    /// Bytes of the folders that could be measured.
    pub size_bytes: u64,
    /// Indexes into `report.findings`, strongest first.
    pub items: Vec<usize>,
}

/// Everything the Results screen shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Summary {
    pub groups: Vec<AppGroup>,
    /// Findings a protected rule applies to: listed apart, never selectable.
    pub protected: Vec<usize>,
    /// Developer caches, biggest first. Not leftovers, so in none of the numbers.
    pub caches: Vec<usize>,
    /// Bytes of all unprotected folders that could be measured.
    pub total_bytes: u64,
}

fn group_key(app: &str) -> String {
    app.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Dotted heads that name a vendor or a namespace rather than one app.
const SHARED_HEADS: [&str; 8] = [
    "com",
    "org",
    "net",
    "io",
    "app",
    "microsoft",
    "windows",
    "google",
];

/// The app a dotted name belongs to, such as `OneDrive` for
/// `OneDrive.Sync.Service`. Only joined when that app has its own group, so
/// `Vendor.A` and `Vendor.B` stay apart.
fn dotted_parent(app: &str) -> Option<String> {
    let (head, _) = app.split_once('.')?;
    let key = group_key(head);
    (key.len() >= 3 && !SHARED_HEADS.contains(&key.as_str())).then_some(key)
}

/// Whether the first words of a name are `key`: `Quill Sync` and `QuillSync` begin with
/// `quill`, and `Quillon` doesn't.
fn begins_with_word(app: &str, key: &str) -> bool {
    let next = |c: &char| !c.is_alphanumeric() || c.is_uppercase();
    let ends = app.char_indices().filter(|(_, c)| next(c));
    ends.map(|(i, _)| i).any(|i| group_key(&app[..i]) == key)
}

pub fn summarize(report: &Report) -> Summary {
    let mut groups: Vec<(String, AppGroup)> = Vec::new();
    let mut place: std::collections::HashMap<String, usize> = Default::default();
    let mut protected = Vec::new();
    let mut caches = Vec::new();
    let mut total = 0u64;
    for (i, f) in report.findings.iter().enumerate() {
        if f.is_cache() {
            caches.push(i);
            continue;
        }
        if f.protected.is_some() {
            protected.push(i);
            continue;
        }
        let size = f.size_bytes.unwrap_or(0);
        total += size;
        let key = group_key(&f.app_guess);
        match place.get(&key).map(|i| &mut groups[*i]) {
            Some((_, g)) => {
                g.items.push(i);
                g.size_bytes += size;
                g.class = g.class.min(f.class);
            }
            None => {
                place.insert(key.clone(), groups.len());
                groups.push((
                    key,
                    AppGroup {
                        app: f.app_guess.clone(),
                        class: f.class,
                        size_bytes: size,
                        items: vec![i],
                    },
                ))
            }
        }
    }
    // Fold `OneDrive.Sync.Service` into `OneDrive`, and `Quill Sync` or
    // `Harbor Lane Launcher` into `Quill` or `Harbor Lane`, when both are there.
    // Each one is held against all others, so not when a program made thousands of them.
    let mut i = if groups.len() > 3000 { groups.len() } else { 0 };
    while i < groups.len() {
        let me = groups[i].0.clone();
        let target = dotted_parent(&groups[i].1.app)
            .and_then(|k| groups.iter().position(|(gk, _)| *gk == k))
            .or_else(|| {
                groups
                    .iter()
                    .enumerate()
                    .filter(|(_, (gk, _))| {
                        gk.len() >= 4
                            && *gk != me
                            && me.starts_with(gk.as_str())
                            && begins_with_word(&groups[i].1.app, gk)
                            && !SHARED_HEADS.contains(&gk.as_str())
                    })
                    .max_by_key(|(_, (gk, _))| gk.len())
                    .map(|(j, _)| j)
            });
        match target {
            Some(t) if t != i => {
                let (_, g) = groups.remove(i);
                let t = if t > i { t - 1 } else { t };
                let into = &mut groups[t].1;
                into.items.extend(g.items);
                into.size_bytes += g.size_bytes;
                into.class = into.class.min(g.class);
            }
            _ => i += 1,
        }
    }
    let mut groups: Vec<AppGroup> = groups.into_iter().map(|(_, g)| g).collect();
    for g in &mut groups {
        g.items.sort_by_key(|&i| {
            (
                report.findings[i].class,
                std::cmp::Reverse(report.findings[i].score),
            )
        });
    }
    groups.sort_by(|a, b| {
        a.class
            .cmp(&b.class)
            .then(b.size_bytes.cmp(&a.size_bytes))
            .then(a.app.to_lowercase().cmp(&b.app.to_lowercase()))
    });
    caches.sort_by_key(|&i| std::cmp::Reverse(report.findings[i].size_bytes));
    Summary {
        groups,
        protected,
        caches,
        total_bytes: total,
    }
}

/// "412 MB", "1.1 GB", "18 KB", "0 B".
pub fn format_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if b >= KB * KB * KB {
        format!("{:.1} GB", b / (KB * KB * KB))
    } else if b >= KB * KB {
        format!("{:.0} MB", b / (KB * KB))
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

/// Short name for what a finding is, for the item's tag.
pub fn kind_label(f: &Finding) -> &'static str {
    match trace(&f.target) {
        Some(Trace::Compatibility) => return "Compatibility settings",
        Some(Trace::ShownName) => return "Program name",
        Some(Trace::EventSource) => return "Event log source",
        Some(Trace::Extension) => return "File extension",
        Some(Trace::DefaultApp) => return "Default apps entry",
        Some(Trace::CrashReports | Trace::NetworkTrace) => return "Windows settings",
        Some(Trace::SettingsForAll) | None => {}
    }
    match &f.target {
        Target::Folder { .. } if f.is_cache() => "Cache",
        Target::Folder { .. } => "Folder",
        Target::File { .. } => "File",
        Target::Shortcut { .. } => "Shortcut",
        Target::Service { .. } => "Service",
        Target::Task { .. } => "Scheduled task",
        Target::RegValue { key, .. } if key.to_lowercase().ends_with("shareddlls") => {
            "Shared DLL entry"
        }
        Target::RegValue { key, .. } if key.to_lowercase().ends_with(r"currentversion\fonts") => {
            "Font entry"
        }
        Target::RegValue {
            hive, key, name, ..
        } if is_firewall_rule(*hive, key, name) => "Firewall rule",
        Target::RegValue {
            hive, key, name, ..
        } if is_event_sound(*hive, key, name) => "Windows sound",
        Target::RegValue { .. } => "Startup entry",
        Target::RegKey { hive, key, .. } => {
            let k = key.to_lowercase();
            if k.contains(r"\uninstall\") {
                "Installed apps entry"
            } else if k.contains(r"\app paths\") {
                "App Paths entry"
            } else if class_part(*hive, key) == Some(ClassPart::Component) {
                "Component"
            } else if class_part(*hive, key) == Some(ClassPart::MenuEntry) {
                "Explorer menu entry"
            } else if k.contains(r"\classes\applications\") {
                "\"Open with\" entry"
            } else if k.contains(r"\classes\") {
                "File type"
            } else {
                "Registry settings"
            }
        }
    }
}

/// Up to two letters for the card's badge: "Bluefin Photo Editor" gives "BP".
pub fn initials(app: &str) -> String {
    let words: Vec<&str> = app
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let s: String = match words.as_slice() {
        [] => "?".into(),
        [one] => one.chars().take(2).collect(),
        [a, b, ..] => a.chars().take(1).chain(b.chars().take(1)).collect(),
    };
    s.to_uppercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use residue_core::*;

    fn f(
        app: &str,
        class: EvidenceClass,
        target: Target,
        size: Option<u64>,
        protected: bool,
    ) -> Finding {
        let mut x = Finding::new(target, app.into(), class, 50, vec![], String::new());
        x.size_bytes = size;
        x.protected = protected.then(|| "x".into());
        x.settle()
    }

    /// An app whose name only goes on with other letters is another app.
    #[test]
    fn a_name_that_goes_on_is_another_app() {
        assert!(begins_with_word("Quill Sync", "quill"));
        assert!(begins_with_word("Harbor Lane Launcher", "harborlane"));
        assert!(begins_with_word("QuillSync", "quill"));
        assert!(!begins_with_word("Quillon Studio", "quill"));
        assert!(!begins_with_word("Quill", "quill"));
    }

    #[test]
    fn groups_by_app_strongest_first() {
        let folder = |p: &str| Target::Folder { path: p.into() };
        let report = Report {
            schema_version: SCHEMA_VERSION,
            tool_version: "t".into(),
            channel: residue_core::channel::Channel::Staging,
            scanned_at: "t".into(),
            machine: MachineInfo {
                os: "t".into(),
                elevated: false,
            },
            coverage: vec![],
            findings: vec![
                f(
                    "Old Editor",
                    EvidenceClass::Weak,
                    folder(r"C:\a"),
                    Some(3 << 20),
                    false,
                ),
                f(
                    "Harbor VPN",
                    EvidenceClass::Proof,
                    Target::Service { name: "h".into() },
                    None,
                    false,
                ),
                f(
                    "harbor vpn",
                    EvidenceClass::Weak,
                    folder(r"C:\b"),
                    Some(1 << 20),
                    false,
                ),
                f(
                    "Windows thing",
                    EvidenceClass::Proof,
                    Target::Task {
                        path: r"\Microsoft\x".into(),
                    },
                    None,
                    true,
                ),
            ],
        };
        let s = summarize(&report);
        assert_eq!(s.groups.len(), 2);
        assert_eq!(s.groups[0].app, "Harbor VPN");
        assert_eq!(s.groups[0].class, EvidenceClass::Proof);
        assert_eq!(s.groups[0].items, vec![1, 2]);
        assert_eq!(s.groups[0].size_bytes, 1 << 20);
        assert_eq!(s.protected, vec![3]);
        assert_eq!(s.total_bytes, 4 << 20);
    }

    #[test]
    fn caches_are_not_leftovers() {
        let folder = |p: &str| Target::Folder { path: p.into() };
        let mut report = Report {
            schema_version: SCHEMA_VERSION,
            tool_version: "t".into(),
            channel: residue_core::channel::Channel::Staging,
            scanned_at: "t".into(),
            machine: MachineInfo {
                os: "t".into(),
                elevated: false,
            },
            coverage: vec![],
            findings: vec![],
        };
        for (app, size, cache) in [("Kiln", 5, true), ("Old", 1, false), ("Loom", 9, true)] {
            let mut x = f(app, EvidenceClass::Weak, folder(app), Some(size), false);
            x.group = cache.then_some(Group::DeveloperCache);
            report.findings.push(x);
        }
        let s = summarize(&report);
        assert_eq!(s.caches, [2, 0]);
        assert_eq!((s.groups.len(), s.total_bytes), (1, 1));
        assert_eq!(report.count(EvidenceClass::Weak), 1);
        assert_eq!(kind_label(&report.findings[0]), "Cache");
        // Never selected, whatever its class.
        let mut proof = report.findings[0].clone();
        proof.class = EvidenceClass::Proof;
        assert!(!proof.settle().would_preselect);
    }

    #[test]
    fn dotted_names_join_their_app() {
        let key = |p: &str| Target::RegKey {
            hive: Hive::CurrentUser,
            view: RegView::Native64,
            key: p.into(),
        };
        let report = Report {
            schema_version: SCHEMA_VERSION,
            tool_version: "t".into(),
            channel: residue_core::channel::Channel::Staging,
            scanned_at: "t".into(),
            machine: MachineInfo {
                os: "t".into(),
                elevated: false,
            },
            coverage: vec![],
            findings: vec![
                f(
                    "OneDrive.Sync.Service",
                    EvidenceClass::Strong,
                    key("a"),
                    None,
                    false,
                ),
                f("OneDrive", EvidenceClass::Strong, key("b"), None, false),
            ],
        };
        let s = summarize(&report);
        assert_eq!(s.groups.len(), 1);
        assert_eq!(s.groups[0].app, "OneDrive");
        assert_eq!(s.groups[0].items.len(), 2);

        // Names that only share a vendor or namespace stay apart.
        let mut apart = report.clone();
        apart.findings = vec![
            f(
                "Microsoft.Teams",
                EvidenceClass::Weak,
                key("a"),
                None,
                false,
            ),
            f(
                "Microsoft.Todos",
                EvidenceClass::Weak,
                key("b"),
                None,
                false,
            ),
            f(
                "com.vendor.notes",
                EvidenceClass::Weak,
                key("c"),
                None,
                false,
            ),
            f(
                "com.vendor.paint",
                EvidenceClass::Weak,
                key("d"),
                None,
                false,
            ),
            f(
                "Northwind.Notes",
                EvidenceClass::Weak,
                key("e"),
                None,
                false,
            ),
            f(
                "Northwind.Paint",
                EvidenceClass::Weak,
                key("f"),
                None,
                false,
            ),
        ];
        assert_eq!(summarize(&apart).groups.len(), 6);

        // A longer name that starts with another app's name joins it.
        let mut vendor = report.clone();
        vendor.findings = vec![
            f("Quill", EvidenceClass::Weak, key("a"), None, false),
            f("QuillSync", EvidenceClass::Weak, key("b"), None, false),
            f(
                "Harbor Lane Launcher",
                EvidenceClass::Weak,
                key("c"),
                None,
                false,
            ),
            f("Harbor Lane", EvidenceClass::Weak, key("d"), None, false),
            // Short names don't pull others in.
            f("QA", EvidenceClass::Weak, key("e"), None, false),
            f("QA Games", EvidenceClass::Weak, key("f"), None, false),
        ];
        let g = summarize(&vendor).groups;
        let names: Vec<&str> = g.iter().map(|x| x.app.as_str()).collect();
        assert_eq!(g.len(), 4, "{names:?}");
        assert!(
            names.contains(&"Quill") && names.contains(&"Harbor Lane"),
            "{names:?}"
        );
    }

    #[test]
    fn a_sure_leftover_that_cannot_move_is_only_viewed() {
        let task = Target::Task {
            path: r"\Harbor\Up".into(),
        };
        let mut x = f("Harbor", EvidenceClass::Proof, task, None, false);
        assert!(!x.only_viewed());
        x.view_only = Some("no".into());
        assert!(x.only_viewed());
        x.class = EvidenceClass::Weak;
        assert!(!x.only_viewed());
    }

    #[test]
    fn words() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(18 * 1024), "18 KB");
        assert_eq!(format_size(412 * 1024 * 1024), "412 MB");
        assert_eq!(format_size(1_181_116_006), "1.1 GB");
        assert_eq!(initials("Bluefin Photo Editor"), "BP");
        assert_eq!(initials("Vendor.Gone"), "VG");
        assert_eq!(initials("dbg"), "DB");
        assert_eq!(initials(""), "?");
    }
}
