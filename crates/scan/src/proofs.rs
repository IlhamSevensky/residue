//! Proof detectors: something that points to a program or file that is surely gone.
//! Startup values, Uninstall entries, services, shortcuts, scheduled tasks, App Paths
//! entries, SharedDLLs counters, "Open with" entries, file types and fonts.

use std::collections::HashSet;

use residue_core::cmdline::CmdTarget;
use residue_core::names::{
    clean_app_name, clean_publisher, name_from_entry, name_from_path, Likeness, Name,
};
use residue_core::paths::{expand_env, file_name, is_judgeable, is_within};
use residue_core::started::started_by;
use residue_core::system::{PathState, ShortcutPlace};
use residue_core::*;

use crate::unclaimed::{holds_no_files, key};
use crate::{gone, surely_missing, Scan, Whose};

/// Where Windows says that programs are installed.
const PROGRAM_FOLDERS: [&str; 3] = ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"];

/// Why something that points into the Windows folder stays.
const WINDOWS_PART: &str = "Points into one of Windows' own folders; may be a Windows feature";

impl Scan<'_> {
    /// Run and RunOnce values whose program is gone.
    pub(super) fn run_values(&mut self) {
        let read = self.inv.run.clone();
        self.cover("startup_run_values", read.as_ref());
        let Ok(read) = read else { return };
        for v in read.items {
            let CmdTarget::Path(exe) = self.resolve(&v.command) else {
                continue;
            };
            if !gone(self.view, Whose::of(Some(v.hive)), &v.command, &exe) {
                continue;
            }
            let app = if v.name.trim().is_empty() {
                name_from_path(&exe)
            } else {
                clean_app_name(&v.name)
            };
            let f = Finding::new(
                Target::RegValue {
                    hive: v.hive,
                    view: v.view,
                    key: v.key.clone(),
                    name: v.name.clone(),
                },
                app,
                EvidenceClass::Proof,
                100,
                vec![Evidence::new(
                    EvidenceKind::TargetMissing,
                    format!("Starts {exe}, which no longer exists"),
                )],
                "Starts a program that no longer exists when you sign in.".into(),
            );
            let extra = self
                .in_windows_dir(&exe)
                .then(|| "Points into the Windows folder".to_string());
            self.add_with(f, extra);
        }
    }

    /// Uninstall entries whose app is gone.
    pub(super) fn uninstall_entries(&mut self, msi: Option<&HashSet<String>>) {
        let read = self.inv.uninstall.clone();
        self.cover("uninstall_entries", read.as_ref());
        let Ok(read) = read else { return };
        for e in read.items {
            if e.is_update {
                continue;
            }
            let Some((class, evidence)) = outlived(self, &e, msi) else {
                continue;
            };
            let app = if e.display_name.trim().is_empty() {
                e.key_name.clone()
            } else {
                clean_app_name(&e.display_name)
            };
            let (Some(hive), Some(view)) = (e.hive, e.view) else {
                continue;
            };
            let f = Finding::new(
                Target::RegKey {
                    hive,
                    view,
                    key: e.key.clone(),
                },
                app,
                class,
                if class == EvidenceClass::Proof {
                    95
                } else {
                    60
                },
                evidence,
                "Listed in Installed apps, but the app is no longer on this PC.".into(),
            );
            self.add_with(f, None);
        }
    }

    /// Services (not drivers) whose program file is gone.
    pub(super) fn services(&mut self) {
        let read = self.inv.services.clone();
        self.cover("services", read.as_ref());
        let Ok(read) = read else { return };
        for s in read.items {
            if s.is_driver {
                continue;
            }
            let CmdTarget::Path(exe) = self.resolve(&s.image_path) else {
                continue;
            };
            let (raw, binary) = if file_name(&exe).eq_ignore_ascii_case("svchost.exe") {
                if s.service_dll.trim().is_empty() {
                    continue;
                }
                match self.resolve(&s.service_dll) {
                    CmdTarget::Path(dll) => (&s.service_dll, dll),
                    _ => continue,
                }
            } else {
                (&s.image_path, exe)
            };
            if !gone(self.view, Whose::Everyones, raw, &binary) {
                continue;
            }
            let app = if s.display_name.trim().is_empty() {
                s.name.clone()
            } else {
                clean_app_name(&s.display_name)
            };
            let f = Finding::new(
                Target::Service { name: s.name.clone() },
                app,
                EvidenceClass::Proof,
                95,
                vec![Evidence::new(EvidenceKind::ServiceBinaryMissing, format!("The program {binary} no longer exists"))],
                "Service for a program that no longer exists. It fails each time it tries to start.".into(),
            );
            let extra = self
                .is_of_windows(&binary)
                .then(|| WINDOWS_PART.to_string());
            self.add_with(f, extra);
        }
    }

    /// Shortcuts whose target file is gone, or whose Windows Installer product
    /// is no longer registered.
    pub(super) fn shortcuts(&mut self, msi: Option<&HashSet<String>>) {
        let read = self.inv.shortcuts.clone();
        self.cover("shortcuts", read.as_ref());
        let Ok(read) = read else { return };
        for sc in read.items {
            let app = shortcut_app(&sc);
            let profile = self.view.env("USERPROFILE");
            let whose = match profile.is_some_and(|p| is_within(&sc.path, &p)) {
                true => Whose::Mine,
                false => Whose::Everyones,
            };
            let (evidence, pointed) = if let Some(code) = &sc.msi_product {
                let code = code.to_uppercase();
                match msi {
                    Some(set) if code.len() == 38 && !set.contains(&code) => (
                        Evidence::new(
                            EvidenceKind::MsiProductNotRegistered,
                            format!("Windows Installer product {code} is no longer registered"),
                        ),
                        None,
                    ),
                    _ => continue,
                }
            } else {
                let raw = sc.target.trim().trim_matches('"');
                let target = expand_env(raw, &|n| self.view.env(n));
                // Unknown variables stay as %NAME%: then the path can't be judged.
                if raw.is_empty() || target.contains('%') || !gone(self.view, whose, raw, &target) {
                    continue;
                }
                (
                    Evidence::new(
                        EvidenceKind::TargetMissing,
                        format!("Opens {target}, which no longer exists"),
                    ),
                    Some(target),
                )
            };
            let verdict = match sc.place {
                ShortcutPlace::Startup => "Startup shortcut to a program that no longer exists.",
                ShortcutPlace::Desktop => "Desktop shortcut to a program that no longer exists.",
                ShortcutPlace::StartMenu => {
                    "Start menu shortcut to a program that no longer exists."
                }
            };
            let f = Finding::new(
                Target::Shortcut {
                    path: sc.path.clone(),
                },
                app,
                EvidenceClass::Proof,
                95,
                vec![evidence],
                verdict.into(),
            );
            let extra = pointed
                .filter(|t| self.is_of_windows(t))
                .map(|_| WINDOWS_PART.to_string());
            self.add_with(f, extra);
        }
    }

    /// Scheduled tasks whose every action starts a program that is gone.
    pub(super) fn tasks(&mut self) {
        let read = self.inv.tasks.clone();
        self.cover("scheduled_tasks", read.as_ref());
        let Ok(read) = read else { return };
        'task: for t in read.items {
            if t.programs.is_empty() || t.other_actions > 0 {
                continue;
            }
            let mut gone_programs = Vec::new();
            let whose = match t.mine {
                true => Whose::Mine,
                false => Whose::Everyones,
            };
            for raw in &t.programs {
                let quoted = format!("\"{}\"", raw.trim().trim_matches('"'));
                let CmdTarget::Path(exe) = self.resolve(&quoted) else {
                    continue 'task;
                };
                // `$(Arg0)`: what starts the task says what is there.
                if raw.contains("$(") {
                    continue 'task;
                }
                if !gone(self.view, whose, raw, &exe) {
                    continue 'task;
                }
                gone_programs.push(exe);
            }
            let name = t.path.rsplit('\\').next().unwrap_or(&t.path).to_string();
            let evidence = gone_programs
                .iter()
                .map(|exe| {
                    Evidence::new(
                        EvidenceKind::TargetMissing,
                        format!("Starts {exe}, which no longer exists"),
                    )
                })
                .collect();
            let f = Finding::new(
                Target::Task {
                    path: t.path.clone(),
                },
                clean_app_name(&name),
                EvidenceClass::Proof,
                95,
                evidence,
                "Scheduled task for a program that no longer exists. It fails each time it runs."
                    .into(),
            );
            let extra = gone_programs
                .iter()
                .any(|e| self.is_of_windows(e))
                .then(|| WINDOWS_PART.to_string());
            self.add_with(f, extra);
        }
    }

    /// App Paths entries whose program is gone.
    pub(super) fn app_paths(&mut self) {
        let read = self.inv.app_paths.clone();
        self.cover("app_paths", read.as_ref());
        let Ok(read) = read else { return };
        for e in read.items {
            let raw = e.path.trim().trim_matches('"');
            if raw.is_empty() {
                continue;
            }
            let CmdTarget::Path(exe) = self.resolve(&format!("\"{raw}\"")) else {
                continue;
            };
            if !gone(self.view, Whose::of(Some(e.hive)), raw, &exe) {
                continue;
            }
            let f = Finding::new(
                Target::RegKey {
                    hive: e.hive,
                    view: e.view,
                    key: e.key.clone(),
                },
                name_from_entry(&e.exe_name, &e.path),
                EvidenceClass::Proof,
                90,
                vec![Evidence::new(
                    EvidenceKind::TargetMissing,
                    format!("Points to {exe}, which no longer exists"),
                )],
                "Tells Windows where to find a program that no longer exists.".into(),
            );
            let extra = self.is_of_windows(&exe).then(|| WINDOWS_PART.to_string());
            self.add_with(f, extra);
        }
    }

    /// SharedDLLs counters for files that are gone.
    pub(super) fn shared_dlls(&mut self) {
        let read = self.inv.shared.clone();
        self.cover("shared_dlls", read.as_ref());
        let Ok(read) = read else { return };
        for e in read.items {
            let raw = e.path.trim().trim_matches('"');
            let path = expand_env(raw, &|n| self.view.env(n));
            if path.contains('%') || !gone(self.view, Whose::of(Some(e.hive)), raw, &path) {
                continue;
            }
            let f = Finding::new(
                Target::RegValue {
                    hive: e.hive,
                    view: e.view,
                    key: e.key.clone(),
                    name: e.path.clone(),
                },
                name_from_path(&path),
                EvidenceClass::Proof,
                90,
                vec![Evidence::new(
                    EvidenceKind::TargetMissing,
                    format!("Counts uses of {path}, which no longer exists"),
                )],
                "Shared DLL entry for a file that no longer exists.".into(),
            );
            let extra = self
                .in_windows_dir(&path)
                .then(|| "A file in the Windows folder; left to Windows".to_string());
            self.add_with(f, extra);
        }
    }

    /// "Open with" entries whose every command starts a program that is gone.
    pub(super) fn open_with(&mut self) {
        let read = self.inv.open_with.clone();
        self.cover("open_with", read.as_ref());
        let Ok(read) = read else { return };
        'entry: for e in read.items {
            if e.commands.is_empty() {
                continue;
            }
            let mut gone_programs = Vec::new();
            for cmd in &e.commands {
                let CmdTarget::Path(exe) = self.resolve(cmd) else {
                    continue 'entry;
                };
                if !gone(self.view, Whose::of(Some(e.hive)), cmd, &exe) {
                    continue 'entry;
                }
                if !gone_programs.contains(&exe) {
                    gone_programs.push(exe);
                }
            }
            let evidence = gone_programs
                .iter()
                .map(|exe| {
                    Evidence::new(
                        EvidenceKind::TargetMissing,
                        format!("Opens files with {exe}, which no longer exists"),
                    )
                })
                .collect();
            let f = Finding::new(
                Target::RegKey {
                    hive: e.hive,
                    view: e.view,
                    key: e.key.clone(),
                },
                name_from_path(&e.exe_name),
                EvidenceClass::Proof,
                90,
                evidence,
                "\"Open with\" option for a program that no longer exists.".into(),
            );
            let extra = gone_programs
                .iter()
                .any(|e| self.is_of_windows(e))
                .then(|| WINDOWS_PART.to_string());
            self.add_with(f, extra);
        }
    }

    /// The current user's file types whose every command starts a program that
    /// is gone. File types can be shared between apps, so these are likely leftovers.
    pub(super) fn file_types(&mut self) {
        let read = self.inv.file_types.clone();
        self.cover("user_file_types", read.as_ref());
        let Ok(read) = read else { return };
        'entry: for e in read.items {
            if e.commands.is_empty() {
                continue;
            }
            let mut gone_programs = Vec::new();
            for cmd in &e.commands {
                let CmdTarget::Path(exe) = self.resolve(cmd) else {
                    continue 'entry;
                };
                if !gone(self.view, Whose::Mine, cmd, &exe) {
                    continue 'entry;
                }
                if !gone_programs.contains(&exe) {
                    gone_programs.push(exe);
                }
            }
            let app = gone_programs
                .first()
                .map(|p| name_from_path(p))
                .unwrap_or_else(|| e.name.clone());
            let evidence = gone_programs
                .iter()
                .map(|exe| {
                    Evidence::new(
                        EvidenceKind::TargetMissing,
                        format!("Opens files with {exe}, which no longer exists"),
                    )
                })
                .collect();
            let f = Finding::new(
                Target::RegKey { hive: Hive::CurrentUser, view: RegView::Native64, key: e.key.clone() },
                app,
                EvidenceClass::Strong,
                60,
                evidence,
                format!("File type \"{}\" that opens with a program that no longer exists. Another app might still use this file type.", e.name),
            );
            let why = protect::shared_link(&f.target);
            self.add_with(f, why);
        }
    }

    /// Font entries whose font file (given as a full path) is gone.
    pub(super) fn fonts(&mut self) {
        let read = self.inv.fonts.clone();
        self.cover("fonts", read.as_ref());
        let Ok(read) = read else { return };
        for e in read.items {
            let raw = e.file.trim().trim_matches('"');
            // A bare file name lives in the Windows Fonts folder: Windows' business.
            if !is_judgeable(raw) || !gone(self.view, Whose::of(Some(e.hive)), raw, raw) {
                continue;
            }
            let f = Finding::new(
                Target::RegValue {
                    hive: e.hive,
                    view: e.view,
                    key: e.key.clone(),
                    name: e.name.clone(),
                },
                e.name.clone(),
                EvidenceClass::Proof,
                90,
                vec![Evidence::new(
                    EvidenceKind::TargetMissing,
                    format!("The font file {raw} no longer exists"),
                )],
                "Font entry for a font file that no longer exists.".into(),
            );
            let extra = self
                .in_windows_dir(raw)
                .then(|| "A font in the Windows folder; left to Windows".to_string());
            self.add_with(f, extra);
        }
    }
}

