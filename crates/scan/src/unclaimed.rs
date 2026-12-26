//! Weak findings ("Your call"): folders and keys that nothing on the machine
//! claims any more.
//!
//! The alive inventory is every path and name that installed apps, services,
//! tasks, shortcuts, startup entries and App Paths point to. A folder or key is
//! unclaimed only when none of them lives inside it and its name matches no app
//! or publisher. Matching is deliberately generous: a false claim only hides a
//! leftover, while a missed claim would offer a live app's data.

use std::collections::HashSet;

use residue_core::cmdline::CmdTarget;
use residue_core::names::{clean_app_name, clean_publisher, name_from_path};
use residue_core::paths::{expand_env, is_within, normalize, parent};
use residue_core::system::ShortcutPlace;
use residue_core::*;

use crate::Scan;

/// Folders Windows, the shell or common runtimes make in these places.
const SYSTEM_DIRS: &[&str] = &[
    "commonfiles",
    "common",
    "internetexplorer",
    "microsoft",
    "microsoftnet",
    "modifiablewindowsapps",
    "msbuild",
    "packagecache",
    "packages",
    "referenceassemblies",
    "temp",
    "tmp",
    "uninstallinformation",
    "windowsapps",
    "windowsdefender",
    "windowsdefenderadvancedthreatprotection",
    "windowsmail",
    "windowsmediaplayer",
    "windowsmultimediaplatform",
    "windowsnt",
    "windowsphotoviewer",
    "windowspowershell",
    "windowssidebar",
    "dotnet",
    "comms",
    "connecteddevicesplatform",
    "crashdumps",
    "d3dscache",
    "fontcache",
    "history",
    "inetcache",
    "peerdistrepub",
    "placeholdertilelogofolder",
    "programs",
    "publishers",
    "virtualstore",
    "ssh",
    "regid19918commicrosoft",
    "applicationdata",
    "desktop",
    "documents",
    "startmenu",
    "templates",
    "ntuser",
];

/// Not changed for this long counts as untouched.
const IDLE_DAYS: u32 = 365;

