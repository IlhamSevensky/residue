//! Recording an installation: what the buttons of `ui/record.slint` do.
//!
//! The recording itself lives on a thread of its own; the window only hears
//! from it.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

use residue_core::app::{AppRecord, RecordItem};
use residue_core::names::clean_app_name;
use residue_core::EvidenceKind;
use residue_record::recording::Output;
use residue_record::{Status, Step};
use residue_removal::OpError;
use residue_scan::summary::initials;
use residue_text::{bytes as size_of, show, tr, trn};
use slint::{ComponentHandle, Weak};

use crate::removal::{kind_of, when};
use crate::results::tint;
use crate::tape::{self, Tape};
use crate::ui::{list, place, said};
use crate::{automatic, life, win, MainWindow, Rec, RecordedApp, RecordedItem, Screen};

/// How often the window hears how the recording goes.
const TICK: Duration = Duration::from_millis(400);

enum Say {
    Finish,
    Discard,
}

#[derive(Default)]
struct State {
    list: Vec<(AppRecord, Option<bool>)>,
    /// The apps that were recorded since the last look at this screen.
    fresh: HashSet<String>,
    /// The app whose items are shown.
    shown: Option<String>,
    /// The main app of the last recording.
    last: Option<String>,
    /// The last recording, as its screen shows it.
    result: Option<Output>,
    /// What is recorded, to ask again after a no.
    setup: Option<PathBuf>,
    tape: Option<Sender<Say>>,
    /// Close the window when the recording has ended.
    leave: bool,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

/// Whether a recording is getting ready, running or ending.
pub fn is_on() -> bool {
    with(|s| s.tape.is_some())
}

fn rec(app: &MainWindow) -> Rec<'_> {
    app.global::<Rec>()
}

pub fn say(app: &MainWindow, text: impl AsRef<str>) {
    rec(app).set_notice(text.as_ref().into());
}

fn title(r: &AppRecord) -> String {
    let name = clean_app_name(&r.app.name);
    format!("{name} {}", r.app.version).trim().to_string()
}

fn note_of(r: &AppRecord) -> String {
    match r.installs.last() {
        Some(n) if n.complete => String::new(),
        _ if r.not_read.is_empty() => String::new(),
        _ => r
            .not_read
            .iter()
            .map(|w| format!("{}.", show(w)))
            .collect::<Vec<_>>()
            .join(" "),
    }
}

fn card(r: &AppRecord, there: Option<bool>) -> RecordedApp {
    let at = r.installs.last().map_or(&r.recorded_at, |n| &n.finished_at);
    let more = match r.installs.len() {
        0 | 1 => String::new(),
        n => format!(" · {}", trn!(n, "{n} recording", "{n} recordings")),
    };
    let own = r.installs.last().is_some_and(|n| n.automatic);
    let at = lower_today(&when(at));
    let at = if own {
        tr!("Recorded automatically {0}", at)
    } else {
        tr!("Recorded {0}", at)
    };
    RecordedApp {
        title: title(r).into(),
        ini: initials(&r.app.name).into(),
        tint: tint(&clean_app_name(&r.app.name)),
        when: format!("{at}{more}").into(),
        count: trn!(r.items.len(), "{n} item", "{n} items").into(),
        note: note_of(r).into(),
        state: match there {
            Some(true) => 0,
            Some(false) => 1,
            None => 2,
        },
        fresh: with(|s| s.fresh.contains(&r.app.id)),
    }
}

fn lower_today(s: &str) -> String {
    s.replacen(&tr!("Today"), &tr!("today"), 1)
}

fn show_list(app: &MainWindow, mut all: Vec<(AppRecord, Option<bool>)>) {
    let looks = app.get_screen() == Screen::Record && rec(app).get_view() == 0;
    for (r, _) in all.iter_mut().filter(|(r, _)| r.unseen) {
        with(|s| s.fresh.insert(r.app.id.clone()));
        if looks {
            r.unseen = false;
            tape::seen(&r.app.id);
        }
    }
    let ids: HashSet<&String> = all.iter().map(|(r, _)| &r.app.id).collect();
    let fresh = with(|s| {
        s.fresh.retain(|id| ids.contains(id));
        s.fresh.len()
    });
    rec(app).set_fresh(fresh as i32);
    let cards = all.iter().map(|(r, there)| card(r, *there));
    rec(app).set_apps(list(cards));
    with(|s| s.list = all);
}

