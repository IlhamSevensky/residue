//! What starts the programs of an app, and which programs something starts.

use residue_core::app::*;
use residue_core::cmdline::CmdTarget;
use residue_core::paths::{expand_env, is_drive_absolute, is_within, normalize};
use residue_core::*;

use crate::Scan;

/// Entries that start a program inside `dir`, or belong to Windows Installer
/// product `msi`.
pub(super) fn starters(s: &Scan, dir: Option<&str>, msi: Option<&str>) -> Vec<(Target, Evidence)> {
    let mut found = Vec::new();
    let inside = |p: &str| dir.is_some_and(|d| is_within(p, d));
    let runs = |cmd: &str| match s.resolve(cmd) {
        CmdTarget::Path(p) if inside(&p) => Some(p),
        _ => None,
    };
    let mut add = |target: Target, program: &str| {
        found.push((
            target,
            Evidence::new(
                EvidenceKind::StartsAppProgram,
                format!("Starts {program}, which belongs to the app"),
            ),
        ));
    };
    for v in s.inv.run.iter().flat_map(|r| &r.items) {
        if let Some(p) = runs(&v.command) {
            let t = Target::RegValue {
                hive: v.hive,
                view: v.view,
                key: v.key.clone(),
                name: v.name.clone(),
            };
            add(t, &p);
        }
    }
    for v in s.inv.services.iter().flat_map(|r| &r.items) {
        if v.is_driver {
            continue;
        }
        if let Some(p) = runs(&v.image_path).or_else(|| runs(&v.service_dll)) {
            add(
                Target::Service {
                    name: v.name.clone(),
                },
                &p,
            );
        }
    }
    for v in s.inv.tasks.iter().flat_map(|r| &r.items) {
        let programs: Vec<_> = v
            .programs
            .iter()
            .map(|p| runs(&format!("\"{}\"", p.trim().trim_matches('"'))))
            .collect();
        // Every action is the app's, or the task is not only the app's.
        if v.other_actions == 0 && !programs.is_empty() && programs.iter().all(Option::is_some) {
            let p = programs[0].clone().unwrap_or_default();
            add(
                Target::Task {
                    path: v.path.clone(),
                },
                &p,
            );
        }
    }
    for v in s.inv.shortcuts.iter().flat_map(|r| &r.items) {
        let t = expand_env(&v.target, &|n| s.view.env(n));
        let product = v.msi_product.as_deref().map(str::to_uppercase);
        let t = match v.given.iter().find(|p| inside(p)) {
            Some(p) if !inside(&t) => p.clone(),
            _ => t,
        };
        if inside(&t) || (product.is_some() && product.as_deref() == msi) {
            let what = if t.is_empty() { "a program" } else { &t };
            add(
                Target::Shortcut {
                    path: v.path.clone(),
                },
                what,
            );
        }
    }
    for v in s.inv.app_paths.iter().flat_map(|r| &r.items) {
        let p = expand_env(v.path.trim().trim_matches('"'), &|n| s.view.env(n));
        if inside(&p) {
            let t = Target::RegKey {
                hive: v.hive,
                view: v.view,
                key: v.key.clone(),
            };
            add(t, &p);
        }
    }
    let all_run = |commands: &[String]| {
        let own: Vec<_> = commands.iter().map(|c| runs(c)).collect();
        (!own.is_empty() && own.iter().all(Option::is_some))
            .then(|| own[0].clone().unwrap_or_default())
    };
    for v in s.inv.open_with.iter().flat_map(|r| &r.items) {
        if let Some(p) = all_run(&v.commands) {
            let t = Target::RegKey {
                hive: v.hive,
                view: v.view,
                key: v.key.clone(),
            };
            add(t, &p);
        }
    }
    for v in s.inv.file_types.iter().flat_map(|r| &r.items) {
        if let Some(p) = all_run(&v.commands) {
            let t = Target::RegKey {
                hive: Hive::CurrentUser,
                view: RegView::Native64,
                key: v.key.clone(),
            };
            add(t, &p);
        }
    }
    for v in s.classes().iter().flat_map(|r| &r.items) {
        if let Some(p) = all_run(&v.commands) {
            let t = Target::RegKey {
                hive: v.hive,
                view: v.view,
                key: v.key.clone(),
            };
            add(t, &p);
        }
    }
    found
}

