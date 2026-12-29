//! `residue remove`, `quarantine`, `restore` and `delete`: the same removal as
//! the app's, for scripts, tests and when the app itself won't start.

use std::path::Path;

use anyhow::{bail, Context, Result};
use residue_core::shown::shown;
use residue_core::Report;
use residue_removal::*;

struct Print;

impl Watch for Print {
    fn phase(&self, p: Phase) {
        eprintln!(
            "{}",
            match p {
                Phase::Checking => "Checking the selected items again...",
                Phase::AskingForAdmin => "Waiting for administrator permission...",
                Phase::Working => "Working...",
            }
        );
    }
}

fn engine(use_helper: bool) -> Engine {
    let e = Engine::new();
    if use_helper {
        e.always_ask()
    } else {
        e
    }
}

/// Any program can change a report after the scan, and an id doesn't show what it stands
/// for now. So a person who types the command sees it first. A script vouches for its own.
fn agreed(picked: &[Picked]) -> Result<bool> {
    use std::io::{stdin, stdout, IsTerminal};
    if !stdin().is_terminal() || !stdout().is_terminal() {
        return Ok(true);
    }
    println!("This moves to quarantine:");
    for p in picked {
        println!("  {}", shown(&p.target.display()));
    }
    println!("Type y and press Enter to go on.");
    let mut said = String::new();
    stdin().read_line(&mut said)?;
    Ok(said.trim().eq_ignore_ascii_case("y"))
}

pub fn remove(
    report: &Path,
    ids: &[String],
    app: Option<&str>,
    only_cache: bool,
    use_helper: bool,
) -> Result<()> {
    let text = std::fs::read(report).with_context(|| format!("reading {}", report.display()))?;
    let report: Report = serde_json::from_slice(&text).context("not a Residue scan report")?;
    let engine = engine(use_helper);
    let record = app
        .map(|id| {
            Uninstaller::new()
                .and_then(|u| u.records().load(id))
                .with_context(|| format!("Residue has no record of {id}"))
        })
        .transpose()?;
    let mut picked = Vec::new();
    let mut skipped = 0;
    for id in ids {
        let Some(f) = report.findings.iter().find(|f| f.id == *id) else {
            bail!("no item {id} in this report");
        };
        if let Some(why) = engine.blocked_for(f, record.as_ref()) {
            println!("Skipped  {}: {why}", shown(&f.target.display()));
            skipped += 1;
            continue;
        }
        if !only_cache {
            picked.push(Picked::from(f));
            continue;
        }
        let caches = Picked::caches_of(f);
        if caches.is_empty() {
            println!(
                "Skipped  {}: no cache was found in it",
                shown(&f.target.display())
            );
            skipped += 1;
        }
        picked.extend(caches);
    }
    if picked.is_empty() {
        bail!("nothing to move; {skipped} skipped");
    }
    if !agreed(&picked)? {
        println!("Nothing was moved.");
        return Ok(());
    }
    let out = engine.remove_for(record.as_ref(), picked, &Print);
    skipped += out.refused.len();
    for (p, why) in &out.refused {
        println!("Skipped  {}: {why}", shown(&p.target.display()));
    }
    for i in out.records.iter().flat_map(|m| &m.items) {
        if i.state.held() {
            println!("Moved    {}", shown(&i.target.display()));
        } else {
            skipped += 1;
            println!(
                "Skipped  {}: {}",
                shown(&i.target.display()),
                i.note.as_deref().unwrap_or_default()
            );
        }
    }
    if out.records.iter().any(|m| m.held().next().is_some()) {
        println!("In quarantine as {}", out.group);
    }
    if skipped > 0 {
        bail!("{skipped} skipped");
    }
    Ok(())
}

pub fn list() -> Result<()> {
    let all = Engine::new().list();
    if all.is_empty() {
        println!("Quarantine is empty.");
    }
    for e in all {
        match e {
            Entry::Removal(r) => {
                let note = if r.interrupted() {
                    " (interrupted)"
                } else {
                    ""
                };
                println!("{}  {}{note}", r.group, r.created_at);
                for (scope, i) in r.held() {
                    println!("  {}:{}  {}", name(scope), i.n, shown(&i.target.display()));
                }
            }
            Entry::Damaged {
                scope,
                batch,
                folder,
                why,
                ..
            } => println!("{}:{batch}  {why} {}", name(scope), folder.display()),
        }
    }
    Ok(())
}

fn name(s: Scope) -> &'static str {
    match s {
        Scope::User => "user",
        Scope::Machine => "machine",
    }
}

fn find(engine: &Engine, group: &str) -> Result<Removal> {
    engine
        .list()
        .into_iter()
        .find_map(|e| match e {
            Entry::Removal(r) if r.group == group => Some(r),
            _ => None,
        })
        .with_context(|| format!("no removal {group} in quarantine"))
}

pub fn restore(group: &str, items: &[String], use_helper: bool) -> Result<()> {
    let engine = engine(use_helper);
    let removal = find(&engine, group)?;
    let which = items
        .iter()
        .map(|i| match i.split_once(':') {
            Some(("user", n)) => Ok((Scope::User, n.parse()?)),
            Some(("machine", n)) => Ok((Scope::Machine, n.parse()?)),
            _ => bail!("items look like user:1 or machine:2"),
        })
        .collect::<Result<Vec<(Scope, u32)>>>()?;
    let which = (!which.is_empty()).then_some(which);
    let problems = engine.restore(&removal, which.as_deref(), &Print);
    for p in &problems {
        let item = removal
            .records
            .iter()
            .filter(|m| m.scope == p.scope)
            .flat_map(|m| &m.items)
            .find(|i| Some(i.n) == p.n)
            .map(|i| i.target.display())
            .unwrap_or_else(|| "Some items".into());
        println!("Not restored  {}: {}", shown(&item), p.why);
    }
    if !problems.is_empty() {
        bail!("{} not restored", problems.len());
    }
    println!("Restored.");
    Ok(())
}

pub fn delete(group: &str, use_helper: bool) -> Result<()> {
    let engine = engine(use_helper);
    let removal = find(&engine, group)?;
    engine.delete(&removal, &Print)?;
    println!("Deleted permanently.");
    Ok(())
}
