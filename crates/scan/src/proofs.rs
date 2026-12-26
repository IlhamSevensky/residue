//! Proof detectors: something that points to a program or file that is surely gone.
//! Startup values, Uninstall entries, services, shortcuts, scheduled tasks, App Paths
//! entries, SharedDLLs counters, "Open with" entries, file types and fonts.

use std::collections::HashSet;

use residue_core::cmdline::CmdTarget;
use residue_core::names::{clean_app_name, name_from_entry, name_from_path};
use residue_core::paths::{expand_env, file_name, is_judgeable};
use residue_core::system::ShortcutPlace;
use residue_core::*;

use crate::{gone, surely_missing, Scan};

/// Why something that points into the Windows folder stays.
const WINDOWS_PART: &str = "Points into the Windows folder; may be a Windows feature";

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
            if !gone(self.view, &v.command, &exe) {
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

    /// Uninstall entries whose uninstaller and install folder are both gone.
    pub(super) fn uninstall_entries(&mut self, msi: Option<&HashSet<String>>) {
        let read = self.inv.uninstall.clone();
        self.cover("uninstall_entries", read.as_ref());
        let Ok(read) = read else { return };
        for e in read.items {
            if e.is_update {
                continue;
            }
            let mut evidence = Vec::new();
            let uninstaller_gone = match self.resolve(&e.uninstall_string) {
                CmdTarget::Path(p) if gone(self.view, &e.uninstall_string, &p) => {
                    evidence.push(Evidence::new(
                        EvidenceKind::UninstallerMissing,
                        format!("The uninstaller {p} no longer exists"),
                    ));
                    true
                }
                CmdTarget::MsiProduct(code) => match msi {
                    Some(set) if !set.contains(&code) => {
                        evidence.push(Evidence::new(
                            EvidenceKind::MsiProductNotRegistered,
                            format!("Windows Installer product {code} is no longer registered"),
                        ));
                        true
                    }
                    _ => false,
                },
                _ if e.uninstall_string.trim().is_empty() && e.windows_installer => {
                    let code = e.key_name.to_uppercase();
                    match msi {
                        Some(set) if code.len() == 38 && !set.contains(&code) => {
                            evidence.push(Evidence::new(
                                EvidenceKind::MsiProductNotRegistered,
                                format!("Windows Installer product {code} is no longer registered"),
                            ));
                            true
                        }
                        _ => false,
                    }
                }
                _ => false,
            };
            if !uninstaller_gone {
                continue;
            }
            let loc = e.install_location.trim().trim_matches('"');
            let location_gone = if loc.is_empty() {
                true
            } else if surely_missing(self.view, loc) {
                evidence.push(Evidence::new(
                    EvidenceKind::InstallLocationMissing,
                    format!("The install folder {loc} no longer exists"),
                ));
                true
            } else {
                false
            };
            if !location_gone {
                continue;
            }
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
                EvidenceClass::Proof,
                95,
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
            let binary = if file_name(&exe).eq_ignore_ascii_case("svchost.exe") {
                if s.service_dll.trim().is_empty() {
                    continue;
                }
                match self.resolve(&s.service_dll) {
                    CmdTarget::Path(dll) => dll,
                    _ => continue,
                }
            } else {
                exe
            };
            if !gone(self.view, &s.image_path, &binary) {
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
                .in_windows_dir(&binary)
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
                if raw.is_empty() || target.contains('%') || !gone(self.view, raw, &target) {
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
                .filter(|t| self.in_windows_dir(t))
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
            for raw in &t.programs {
                let quoted = format!("\"{}\"", raw.trim().trim_matches('"'));
                let CmdTarget::Path(exe) = self.resolve(&quoted) else {
                    continue 'task;
                };
                if !gone(self.view, raw, &exe) {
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
                .any(|e| self.in_windows_dir(e))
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
            if !gone(self.view, raw, &exe) {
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
            let extra = self.in_windows_dir(&exe).then(|| WINDOWS_PART.to_string());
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
            if path.contains('%') || !gone(self.view, raw, &path) {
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
                if !gone(self.view, cmd, &exe) {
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
                .any(|e| self.in_windows_dir(e))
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
                if !gone(self.view, cmd, &exe) {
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
            if !is_judgeable(raw) || !gone(self.view, raw, raw) {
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