/// What something on a record starts or points to.
#[derive(Debug, Default)]
pub(crate) struct Started {
    pub programs: Vec<String>,
    /// The commands of which nobody can tell what they start, such as a script's.
    pub unknown: Vec<String>,
}

impl FromIterator<Result<String, String>> for Started {
    fn from_iter<I: IntoIterator<Item = Result<String, String>>>(all: I) -> Self {
        let mut out = Started::default();
        for one in all {
            match one {
                Ok(p) => out.programs.push(p),
                Err(c) => out.unknown.push(c),
            }
        }
        out
    }
}

pub(crate) fn programs_of(s: &Scan, t: &Target) -> Started {
    let command = |c: &str| match s.resolve(c) {
        CmdTarget::Path(p) => Ok(p),
        _ => Err(c.to_string()),
    };
    let file = |p: &str| {
        let p = expand_env(p.trim().trim_matches('"'), &|n| s.view.env(n));
        match is_drive_absolute(&p) {
            true => Ok(p),
            false => Err(p),
        }
    };
    let key_is = |hive: Hive, view: RegView, key: &str| {
        let k = Target::RegKey {
            hive,
            view,
            key: key.into(),
        };
        same_target(t, &k)
    };
    let i = &s.inv;
    match t {
        Target::Service { name } => {
            let all = i.services.iter().flat_map(|r| &r.items);
            all.filter(|v| v.name.eq_ignore_ascii_case(name))
                .flat_map(|v| [&v.image_path, &v.service_dll])
                .filter(|c| !c.is_empty())
                .map(|c| command(c))
                .collect()
        }
        Target::Task { path } => {
            let all = i.tasks.iter().flat_map(|r| &r.items);
            all.filter(|v| v.path.eq_ignore_ascii_case(path))
                .flat_map(|v| {
                    let more = (v.other_actions > 0).then(|| Err(String::new()));
                    v.programs.iter().map(|p| file(p)).chain(more)
                })
                .collect()
        }
        Target::Shortcut { path } => {
            let all = i.shortcuts.iter().flat_map(|r| &r.items);
            all.filter(|v| normalize(&v.path) == normalize(path))
                .map(|v| match &v.msi_product {
                    Some(code) if v.target.is_empty() => Err(code.clone()),
                    // `cmd.exe` says less than the script that it is given.
                    _ => match v.given.first() {
                        Some(p) if s.in_windows_dir(&v.target) => file(p),
                        _ => file(&v.target),
                    },
                })
                .collect()
        }
        Target::RegValue {
            hive, key, name, ..
        } => {
            let all = i.run.iter().flat_map(|r| &r.items);
            all.filter(|v| {
                v.hive == *hive
                    && normalize(&v.key) == normalize(key)
                    && v.name.eq_ignore_ascii_case(name)
            })
            .map(|v| command(&v.command))
            .collect()
        }
        Target::RegKey { .. } => {
            let paths = i.app_paths.iter().flat_map(|r| &r.items);
            let opens = i.open_with.iter().flat_map(|r| &r.items);
            let types = i.file_types.iter().flat_map(|r| &r.items);
            let paths = paths
                .filter(|e| key_is(e.hive, e.view, &e.key))
                .map(|e| file(&e.path));
            paths
                .chain(
                    opens
                        .filter(|e| key_is(e.hive, e.view, &e.key))
                        .flat_map(|e| &e.commands)
                        .chain(
                            types
                                .filter(|e| key_is(Hive::CurrentUser, RegView::Native64, &e.key))
                                .flat_map(|e| &e.commands),
                        )
                        .chain(
                            s.classes()
                                .iter()
                                .flat_map(|r| &r.items)
                                .filter(|e| key_is(e.hive, e.view, &e.key))
                                .flat_map(|e| &e.commands),
                        )
                        .map(|c| command(c)),
                )
                .collect()
        }
        _ => Started::default(),
    }
}
