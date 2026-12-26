//! One run of Residue's window: the only one of this person, and what it leaves for the
//! next one when it can't end by itself.

use std::sync::Mutex;
use std::time::Duration;

use residue_core::run::{last, report, Last, Run};
use residue_core::time::{file_stamp, Boot};
use residue_winops::life::Lock;
pub use residue_winops::life::{
    bring_forward, memory_left, message, on_session_end, Awake, Bell, Ending,
};

use crate::engine::data_dir;

struct Open {
    lock: Lock,
    run: Run,
}

static OPEN: Mutex<Option<Open>> = Mutex::new(None);

/// Runs `f` with this run, also after another thread broke while it held it.
fn with<T>(f: impl FnOnce(&mut Option<Open>) -> T) -> T {
    f(&mut OPEN.lock().unwrap_or_else(|e| e.into_inner()))
}

fn save(o: &mut Open) {
    if let Ok(text) = serde_json::to_string(&o.run) {
        o.lock.write(&text);
    }
}

/// Starts this run. `None` when Residue is open already. `after_another` when it was
/// just started by a window that is closing.
pub fn begin(after_another: bool) -> Option<Last> {
    let Some(path) = data_dir().map(|d| d.join("open.lock")) else {
        return Some(Last::Closed);
    };
    let patience = Duration::from_secs(if after_another { 15 } else { 1 });
    // A folder that can't be written to is no reason not to open.
    let (lock, text) = match Lock::take(&path, patience) {
        Ok(Some(taken)) => taken,
        Ok(None) => return None,
        Err(_) => return Some(Last::Closed),
    };
    let booted_at = residue_winsys::booted_at();
    let up_seconds = Some(residue_winsys::uptime());
    let now = Boot {
        at: &booted_at,
        up: up_seconds,
    };
    let before = last(&text, now);
    let mut open = Open {
        lock,
        run: Run {
            version: residue_core::channel::version(),
            booted_at,
            up_seconds,
            ..Default::default()
        },
    };
    save(&mut open);
    with(|o| *o = Some(open));
    Some(before)
}

/// Ends this run: the next one finds nothing to tell about.
pub fn end() {
    with(|o| {
        if let Some(mut open) = o.take() {
            open.lock.write("");
        }
    });
}

/// Writes down an error inside Residue. `place` is where in the source, `doing` what
/// the person had asked for.
pub fn broke(place: &str, message: &str, doing: &str) {
    let Some(dir) = data_dir().map(|d| d.join("reports")) else {
        return;
    };
    let text = report(
        &residue_core::channel::version(),
        &residue_winsys::windows_version(),
        place,
        message,
        doing,
    );
    let stamp = file_stamp(std::time::SystemTime::now());
    let path = dir.join(format!("error-{stamp}.txt"));
    let written = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, text));
    if written.is_ok() {
        with(|o| {
            if let Some(open) = o {
                open.run.report = Some(path.to_string_lossy().into_owned());
                save(open);
            }
        });
    }
}

/// Forgets the error of this run, because the window lived on and told about it.
pub fn told() -> Option<String> {
    with(|o| {
        let open = o.as_mut()?;
        let path = open.run.report.take();
        save(open);
        path
    })
}