fn key(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

#[derive(Default)]
struct Alive {
    /// Normalized folders that hold something alive.
    paths: Vec<String>,
    /// Normalized app and publisher names.
    names: HashSet<String>,
}

impl Alive {
    fn path(&mut self, p: &str) {
        let p = normalize(p.trim().trim_matches('"'));
        if p.len() > 3 {
            self.paths.push(p);
        }
    }
    fn file(&mut self, p: &str) {
        if let Some(dir) = parent(p.trim().trim_matches('"')) {
            self.path(&dir);
        }
    }
    fn name(&mut self, n: &str) {
        let k = key(n);
        if k.len() >= 3 {
            self.names.insert(k);
        }
    }

    /// Whether a folder or key called `name` (at `path`, for folders) is claimed.
    fn claims(&self, path: Option<&str>, name: &str) -> bool {
        if let Some(p) = path {
            let p = normalize(p);
            if self.paths.iter().any(|a| is_within(a, &p)) {
                return true;
            }
        }
        let k = key(name);
        if k.len() < 3 {
            return true; // too short to judge
        }
        self.names.iter().any(|n| {
            n == &k
                || (k.len() >= 4 && n.starts_with(&k))
                || (n.len() >= 4 && k.starts_with(n.as_str()))
        })
    }
}

fn alive(s: &Scan) -> Alive {
    let mut a = Alive::default();
    let file_of = |a: &mut Alive, cmd: &str| {
        if let CmdTarget::Path(p) = s.resolve(cmd) {
            a.file(&p);
        }
    };
    if let Ok(r) = &s.inv.uninstall {
        for e in &r.items {
            a.name(&clean_app_name(&e.display_name));
            a.name(&clean_publisher(&e.publisher));
            a.path(&e.install_location);
            file_of(&mut a, &e.uninstall_string);
            file_of(&mut a, &e.quiet_uninstall_string);
        }
    }
    if let Ok(r) = &s.inv.run {
        for v in &r.items {
            a.name(&v.name);
            file_of(&mut a, &v.command);
        }
    }
    if let Ok(r) = &s.inv.services {
        for v in &r.items {
            a.name(&clean_app_name(&v.display_name));
            file_of(&mut a, &v.image_path);
            file_of(&mut a, &v.service_dll);
        }
    }
    if let Ok(r) = &s.inv.shortcuts {
        for v in &r.items {
            a.name(&clean_app_name(&name_from_path(&v.path)));
            if v.place != ShortcutPlace::Desktop {
                // Start menu folders are often named after the vendor.
                if let Some(dir) = parent(&v.path) {
                    a.name(&name_from_path(&dir));
                }
            }
            let t = expand_env(&v.target, &|n| s.view.env(n));
            if !t.is_empty() {
                a.file(&t);
            }
        }
    }
    if let Ok(r) = &s.inv.tasks {
        for t in &r.items {
            a.name(&clean_app_name(t.path.rsplit('\\').next().unwrap_or("")));
            for p in &t.programs {
                file_of(&mut a, &format!("\"{}\"", p.trim().trim_matches('"')));
            }
        }
    }
    if let Ok(r) = &s.inv.app_paths {
        for e in &r.items {
            a.name(&name_from_path(&e.exe_name));
            a.file(&expand_env(&e.path, &|n| s.view.env(n)));
        }
    }
    a
}

/// Where to look for leftover folders, from the environment.
fn roots(s: &Scan) -> Vec<String> {
    let env = |n: &str| s.view.env(n).filter(|v| !v.is_empty());
    let mut out: Vec<String> = Vec::new();
    for n in [
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramW6432",
        "ProgramData",
        "APPDATA",
        "LOCALAPPDATA",
    ] {
        if let Some(v) = env(n) {
            out.push(v);
        }
    }
    if let Some(p) = env("USERPROFILE") {
        out.push(format!(r"{p}\AppData\LocalLow"));
    }
    let mut seen = HashSet::new();
    out.retain(|r| seen.insert(normalize(r)));
    out
}

pub(crate) fn detect(s: &mut Scan) {
    let alive = alive(s);
    folders(s, &alive);
    store_packages(s);
    user_keys(s, &alive);
}

fn folders(s: &mut Scan, alive: &Alive) {
    let mut items = 0;
    let mut errors = Vec::new();
    let mut any = false;
    for root in roots(s) {
        let dirs = match s.view.list_dirs(&root) {
            Ok(d) => d,
            Err(e) => {
                errors.push(format!("{root}: {}", e.reason));
                continue;
            }
        };
        any = true;
        items += dirs.len();
        for d in dirs {
            let k = key(&d.name);
            if d.is_link
                || SYSTEM_DIRS.contains(&k.as_str())
                || k.starts_with("microsoft")
                || k.starts_with("windows")
                // Software identification tags (regid.YYYY-MM.domain), kept by installers.
                || k.starts_with("regid")
                || alive.claims(Some(&d.path), &d.name)
            {
                continue;
            }
            let mut evidence = vec![Evidence {
                kind: EvidenceKind::Unclaimed,
                detail:
                    "No installed app, service, task, shortcut or startup entry uses this folder"
                        .into(),
            }];
            let mut score = 30;
            if let Some(days) = d.idle_days.filter(|d| *d >= IDLE_DAYS) {
                score += 20;
                evidence.push(Evidence {
                    kind: EvidenceKind::Untouched,
                    detail: format!("Nothing directly in it has changed for {days} days"),
                });
            }
            let mut f = Finding::new(
                Target::Folder { path: d.path.clone() },
                d.name.clone(),
                EvidenceClass::Weak,
                score,
                evidence,
                "Folder that no installed app seems to use. It may belong to an app you removed, or to a portable app you still use, so check before removing it.".into(),
            );
            f.size_bytes = s.view.dir_size(&d.path);
            s.add_with(f, None);
        }
    }
    let status = if !any {
        CoverageStatus::Skipped
    } else if errors.is_empty() {
        CoverageStatus::Read
    } else {
        CoverageStatus::Partial
    };
    s.coverage.push(Coverage {
        source: "leftover_folders".into(),
        status,
        items,
        reason: (!errors.is_empty()).then(|| errors.join("; ")),
    });
}

/// Folders under %LOCALAPPDATA%\Packages for Store apps no longer installed.
fn store_packages(s: &mut Scan) {
    let Some(local) = s.view.env("LOCALAPPDATA") else {
        return;
    };
    let families = match s.view.store_families() {
        Ok(f) => f
            .into_iter()
            .map(|f| f.to_lowercase())
            .collect::<HashSet<_>>(),
        Err(e) => {
            s.coverage.push(Coverage {
                source: "store_app_data".into(),
                status: CoverageStatus::Skipped,
                items: 0,
                reason: Some(e.reason),
            });
            return;
        }
    };
    let root = format!(r"{local}\Packages");
    let dirs = match s.view.list_dirs(&root) {
        Ok(d) => d,
        Err(e) => {
            s.coverage.push(Coverage {
                source: "store_app_data".into(),
                status: CoverageStatus::Skipped,
                items: 0,
                reason: Some(e.reason),
            });
            return;
        }
    };
    s.coverage.push(Coverage {
        source: "store_app_data".into(),
        status: CoverageStatus::Read,
        items: dirs.len(),
        reason: None,
    });
    for d in dirs {
        // Family names look like Publisher.App_hash; anything else is not a package.
        if d.is_link || !d.name.contains('_') || families.contains(&d.name.to_lowercase()) {
            continue;
        }
        let app = d.name.split('_').next().unwrap_or(&d.name).to_string();
        let mut f = Finding::new(
            Target::Folder { path: d.path.clone() },
            app,
            EvidenceClass::Weak,
            50,
            vec![Evidence {
                kind: EvidenceKind::PackageNotInstalled,
                detail: "Data of a Store app that is not installed for you any more".into(),
            }],
            "Settings and data a Store app left behind. If you install the app again it starts fresh.".into(),
        );
        f.size_bytes = s.view.dir_size(&d.path);
        s.add_with(f, None);
    }
}

/// Keys directly under HKCU\Software that no app or publisher name claims.
fn user_keys(s: &mut Scan, alive: &Alive) {
    let keys = match s.view.user_software_keys() {
        Ok(k) => k,
        Err(e) => {
            s.coverage.push(Coverage {
                source: "user_vendor_keys".into(),
                status: CoverageStatus::Skipped,
                items: 0,
                reason: Some(e.reason),
            });
            return;
        }
    };
    s.coverage.push(Coverage {
        source: "user_vendor_keys".into(),
        status: CoverageStatus::Read,
        items: keys.len(),
        reason: None,
    });
    for k in keys {
        let target = Target::RegKey {
            hive: Hive::CurrentUser,
            view: RegView::Native64,
            key: format!(r"Software\{k}"),
        };
        // Windows' own keys (Classes, Policies...) are not shown at all.
        if alive.claims(None, &k)
            || key(&k).starts_with("microsoft")
            || residue_core::protect::check(&target, &s.config.roots).is_some()
        {
            continue;
        }
        let f = Finding::new(
            target,
            k.clone(),
            EvidenceClass::Weak,
            25,
            vec![Evidence {
                kind: EvidenceKind::Unclaimed,
                detail: "No installed app or publisher has this name".into(),
            }],
            "Your settings for a program that no longer seems to be installed. Removing it only loses those settings.".into(),
        );
        s.add_with(f, None);
    }
}