fn show_unfinished(app: &MainWindow) {
    // The one that runs right now is on disk too.
    let text = match tape::unfinished().filter(|_| !is_on()) {
        None => String::new(),
        Some(u) => {
            let what = u.setup.unwrap_or_else(|| tr!("An installation"));
            let at = lower_today(&when(&u.started_at));
            tr!(
                "{0}, started {1}. Finish it once the app is installed.",
                what,
                at
            )
        }
    };
    rec(app).set_unfinished(text.into());
}

/// Reads the recorded apps on a thread, since seeing which are still installed
/// can take a second.
pub fn refresh(app: &MainWindow) {
    show_unfinished(app);
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let list = tape::recorded();
        let _ = weak.upgrade_in_event_loop(move |app| show_list(&app, list));
    });
}

fn step_text(s: Step) -> String {
    match s {
        Step::Looking => tr!("Looking at this PC…"),
        Step::AskingForAdmin => tr!("Waiting for administrator permission…"),
        Step::StartingSetup => tr!("Starting the setup…"),
        Step::Comparing => tr!("Comparing…"),
    }
}

fn start(app: &MainWindow, setup: Option<PathBuf>, listen: bool) {
    if is_on() {
        return;
    }
    let (tx, rx) = channel();
    let name = setup
        .as_deref()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    with(|s| {
        s.setup = setup.clone();
        s.tape = Some(tx);
        s.leave = false;
    });
    let r = rec(app);
    r.set_step(step_text(Step::Looking).into());
    r.set_setup(name.into());
    r.set_busy(0);
    r.set_found(0);
    r.set_listening(false);
    r.set_ending(false);
    r.set_unfinished("".into());
    say(app, "");
    r.set_view(1);
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let _awake = life::stay_awake();
        if life::guard("recording", || run(&weak, setup, listen, &rx)).is_some() {
            return;
        }
        let _ = weak.upgrade_in_event_loop(|app| {
            with(|s| s.tape = None);
            rec(&app).set_ending(false);
            rec(&app).set_view(0);
            show_unfinished(&app);
            life::tell(
                &app,
                tr!("The recording stopped. What was written down until then is kept."),
            );
        });
    });
}

/// The recording from its start to its end, on its own thread.
fn run(weak: &Weak<MainWindow>, setup: Option<PathBuf>, listen: bool, orders: &Receiver<Say>) {
    let step = |s: Step| {
        let _ = weak.upgrade_in_event_loop(move |app| rec(&app).set_step(step_text(s).into()));
    };
    let mut tape = match Tape::begin(setup.as_deref(), listen, &step) {
        Ok(t) => t,
        Err(e) => {
            let _ = weak.upgrade_in_event_loop(move |app| not_started(&app, listen, e));
            return;
        }
    };
    let _ = weak.upgrade_in_event_loop(|app| rec(&app).set_view(2));
    let finish = loop {
        let now = tape.status();
        let _ = weak.upgrade_in_event_loop(move |app| show_status(&app, &now));
        match orders.recv_timeout(TICK) {
            Ok(Say::Finish) => break true,
            Ok(Say::Discard) => break false,
            // The window is gone: nothing more to show, and what was written down
            // can be finished the next time.
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {}
        }
    };
    let result = if finish {
        Some(tape.finish(&step))
    } else {
        tape.discard();
        None
    };
    let list = tape::recorded();
    let _ = weak.upgrade_in_event_loop(move |app| ended(&app, result, list));
}

fn show_status(app: &MainWindow, now: &Status) {
    let r = rec(app);
    r.set_found(now.found as i32);
    r.set_listening(now.listening);
    r.set_busy(match now.busy {
        None => 0,
        Some(true) => 1,
        Some(false) => 2,
    });
}

fn not_started(app: &MainWindow, listen: bool, e: OpError) {
    with(|s| s.tape = None);
    let r = rec(app);
    r.set_view(0);
    if listen && e == OpError::AccessDenied {
        r.set_no_permission_open(true);
        app.set_screen(Screen::Record);
    } else {
        say(
            app,
            format!("{} {}", tr!("The recording didn't start."), said(&e)),
        );
    }
    show_unfinished(app);
    leave_if_asked(app);
}

fn leave_if_asked(app: &MainWindow) {
    if with(|s| s.leave) {
        let _ = app.hide();
        let _ = slint::quit_event_loop();
    }
}

