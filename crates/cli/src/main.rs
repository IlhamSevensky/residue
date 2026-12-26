//! `residue`: the command line for the Residue scanner (phase 1, read-only).

use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use residue_core::channel::Channel;
use residue_core::{EvidenceClass, Report};

#[derive(Parser)]
#[command(
    name = "residue",
    about = "Finds what old apps left behind on Windows. Read-only: nothing is changed."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Scan this PC and write a JSON report.
    Scan {
        /// Print the whole report as JSON instead of a summary.
        #[arg(long)]
        json: bool,
        /// Where to write the report. Default: %LOCALAPPDATA%\Residue\reports\scan-<time>.json (Residue Staging for staging builds)
        #[arg(long)]
        out: Option<PathBuf>,
    },
}

fn main() -> Result<()> {
    use clap::{CommandFactory, FromArgMatches};
    // Staging builds show their channel and commit, e.g. 0.1.0-staging+abc1234.
    let version: &'static str = Box::leak(residue_core::channel::version().into_boxed_str());
    let cli = Cli::from_arg_matches(&Cli::command().version(version).get_matches())?;
    match cli.command {
        Command::Scan { json, out } => scan(json, out),
    }
}

#[cfg(windows)]
fn run_scan() -> Result<Report> {
    let env = |n: &str| std::env::var(n).ok();
    let config = residue_scan::ScanConfig {
        roots: residue_winsys::protected_roots(&env),
        windows_dir: env("SystemRoot"),
    };
    Ok(residue_scan::scan(
        &residue_winsys::WindowsView::new(),
        &config,
    ))
}

#[cfg(not(windows))]
fn run_scan() -> Result<Report> {
    anyhow::bail!("Residue scans Windows only")
}

fn default_out() -> Result<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA").context("LOCALAPPDATA is not set")?;
    let stamp = residue_core::time::file_stamp(std::time::SystemTime::now());
    Ok(PathBuf::from(base)
        .join(Channel::current().data_dir_name())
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
        } else {
            f.class.label()
        };
        println!("{:<14} {}  {}", label, f.app_guess, f.target.display());
        for e in &f.evidence {
            println!("               - {}", e.detail);
        }
        if let Some(why) = &f.protected {
            println!("               - Left alone: {why}");
        }
    }
    let open = |c: EvidenceClass| {
        report
            .findings
            .iter()
            .filter(|f| f.class == c && f.protected.is_none())
            .count()
    };
    let protected = report
        .findings
        .iter()
        .filter(|f| f.protected.is_some())
        .count();
    println!();
    println!(
        "{} safe to remove, {} check first, {} your call, {} protected. Nothing was changed.",
        open(EvidenceClass::Proof),
        open(EvidenceClass::Strong),
        open(EvidenceClass::Weak),
        protected
    );
    println!("Report: {}", path.display());
    Ok(())
}
