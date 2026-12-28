//! `residue record`, `recordings` and `forget`.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{bail, Result};
use residue_core::app::AppRecord;
use residue_core::names::clean_app_name;
use residue_core::shown::shown;
use residue_record::{recorded, recording::Output, Listen, Recorder, Step};

pub struct Options {
    pub setup: Option<PathBuf>,
    pub args: Option<String>,
    pub listen: Listen,
    pub until_done: bool,
}

fn show(r: &AppRecord) {
    println!(
        "{} {}  [{}]",
        clean_app_name(&r.app.name),
        shown(&r.app.version),
        shown(&r.app.id)
    );
    if r.installs.last().is_some_and(|n| n.automatic) {
        println!("  Recorded automatically");
    }
    for i in &r.items {
        println!("  {}", shown(&i.target.display()));
        for e in &i.evidence {
            println!("    - {}", e.detail);
        }
        if !i.used_by.is_empty() {
            println!("    - Also used by {}", i.used_by.join(", "));
        }
    }
    if !r.unconfirmed.is_empty() {
        println!("  Not confirmed:");
        for i in &r.unconfirmed {
            println!("  {}", shown(&i.target.display()));
        }
    }
    for n in &r.not_read {
        println!("  Note: {n}");
    }
}

fn show_output(out: &Output) {
    if out.records.is_empty() {
        println!("No new app was found, so nothing was saved.");
    }
    out.records.iter().for_each(show);
    if out.left_out > 0 {
        println!(
            "{} new items from other programs were left out.",
            out.left_out
        );
    }
}

pub fn record(o: Options) -> Result<()> {
    if Recorder::interrupted().is_some() {
        bail!("A recording was interrupted. Use `residue record --finish` or `residue record --discard` first.");
    }
    let step = |s: Step| match s {
        Step::Looking => println!("Looking at this PC…"),
        Step::AskingForAdmin => println!("Waiting for administrator permission…"),
        Step::StartingSetup => println!("Recording. Install the app now."),
        Step::Comparing => println!("Comparing…"),
    };
    let mut r = Recorder::begin(o.setup.as_deref(), o.args.as_deref(), o.listen, &step)?;
    if o.until_done {
        // The setup's children can start a moment after it ends.
        let mut quiet = 0;
        while quiet < 15 {
            std::thread::sleep(Duration::from_millis(200));
            quiet = if r.status().busy == Some(true) {
                0
            } else {
                quiet + 1
            };
        }
    } else {
        println!("Press Enter when the installation is finished.");
        std::io::stdin().read_line(&mut String::new())?;
    }
    show_output(&r.finish(&step)?);
    Ok(())
}

pub fn finish() -> Result<()> {
    if Recorder::interrupted().is_none() {
        bail!("There is no interrupted recording.");
    }
    show_output(&Recorder::finish_interrupted()?);
    Ok(())
}

pub fn list() -> Result<()> {
    // What the recorder wrote down since the last time.
    residue_record::pick_up();
    let all = recorded();
    if all.is_empty() {
        println!("No recorded apps.");
    }
    for (r, there) in all {
        show(&r);
        println!(
            "  {}",
            match there {
                Some(true) => "Installed",
                Some(false) => "No longer installed",
                None => "Can't tell whether it is installed",
            }
        );
    }
    Ok(())
}

pub fn forget(id: &str) -> Result<()> {
    residue_record::forget(id)?;
    println!("The recording was deleted. The app itself wasn't changed.");
    Ok(())
}
