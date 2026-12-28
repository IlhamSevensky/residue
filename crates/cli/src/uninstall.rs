//! `residue apps`, `uninstall` and `leftovers`: the same uninstall as the app's.

use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use residue_core::app::*;
use residue_core::shown::shown;
use residue_removal::{Uninstalled, Uninstaller};

fn uninstaller() -> Result<Uninstaller> {
    Uninstaller::new().context("LOCALAPPDATA is not set")
}

fn way(a: &InstalledApp) -> String {
    if let Some(why) = &a.refused {
        return why.clone();
    }
    match &a.way {
        UninstallWay::Command(c) => c.clone(),
        UninstallWay::Msi(c) => format!("Windows Installer {c}"),
        UninstallWay::Package(_) => "Windows".into(),
        UninstallWay::Steam(_) => "Steam".into(),
        UninstallWay::EpicLauncher => "Epic Games Launcher".into(),
        UninstallWay::Missing => "Uninstaller is missing".into(),
    }
}

pub fn list(json: bool) -> Result<()> {
    let list = uninstaller()?.apps();
    if json {
        let text = serde_json::to_string_pretty(&list.apps)?;
        std::println!("{}", residue_core::shown::printed_json(&text));
        return Ok(());
    }
    for a in &list.apps {
        println!("{}  {}", a.identity.name, a.identity.version);
        println!("  {}", shown(&a.identity.id));
        println!("  {}", shown(&way(a)));
    }
    println!("\n{} apps.", list.apps.len());
    for e in &list.not_read {
        println!("Not read: {}", shown(e));
    }
    Ok(())
}

pub fn uninstall(
    app: &str,
    show: bool,
    without_uninstaller: bool,
    out: Option<PathBuf>,
) -> Result<()> {
    let u = uninstaller()?;
    let list = u.apps();
    let by_id: Vec<_> = list.apps.iter().filter(|a| a.identity.id == app).collect();
    let found = if by_id.is_empty() {
        list.apps
            .iter()
            .filter(|a| a.identity.name.eq_ignore_ascii_case(app))
            .collect()
    } else {
        by_id
    };
    let a = match found[..] {
        [a] => a,
        [] => bail!("{app} is not an installed app. `residue apps` lists them."),
        _ => bail!("{app} is installed more than once. Use the id that `residue apps` shows."),
    };
    let before = u.before(a);
    let mut record = before.record;
    println!("{}  {}", record.app.name, record.app.version);
    println!("Uninstalls with: {}", shown(&way(a)));
    for i in &record.items {
        let shared = if i.used_by.is_empty() {
            String::new()
        } else {
            format!(" (also used by {})", shown(&i.used_by.join(", ")))
        };
        println!("  {}{shared}", shown(&i.target.display()));
    }
    if !before.running.is_empty() {
        println!("Running now: {}", before.running.join(", "));
    }
    if show {
        return Ok(());
    }
    if let Some(why) = &a.refused {
        bail!("{} can't be uninstalled here: {why}", a.identity.name);
    }
    if a.way == UninstallWay::Missing && !without_uninstaller {
        bail!("Its uninstaller is missing. Use --without-uninstaller to review what it has.");
    }
    if without_uninstaller {
        u.without_uninstaller(&mut record)?;
    } else {
        eprintln!("Waiting for its uninstaller...");
        match u.run(a, &mut record, &|| false)? {
            Uninstalled::Gone => println!("Uninstalled."),
            Uninstalled::NeedsRestart => {
                println!("Restart Windows to finish. Then run `residue leftovers`.");
                return Ok(());
            }
            Uninstalled::OthersLeft(names) => bail!(
                "{} is still installed, so nothing is offered for removal yet.",
                names.join(", ")
            ),
            Uninstalled::NotUninstalled(why) => bail!("Not uninstalled. {why}"),
            Uninstalled::StillRunning => bail!("Its uninstaller is still running."),
        }
    }
    left(&u, &record, out)
}

pub fn leftovers(app: &str, out: Option<PathBuf>) -> Result<()> {
    let u = uninstaller()?;
    u.catch_up();
    let record = u
        .records()
        .load(app)
        .with_context(|| format!("Residue has no record of {app}"))?;
    match record.state {
        RecordState::Gone { .. } => {}
        RecordState::AwaitingRestart { .. } => bail!("Restart Windows first."),
        _ => bail!("{} is still installed.", record.app.name),
    }
    left(&u, &record, out)
}

fn left(u: &Uninstaller, record: &AppRecord, out: Option<PathBuf>) -> Result<()> {
    let report = u.report(record);
    if let Some(p) = &out {
        crate::write(p, &serde_json::to_string_pretty(&report)?)?;
    }
    if report.findings.is_empty() {
        println!("Nothing left.");
        return Ok(());
    }
    println!("Left behind:");
    for f in &report.findings {
        let why = f.protected.as_ref().or(f.view_only.as_ref());
        let label = match (&f.protected, &f.view_only) {
            (Some(_), _) => "Protected",
            (None, Some(_)) => "View only",
            (None, None) => f.class.label(),
        };
        println!("  {}  {label:<18} {}", f.id, shown(&f.target.display()));
        if let Some(why) = why {
            println!("          {why}");
        }
    }
    if out.is_some() {
        println!("Remove with: {}", how_to_remove(&record.app.id));
    }
    Ok(())
}

/// A command that people paste. Any program can put a mark in the name of its key that a shell
/// takes for the end of the text, or for a command of its own.
fn how_to_remove(id: &str) -> String {
    let is_plain = |c: char| c.is_alphanumeric() || " {}-_.:".contains(c);
    match id.chars().all(is_plain) {
        true => format!("residue remove <report> <ids> --app \"{id}\""),
        false => "residue remove <report> <ids> --app <the app's id in the report>".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::how_to_remove;

    #[test]
    fn a_command_to_paste_has_no_marks_of_a_shell() {
        for id in [r"HKLM64:Orbit 2", "HKCU:{0A1B-2C}_is1", r"steam:Orbit.App"] {
            assert!(how_to_remove(id).ends_with(&format!("--app \"{id}\"")));
        }
        for id in [
            "a$(calc)",
            "a`calc`",
            "a\" & calc & \"",
            "a%PATH%",
            "a;b",
            "a'b",
            "a\nb",
        ] {
            assert!(how_to_remove(id).ends_with("report>"), "{id}");
        }
    }
}