impl Scan<'_> {
    /// Some of Windows' own parts lie elsewhere: `C:\Program Files\Windows Defender`.
    fn is_of_windows(&self, program: &str) -> bool {
        self.in_windows_dir(program) || protect::is_part_of_windows(program)
    }
}

/// Whether an uninstall entry is still there though its app is gone, how sure that is, and
/// why. The uninstaller alone doesn't say it: that can be deleted while the app still works.
pub(crate) fn outlived(
    s: &Scan,
    e: &residue_core::system::UninstallEntry,
    msi: Option<&HashSet<String>>,
) -> Option<(EvidenceClass, Vec<Evidence>)> {
    let (class, why) = seems_dead(s, e, msi)?;
    match class == EvidenceClass::Proof && seems_there(s, e) {
        true => Some((EvidenceClass::Strong, why)),
        false => Some((class, why)),
    }
}

/// "Reel" of "Pinecone Reel", when Pinecone made it.
pub(crate) fn without_maker<'a>(app: &'a str, publisher: &str) -> Option<&'a str> {
    let maker = clean_publisher(publisher);
    let rest = app.get(maker.len()..).filter(|_| !maker.is_empty())?;
    let start = &app[..app.len() - rest.len()];
    let is_short = rest.starts_with(' ') && key(rest).len() >= 3;
    (is_short && start.eq_ignore_ascii_case(&maker)).then(|| rest.trim())
}

