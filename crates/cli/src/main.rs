//! `residue`: the command line for Residue.

#[cfg(windows)]
mod record;
#[cfg(windows)]
mod remove;
#[cfg(windows)]
mod uninstall;

use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use residue_core::channel::Channel;
use residue_core::{EvidenceClass, Report};

#[derive(Parser)]
#[command(
    name = "residue",
    about = "Finds files and settings left behind by removed Windows apps, and moves them to a quarantine they can be restored from."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Scan this PC and write a JSON report. Doesn't change anything.
    Scan {
        /// Print the whole report as JSON instead of a summary.
        #[arg(long)]
        json: bool,
        /// Where to write the report. Default: %LOCALAPPDATA%\Residue\reports\scan-<time>.json (Residue Staging for staging builds)
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Record what an installation adds to this PC.
    #[cfg(windows)]
    Record {
        /// The setup program or package. Leave it out to install in another way,
        /// such as with a game launcher.
        setup: Option<PathBuf>,
        /// Don't ask for administrator permission. Residue then only compares
        /// before and after, and can't tell which program made what.
        #[arg(long)]
        without_admin: bool,
        /// Finish a recording that was interrupted.
        #[arg(long, conflicts_with_all = ["setup", "discard"])]
        finish: bool,
        /// Forget a recording that was interrupted.
        #[arg(long, conflicts_with = "setup")]
        discard: bool,
        #[arg(long, hide = true, allow_hyphen_values = true)]
        args: Option<String>,
        #[arg(long, hide = true)]
        until_done: bool,
        #[arg(long, hide = true)]
        use_helper: bool,
    },
    /// List the recorded apps and what was recorded.
    #[cfg(windows)]
    Recordings,
    /// Delete the recording of an app. The app itself isn't changed.
    #[cfg(windows)]
    Forget {
        /// The id that `residue recordings` shows in brackets.
        id: String,
    },
    /// Move items from a scan report to quarantine.
    #[cfg(windows)]
    Remove {
        /// The JSON report the items are from.
        report: PathBuf,
        /// Item ids in that report, such as f-0003.
        #[arg(required = true)]
        ids: Vec<String>,
        /// The uninstalled app the report is about, for a report that
        /// `residue uninstall` or `residue leftovers` wrote.
        #[arg(long)]
        app: Option<String>,
        #[arg(long, hide = true)]
        use_helper: bool,
    },
    /// List the installed apps.
    #[cfg(windows)]
    Apps {
        #[arg(long)]
        json: bool,
    },
    /// Uninstall one app with its own uninstaller, then show what it left.
    #[cfg(windows)]
    Uninstall {
        /// Its id as `residue apps` lists it, or its exact name.
        app: String,
        /// Only show what belongs to the app. Doesn't change anything.
        #[arg(long)]
        show: bool,
        /// Don't start its uninstaller; only for an app whose uninstaller is
        /// missing or doesn't work.
        #[arg(long)]
        without_uninstaller: bool,
        /// Where to write the report about what it left.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Show again what an app that Residue uninstalled left.
    #[cfg(windows)]
    Leftovers {
        app: String,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// List what is in quarantine.
    #[cfg(windows)]
    Quarantine,
    /// Put a removal back where it was.
    #[cfg(windows)]
    Restore {
        /// The removal, as `residue quarantine` lists it.
        removal: String,
        /// Only these items, such as user:1.
        items: Vec<String>,
        #[arg(long, hide = true)]
        use_helper: bool,
    },
    /// Delete a removal permanently. It can't be restored after that.
    #[cfg(windows)]
    Delete {
        removal: String,
        #[arg(long, hide = true)]
        use_helper: bool,
    },
}

fn main() -> Result<()> {
    use clap::{CommandFactory, FromArgMatches};
    #[cfg(windows)]
    if let Some(code) = residue_removal::run_if_helper() {
        std::process::exit(code);
    }
    #[cfg(windows)]
    if let Some(code) = residue_record::run_if_recorder() {
        std::process::exit(code);
    }
    // Staging builds show their channel and commit, e.g. 0.1.0-staging+abc1234.
    let version: &'static str = Box::leak(residue_core::channel::version().into_boxed_str());
    let cli = Cli::from_arg_matches(&Cli::command().version(version).get_matches())?;
    match cli.command {
        Command::Scan { json, out } => scan(json, out),
        #[cfg(windows)]
        Command::Record { finish: true, .. } => record::finish(),
        #[cfg(windows)]
        Command::Record { discard: true, .. } => {
            residue_record::Recorder::discard_interrupted();
            Ok(())
        }
        #[cfg(windows)]
        Command::Record {
            setup,
            without_admin,
            args,
            until_done,
            use_helper,
            ..
        } => record::record(record::Options {
            setup,
            args,
            listen: match (without_admin, use_helper) {
                (true, _) => residue_record::Listen::No,
                (false, true) => residue_record::Listen::WithHelper,
                (false, false) => residue_record::Listen::Yes,
            },
            until_done,
        }),
        #[cfg(windows)]
        Command::Recordings => record::list(),
        #[cfg(windows)]
        Command::Forget { id } => record::forget(&id),
        #[cfg(windows)]
        Command::Remove {
            report,
            ids,
            app,
            use_helper,
        } => remove::remove(&report, &ids, app.as_deref(), use_helper),
        #[cfg(windows)]
        Command::Apps { json } => uninstall::list(json),
        #[cfg(windows)]
        Command::Uninstall {
            app,
            show,
            without_uninstaller,
            out,
        } => uninstall::uninstall(&app, show, without_uninstaller, out),
        #[cfg(windows)]
        Command::Leftovers { app, out } => uninstall::leftovers(&app, out),
        #[cfg(windows)]
        Command::Quarantine => remove::list(),
        #[cfg(windows)]
        Command::Restore {
            removal,
            items,
            use_helper,
        } => remove::restore(&removal, &items, use_helper),
        #[cfg(windows)]
        Command::Delete {
            removal,
            use_helper,
        } => remove::delete(&removal, use_helper),
    }
}

#[cfg(windows)]
fn run_scan() -> Result<Report> {
    use residue_core::history::OwnerHistory;
    let env = |n: &str| std::env::var(n).ok();
    // Owner history lives in Residue's own data folder; nothing else is written.
    let history_path = data_dir()?.join("history.json");
    let history = std::fs::read_to_string(&history_path)
        .map(|t| OwnerHistory::from_json(&t))
        .unwrap_or_default();
    let config = residue_scan::ScanConfig {
        roots: residue_winsys::protected_roots(&env),
        windows_dir: env("SystemRoot"),
        history,
        measure: None,
        recordings: residue_removal::recordings(),
    };
    let (mut report, history) =
        residue_scan::scan_with_history(&residue_winsys::WindowsView::new(), &config);
    residue_removal::Engine::new().mark_view_only(&mut report, None);
    std::fs::create_dir_all(data_dir()?)?;
    std::fs::write(&history_path, serde_json::to_string_pretty(&history)?)
        .with_context(|| format!("writing {}", history_path.display()))?;
    Ok(report)
}

#[cfg(not(windows))]
fn run_scan() -> Result<Report> {
    anyhow::bail!("Residue scans Windows only")
}

/// %LOCALAPPDATA%\Residue (or Residue Staging): reports and owner history.
fn data_dir() -> Result<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA").context("LOCALAPPDATA is not set")?;
    Ok(PathBuf::from(base).join(Channel::current().data_dir_name()))
}

fn default_out() -> Result<PathBuf> {
    let stamp = residue_core::time::file_stamp(std::time::SystemTime::now());
    Ok(data_dir()?
        .join("reports")
        .join(format!("scan-{stamp}.json")))
}

fn scan(json: bool, out: Option<PathBuf>) -> Result<()> {
    let report = run_scan()?;
    let text = serde_json::to_string_pretty(&report)?;
    let path = match out {
        Some(p) => p,
        None => default_out()?,
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    std::fs::write(&path, &text).with_context(|| format!("writing {}", path.display()))?;
    if json {
        println!("{text}");
        return Ok(());
    }
    println!(
        "{} {} · {}{}",
        Channel::current().app_name(),
        report.tool_version,
        report.machine.os,
        if report.machine.elevated {
            " · administrator"
        } else {
            ""
        }
    );
    for c in &report.coverage {
        let note = c
            .reason
            .as_deref()
            .map(|r| format!(" ({r})"))
            .unwrap_or_default();
        println!(
            "  {:<20} {:?}, {} items{}",
            c.source, c.status, c.items, note
        );
    }
    println!();
    if report.findings.is_empty() {
        println!("No leftovers found.");
    }
    for f in &report.findings {
        // A protected finding can never be selected, so it gets its own label.
        let label = if f.protected.is_some() {
            "Protected"
        } else if f.only_viewed() {
            "View only"
        } else {
            f.class.label()
        };
        println!("{:<14} {}  {}", label, f.app_guess, f.target.display());
        for e in &f.evidence {
            println!("               - {}", e.detail);
        }
        if let Some(why) = &f.protected {
            println!("               - Protected: {why}");
        } else if let Some(why) = &f.view_only {
            println!("               - View only: {why}");
        }
    }
    let open = |c: EvidenceClass| {
        report
            .findings
            .iter()
            .filter(|f| f.class == c && f.protected.is_none() && !f.only_viewed())
            .count()
    };
    let protected = report
        .findings
        .iter()
        .filter(|f| f.protected.is_some())
        .count();
    let viewed = report.findings.iter().filter(|f| f.only_viewed()).count();
    println!();
    println!(
        "{} safe to remove, {} likely leftovers, {} possible leftovers, {viewed} view only, {} protected.",
        open(EvidenceClass::Proof),
        open(EvidenceClass::Strong),
        open(EvidenceClass::Weak),
        protected
    );
    println!("Report: {}", path.display());
    Ok(())
}