fn ended(
    app: &MainWindow,
    result: Option<Result<Output, OpError>>,
    all: Vec<(AppRecord, Option<bool>)>,
) {
    with(|s| s.tape = None);
    show_list(app, all);
    let r = rec(app);
    r.set_ending(false);
    match result {
        None => {
            r.set_view(0);
            say(
                app,
                tr!("Recording discarded. What you installed wasn't changed."),
            );
        }
        Some(Err(e)) => {
            r.set_view(0);
            say(
                app,
                format!("{} {}", tr!("The recording couldn't be saved."), said(&e)),
            );
        }
        Some(Ok(out)) => {
            show_result(app, &out);
            r.set_view(3);
            with(|s| {
                s.last = out.records.first().map(|r| r.app.id.clone());
                s.result = Some(out);
            });
        }
    }
    show_unfinished(app);
    leave_if_asked(app);
}

fn show_result(app: &MainWindow, out: &Output) {
    let r = rec(app);
    let left_out = match out.left_out {
        0 => String::new(),
        n => trn!(
            n,
            "{n} new item from other programs was left out.",
            "{n} new items from other programs were left out."
        ),
    };
    let Some(main) = out.records.first() else {
        r.set_has_result(false);
        r.set_result_big(tr!("No new app").into());
        r.set_result_text(
            format!(
                "{} {left_out}",
                tr!("Residue didn't see an app being installed, so nothing was saved.")
            )
            .trim()
            .into(),
        );
        r.set_result_note("".into());
        r.set_unsure_title("".into());
        return;
    };
    let bytes: u64 = main
        .items
        .iter()
        .filter_map(|i| i.contents.as_ref())
        .map(|c| c.bytes)
        .sum();
    let added = if bytes > 0 {
        tr!("{0} added {1} to this PC.", title(main), size_of(bytes))
    } else {
        tr!("Residue knows what {0} added to this PC.", title(main))
    };
    r.set_has_result(true);
    r.set_result_big(trn!(main.items.len(), "{n} item", "{n} items").into());
    r.set_result_text(format!("{added} {left_out}").trim().into());
    let n = main.unconfirmed.len();
    r.set_unsure_title(if n == 0 {
        "".into()
    } else {
        tr!("{0} not confirmed", trn!(n, "{n} item", "{n} items")).into()
    });
    r.set_unsure_text(
        trn!(
            n,
            "Residue couldn't see which program created it, so it isn't treated as part of {0}.",
            "Residue couldn't see which program created them, so they aren't treated as part of {0}.",
            clean_app_name(&main.app.name)
        )
        .into(),
    );
    let others: Vec<String> = out.records.iter().skip(1).map(title).collect();
    let mut note = note_of(main);
    if !others.is_empty() {
        note = format!("{} {note}", tr!("Also recorded: {0}.", others.join(", ")));
    }
    r.set_result_note(note.trim().into());
}

/// Writes every text of these screens again, in the language of now.
pub fn say_again(app: &MainWindow) {
    say(app, "");
    show_unfinished(app);
    let all = with(|s| std::mem::take(&mut s.list));
    show_list(app, all);
    let result = with(|s| s.result.take());
    if let Some(out) = result {
        show_result(app, &out);
        with(|s| s.result = Some(out));
    }
}

fn row(i: &RecordItem) -> RecordedItem {
    // Being the app's own line says more than having been created.
    let best = i
        .evidence
        .iter()
        .find(|e| e.kind == EvidenceKind::UninstallEntry)
        .or(i.evidence.last());
    let mut why = best.map(|e| show(&e.detail)).unwrap_or_default();
    if !i.used_by.is_empty() {
        why = format!("{why}. {}", tr!("Also used by {0}", i.used_by.join(", ")));
    }
    RecordedItem {
        kind: show(kind_of(&i.target)).into(),
        path: place(&i.target).into(),
        why: why.into(),
        size: i
            .contents
            .as_ref()
            .filter(|c| c.bytes > 0)
            .map(|c| size_of(c.bytes))
            .unwrap_or_default()
            .into(),
    }
}

fn view(app: &MainWindow, id: Option<String>) {
    let found = with(|s| {
        let hit = s.list.iter().find(|(r, _)| Some(&r.app.id) == id.as_ref());
        hit.cloned()
    });
    let Some((r, there)) = found else { return };
    let ui = rec(app);
    let mut head = card(&r, there);
    head.note = "".into();
    ui.set_item_app(head);
    ui.set_item_notes(note_of(&r).into());
    ui.set_items(list(r.items.iter().map(row)));
    ui.set_unsure(list(r.unconfirmed.iter().map(row)));
    with(|s| s.shown = id);
    ui.set_items_open(true);
}

fn order(what: Say) {
    with(|s| {
        if let Some(t) = &s.tape {
            let _ = t.send(what);
        }
    });
}