/// Whether what an entry names can be gone while its app works: setups keep themselves in
/// folders that people empty to save space. Or something with the app's name is there.
fn seems_there(s: &Scan, e: &residue_core::system::UninstallEntry) -> bool {
    let of_setups = |path: &str| {
        let all = path.to_lowercase();
        all.split('\\').any(|p| {
            ["install", "setup"].iter().any(|w| p.contains(w)) && !p.ends_with(".exe")
                || p.starts_with('{') && p.ends_with('}')
        })
    };
    let home = e.install_location.trim().trim_matches('"');
    let uninstaller = match s.resolve(&e.uninstall_string) {
        CmdTarget::Path(p) => residue_core::paths::parent(&p),
        _ => None,
    };
    if of_setups(home) || uninstaller.is_some_and(|dir| of_setups(&dir)) {
        return true;
    }
    let app = clean_app_name(&e.display_name);
    let name = key(&app);
    if name.len() < 4 {
        return false;
    }
    let there = |p: &str| s.view.path_state(p) != PathState::Missing;
    let maker = clean_publisher(&e.publisher);
    // `Pinecone\Reel` for "Pinecone Reel".
    let names = [Some(app.as_str()), without_maker(&app, &e.publisher)];
    let makers = [String::new(), format!("{maker}\\")];
    let mut homes = crate::unclaimed::roots(s).into_iter().flat_map(|r| {
        let all = names
            .iter()
            .flatten()
            .flat_map(|n| makers.iter().map(move |m| (m, n)));
        let all: Vec<String> = all.map(|(m, n)| format!(r"{r}\{m}{n}")).collect();
        all
    });
    // Where programs are installed anything in it can be the app, whatever its files are called.
    let of_programs = |d: &str| {
        let mut all = PROGRAM_FOLDERS.iter().filter_map(|n| s.view.env(n));
        all.any(|p| is_within(d, &p)) || d.to_lowercase().contains(r"\appdata\local\programs\")
    };
    let holds = |d: &str| match of_programs(d) {
        true => !holds_no_files(s, d, 3),
        false => holds_programs(s, d),
    };
    if homes.any(|d| is_judgeable(&d) && there(&d) && holds(&d)) {
        return true;
    }
    let part = format!("|{name}");
    let mut started = s.started.get_or_init(|| starts(s)).iter();
    started.any(|(names, command)| {
        names.contains(&part)
            && matches!(s.resolve(command), CmdTarget::Path(p) if there(&p) && !s.in_windows_dir(&p))
    })
}

/// Every command that starts a program by itself or by a click, with the names of the folders
/// in it as `|orbit|orbittools`.
fn starts(s: &Scan) -> Vec<(String, String)> {
    let mut all: Vec<String> = Vec::new();
    let inv = &s.inv;
    all.extend(
        inv.run
            .iter()
            .flat_map(|r| &r.items)
            .map(|v| v.command.clone()),
    );
    let services = inv.services.iter().flat_map(|r| &r.items);
    all.extend(services.map(|v| v.image_path.clone()));
    let quoted = |p: &str| format!("\"{}\"", p.trim().trim_matches('"'));
    let shortcuts = inv.shortcuts.iter().flat_map(|r| &r.items);
    all.extend(shortcuts.map(|v| quoted(&v.target)));
    let tasks = inv.tasks.iter().flat_map(|r| &r.items);
    all.extend(tasks.flat_map(|t| t.programs.iter().map(|p| quoted(p))));
    let paths = inv.app_paths.iter().flat_map(|r| &r.items);
    all.extend(paths.map(|v| quoted(&v.path)));
    all.into_iter()
        .map(|c| {
            let names = c.split('\\').map(|p| format!("|{}", key(p)));
            (names.collect(), c)
        })
        .collect()
}

fn seems_dead(
    s: &Scan,
    e: &residue_core::system::UninstallEntry,
    msi: Option<&HashSet<String>>,
) -> Option<(EvidenceClass, Vec<Evidence>)> {
    let whose = Whose::of(e.hive);
    let unregistered = |code: &str| {
        msi.is_some_and(|all| !all.contains(code)).then(|| {
            Evidence::new(
                EvidenceKind::MsiProductNotRegistered,
                format!("Windows Installer product {code} is no longer registered"),
            )
        })
    };
    let mut uninstaller = None;
    let mut evidence = vec![match s.resolve(&e.uninstall_string) {
        CmdTarget::Path(p) if gone(s.view, whose, &e.uninstall_string, &p) => {
            let why = format!("The uninstaller {p} no longer exists");
            uninstaller = Some(p);
            Evidence::new(EvidenceKind::UninstallerMissing, why)
        }
        CmdTarget::MsiProduct(code) => unregistered(&code)?,
        _ if e.uninstall_string.trim().is_empty() && e.windows_installer => {
            let code = e.key_name.to_uppercase();
            (code.len() == 38).then(|| unregistered(&code)).flatten()?
        }
        _ => return None,
    }];
    // Something else that it names and that is there: the app was updated or repaired.
    let quiet = e.quiet_uninstall_string.trim();
    let quiet_gone = quiet.is_empty()
        || match s.resolve(quiet) {
            CmdTarget::Path(p) => gone(s.view, whose, quiet, &p),
            CmdTarget::MsiProduct(code) => unregistered(&code).is_some(),
            CmdTarget::CantTell => false,
        };
    let icon = icon_path(&e.display_icon);
    let is_program = [".exe", ".dll"]
        .iter()
        .any(|end| icon.to_lowercase().ends_with(end));
    let of_windows = s.in_windows_dir(&expand_env(icon, &|n| s.view.env(n)));
    let icon_there = !of_windows && !icon_gone(s, whose, &e.display_icon);
    if !quiet_gone || (is_program && icon_there) || names_what_is_there(s, e) {
        return None;
    }
    let folder = e.install_location.trim().trim_matches('"');
    if !folder.is_empty() {
        if !surely_missing(s.view, folder) {
            return None;
        }
        evidence.push(Evidence::new(
            EvidenceKind::InstallLocationMissing,
            format!("The install folder {folder} no longer exists"),
        ));
        // `Orbit\app-1.2` is gone after every update.
        let app = Name::of(&clean_app_name(&e.display_name));
        let its_own = Name::of(residue_core::paths::file_name(
            folder.trim_end_matches('\\'),
        ));
        let is_part = its_own.likeness(&app) == Likeness::Different;
        let class = match icon_there || is_part && is_there_above(s, folder.trim_end_matches('\\'))
        {
            true => EvidenceClass::Strong,
            false => EvidenceClass::Proof,
        };
        return Some((class, evidence));
    }
    // It doesn't say where the app is, so nothing else that it names may be there.
    if icon_there {
        return None;
    }
    let Some(uninstaller) = uninstaller else {
        // An icon that Windows Installer keeps itself says nothing about the app.
        let class = match of_windows {
            true => EvidenceClass::Strong,
            false => EvidenceClass::Proof,
        };
        return Some((class, evidence));
    };
    let dir = residue_core::paths::parent(&uninstaller)?;
    // Setups that keep themselves away from the app, in a place that people clean up.
    let kept_apart = [
        "\\package cache\\",
        "\\installer\\",
        "\\temp\\",
        "\\downloads\\",
    ];
    let below = format!("{}\\", dir.to_lowercase());
    if kept_apart.iter().any(|k| below.contains(k)) || s.in_windows_dir(&dir) {
        return None;
    }
    if surely_missing(s.view, &dir) {
        let class = match is_there_above(s, &dir) {
            true => EvidenceClass::Strong,
            false => EvidenceClass::Proof,
        };
        return Some((class, evidence));
    }
    (!holds_programs(s, &dir)).then_some((EvidenceClass::Strong, evidence))
}

/// Whether the folder above one that is gone still has files, or programs that were used. It can
/// hold more than one part of the app.
fn is_there_above(s: &Scan, dir: &str) -> bool {
    let Some(up) = residue_core::paths::parent(dir) else {
        return false;
    };
    let shared = protect::check(&Target::Folder { path: up.clone() }, &s.config.roots);
    if shared.is_some() || surely_missing(s.view, &up) {
        return false;
    }
    let running = s.view.running_programs().into_iter().flatten();
    let mut used = running.chain(s.view.remembered_programs());
    let is_there = |p: &String| s.view.path_state(p) != PathState::Missing;
    !holds_no_files(s, &up, 3) || used.any(|p| is_within(&p, &up) && is_there(&p))
}

/// Whether an uninstall command also names something else, and that is there: a program such as
/// Java can run the uninstaller, and only that one is gone.
fn names_what_is_there(s: &Scan, e: &residue_core::system::UninstallEntry) -> bool {
    let commands = [&e.uninstall_string, &e.quiet_uninstall_string];
    let named = commands
        .iter()
        .flat_map(|c| started_by(c, &|n| s.view.env(n)));
    let mut named = named.filter(|p| is_judgeable(p) && !s.in_windows_dir(p));
    named.any(|p| {
        let shared = protect::check(&Target::Folder { path: p.clone() }, &s.config.roots);
        shared.is_none() && s.view.path_state(&p) != PathState::Missing
    })
}

/// Whether an uninstall entry's app is surely gone, so that nothing is theirs any more.
pub(crate) fn is_dead(
    s: &Scan,
    e: &residue_core::system::UninstallEntry,
    msi: &Option<HashSet<String>>,
) -> bool {
    outlived(s, e, msi.as_ref()).is_some_and(|(class, _)| class == EvidenceClass::Proof)
}

/// The file of an icon: `"C:\Orbit\orbit.exe",0` without the number and the quotes.
pub(crate) fn icon_path(icon: &str) -> &str {
    let icon = icon.trim();
    let file = match icon.rsplit_once(',') {
        Some((p, n)) if n.trim().trim_start_matches('-').parse::<u32>().is_ok() => p,
        _ => icon,
    };
    file.trim().trim_matches('"')
}

fn icon_gone(s: &Scan, whose: Whose, icon: &str) -> bool {
    let raw = icon_path(icon);
    let path = expand_env(raw, &|n| s.view.env(n));
    raw.is_empty() || !path.contains('%') && gone(s.view, whose, raw, &path)
}

/// Whether something that can be run is in a folder or a few below it. Also when that can't be
/// seen.
fn holds_programs(s: &Scan, dir: &str) -> bool {
    const RUNS: [&str; 9] = [
        ".exe", ".com", ".bat", ".cmd", ".scr", ".jar", ".ps1", ".vbs", ".pyw",
    ];
    fn below(s: &Scan, dir: &str, depth: u8) -> bool {
        let runs = |f: &String| RUNS.iter().any(|end| f.to_lowercase().ends_with(end));
        if s.view.list_files(dir).iter().any(runs) {
            return true;
        }
        let Ok(dirs) = s.view.list_dirs(dir) else {
            return true;
        };
        let mut dirs = dirs.iter().filter(|d| !d.is_link).take(200);
        depth > 0 && dirs.any(|d| below(s, &d.path, depth - 1))
    }
    below(s, dir, 3)
}

/// The app a shortcut belongs to: a Start menu shortcut is named after its
/// folder there (WinMerge's "User's Guide" belongs to WinMerge); otherwise
/// after the shortcut, or after its program's folder when that name says
/// nothing (setup, uninstall).
fn shortcut_app(sc: &residue_core::system::ShortcutEntry) -> String {
    if sc.place == ShortcutPlace::StartMenu {
        if let Some(dir) = residue_core::paths::parent(&sc.path) {
            let folder = residue_core::paths::file_name(&dir);
            if !matches!(
                folder.to_lowercase().as_str(),
                "programs" | "start menu" | "startup"
            ) {
                return folder.to_string();
            }
        }
    }
    name_from_entry(&sc.path, sc.target.trim().trim_matches('"'))
}