/// Whether the window has to stay: a recording would end with it, so that is asked
/// first.
pub fn keeps_open(app: &MainWindow) -> bool {
    if is_on() {
        rec(app).set_leaving_open(true);
    }
    is_on()
}

/// Shows the Record screen when something is being recorded.
pub fn show_if_on(app: &MainWindow) -> bool {
    if is_on() {
        app.set_screen(Screen::Record);
    }
    is_on()
}

/// Connects the buttons of the Record screen.
pub fn connect(app: &MainWindow) {
    let r = rec(app);
    on!(app, app.on_show_record, |app| {
        if app.get_screen() == Screen::Scanning || crate::removal::is_busy() {
            return;
        }
        if !is_on() && app.get_screen() != Screen::Record {
            rec(app).set_view(0);
            say(app, "");
            refresh(app);
        }
        app.set_screen(Screen::Record);
        automatic::look(app);
    });
    on!(app, r.on_choose_setup, |app| {
        match win::Ask::setup_file().show(app) {
            Ok(Some(p)) => start(app, Some(p), true),
            Ok(None) => {}
            Err(e) => say(app, e),
        }
    });
    on!(app, r.on_other_way, |app| start(app, None, true));
    on!(app, r.on_ask_again, |app| {
        let setup = with(|s| s.setup.clone());
        start(app, setup, true)
    });
    on!(app, r.on_record_anyway, |app| {
        let setup = with(|s| s.setup.clone());
        start(app, setup, false)
    });
    on!(app, r.on_finish, |app| {
        rec(app).set_ending(true);
        rec(app).set_step(step_text(Step::Comparing).into());
        order(Say::Finish)
    });
    on!(app, r.on_discard, |app| {
        rec(app).set_ending(true);
        rec(app).set_step(tr!("Discarding…").into());
        order(Say::Discard)
    });
    on!(app, r.on_view_items, |app, i| {
        let id = with(|s| s.list.get(i as usize).map(|(r, _)| r.app.id.clone()));
        view(app, id)
    });
    on!(app, r.on_view_result, |app| view(
        app,
        with(|s| s.last.clone())
    ));
    on!(app, r.on_delete_recording, |app| {
        let Some(id) = with(|s| s.shown.take()) else {
            return;
        };
        match tape::forget(&id) {
            Ok(()) => say(app, tr!("Recording deleted. The app wasn't changed.")),
            Err(e) => say(
                app,
                format!("{} {}", tr!("Couldn't delete the recording."), said(&e)),
            ),
        }
        rec(app).set_view(0);
        refresh(app);
    });
    on!(app, r.on_finish_unfinished, |app| {
        if is_on() {
            return;
        }
        // Nobody can stop it, but it counts as a recording until it is saved.
        let (tx, _) = channel();
        with(|s| s.tape = Some(tx));
        let r = rec(app);
        r.set_unfinished("".into());
        r.set_step(step_text(Step::Comparing).into());
        r.set_view(1);
        say(app, "");
        let weak = app.as_weak();
        std::thread::spawn(move || {
            let result = life::guard("recording", tape::finish_unfinished)
                .unwrap_or_else(|| Err(life::broken()));
            let list = tape::recorded();
            let _ = weak.upgrade_in_event_loop(move |app| ended(&app, Some(result), list));
        });
    });
    on!(app, r.on_discard_unfinished, |app| {
        tape::discard_unfinished();
        say(
            app,
            tr!("Recording discarded. What you installed wasn't changed."),
        );
        show_unfinished(app);
    });
    on!(app, r.on_leave, |app, finish| {
        with(|s| s.leave = !finish);
        rec(app).set_ending(true);
        if finish {
            rec(app).set_step(step_text(Step::Comparing).into());
        }
        app.set_screen(Screen::Record);
        order(if finish { Say::Finish } else { Say::Discard })
    });
    on!(app, r.on_left, |app| {
        // Only what was really shown counts as seen.
        let seen = |r: &AppRecord| !r.unseen;
        with(|s| {
            let State { list, fresh, .. } = s;
            fresh.retain(|id| list.iter().any(|(r, _)| r.app.id == *id && !seen(r)));
        });
        rec(app).set_fresh(with(|s| s.fresh.len()) as i32);
    });
    on!(app, r.on_run_as_admin, |app| app.invoke_run_as_admin());
    // An interrupted recording is worth a word at once, not only on this screen, and so
    // are apps that were recorded since the last time.
    refresh(app);
}
