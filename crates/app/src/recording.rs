//! Recording an installation: what the buttons of `ui/record.slint` do.
//!
//! The recording itself lives on a thread of its own; the window only hears
//! from it.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

use residue_core::app::{AppRecord, RecordItem};
use residue_core::names::clean_app_name;
use residue_core::EvidenceKind;
use residue_record::recording::Output;
use residue_record::{Status, Step};
use residue_removal::OpError;
use residue_scan::summary::{format_size, initials};
use slint::{ComponentHandle, ModelRc, VecModel, Weak};

use crate::removal::{kind_of, when};
use crate::results::{plural, tint};
use crate::tape::{self, Tape};
use crate::{life, win, MainWindow, Rec, RecordedApp, RecordedItem};

/// The Record screen's number in the window.
const SCREEN: i32 = 20;
/// How often the window hears how the recording goes.
const TICK: Duration = Duration::from_millis(400);

enum Say {
    Finish,
    Discard,
}

#[derive(Default)]
struct State {
    list: Vec<(AppRecord, Option<bool>)>,
    /// The app whose items are shown.
    shown: Option<String>,
    /// The main app of the last recording.
    last: Option<String>,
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

fn say(app: &MainWindow, text: impl AsRef<str>) {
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
        _ => format!("{}.", r.not_read.join(". ")),
    }
}

fn card(r: &AppRecord, there: Option<bool>) -> RecordedApp {
    let at = r.installs.last().map_or(&r.recorded_at, |n| &n.finished_at);
    let more = match r.installs.len() {
        0 | 1 => String::new(),
        n => format!(" · {n} recordings"),
    };
    RecordedApp {
        title: title(r).into(),
        ini: initials(&r.app.name).into(),
        tint: tint(&clean_app_name(&r.app.name)),
        when: format!("Recorded {}{more}", lower_today(&when(at))).into(),
        count: plural(r.items.len(), "item", "items").into(),
        note: note_of(r).into(),
        state: match there {
            Some(true) => 0,
            Some(false) => 1,
            None => 2,
        },
    }
}

fn lower_today(s: &str) -> String {
    s.replacen("Today", "today", 1)
}

fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

fn show_list(app: &MainWindow, list: Vec<(AppRecord, Option<bool>)>) {
    let cards = list.iter().map(|(r, there)| card(r, *there)).collect();
    rec(app).set_apps(model(cards));
    with(|s| s.list = list);
}

fn show_unfinished(app: &MainWindow) {
    // The one that runs right now is on disk too.
    let text = match tape::unfinished().filter(|_| !is_on()) {
        None => String::new(),
        Some(u) => {
            let what = u.setup.unwrap_or_else(|| "An installation".into());
            let at = lower_today(&when(&u.started_at));
            format!("{what}, started {at}. Finish it once the app is installed.")
        }
    };
    rec(app).set_unfinished(text.into());
}

/// Reads the recorded apps on a thread, since seeing which are still installed
/// can take a second.
fn refresh(app: &MainWindow) {
    show_unfinished(app);
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let list = tape::recorded();
        let _ = weak.upgrade_in_event_loop(move |app| show_list(&app, list));
    });
}

fn step_text(s: Step) -> &'static str {
    match s {
        Step::Looking => "Looking at this PC…",
        Step::AskingForAdmin => "Waiting for administrator permission…",
        Step::StartingSetup => "Starting the setup…",
        Step::Comparing => "Comparing…",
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
                "The recording stopped. What was written down until then is kept.",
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
        app.set_screen(SCREEN);
    } else {
        say(app, format!("The recording didn't start. {e}"));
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
    list: Vec<(AppRecord, Option<bool>)>,
) {
    with(|s| s.tape = None);
    show_list(app, list);
    let r = rec(app);
    r.set_ending(false);
    match result {
        None => {
            r.set_view(0);
            say(
                app,
                "Recording discarded. What you installed wasn't changed.",
            );
        }
        Some(Err(e)) => {
            r.set_view(0);
            say(app, format!("The recording couldn't be saved. {e}"));
        }
        Some(Ok(out)) => show_result(app, &out),
    }
    show_unfinished(app);
    leave_if_asked(app);
}

fn show_result(app: &MainWindow, out: &Output) {
    let r = rec(app);
    let left_out = match out.left_out {
        0 => String::new(),
        n => format!(
            " {} from other programs {} left out.",
            plural(n, "new item", "new items"),
            if n == 1 { "was" } else { "were" }
        ),
    };
    let Some(main) = out.records.first() else {
        r.set_has_result(false);
        r.set_result_big("No new app".into());
        r.set_result_text(
            format!("Residue didn't see an app being installed, so nothing was saved.{left_out}")
                .into(),
        );
        r.set_result_note("".into());
        r.set_unsure_title("".into());
        with(|s| s.last = None);
        r.set_view(3);
        return;
    };
    let bytes: u64 = main
        .items
        .iter()
        .filter_map(|i| i.contents.as_ref())
        .map(|c| c.bytes)
        .sum();
    let added = if bytes > 0 {
        format!("{} added {} to this PC.", title(main), format_size(bytes))
    } else {
        format!("Residue knows what {} added to this PC.", title(main))
    };
    r.set_has_result(true);
    r.set_result_big(plural(main.items.len(), "item", "items").into());
    r.set_result_text(format!("{added}{left_out}").into());
    let n = main.unconfirmed.len();
    r.set_unsure_title(if n == 0 {
        "".into()
    } else {
        format!("{} not confirmed", plural(n, "item", "items")).into()
    });
    r.set_unsure_text(
        format!(
            "Residue couldn't see which program created {}, so {} treated as part of {}.",
            if n == 1 { "it" } else { "them" },
            if n == 1 { "it isn't" } else { "they aren't" },
            clean_app_name(&main.app.name)
        )
        .into(),
    );
    let others: Vec<String> = out.records.iter().skip(1).map(title).collect();
    let mut note = note_of(main);
    if !others.is_empty() {
        note = format!("Also recorded: {}. {note}", others.join(", "));
    }
    r.set_result_note(note.trim().into());
    with(|s| s.last = Some(main.app.id.clone()));
    r.set_view(3);
}

fn row(i: &RecordItem) -> RecordedItem {
    // Being the app's own line says more than having been created.
    let best = i
        .evidence
        .iter()
        .find(|e| e.kind == EvidenceKind::UninstallEntry)
        .or(i.evidence.last());
    let mut why = best.map(|e| e.detail.clone()).unwrap_or_default();
    if !i.used_by.is_empty() {
        why.push_str(&format!(". Also used by {}", i.used_by.join(", ")));
    }
    RecordedItem {
        kind: kind_of(&i.target).into(),
        path: i.target.display().into(),
        why: why.into(),
        size: i
            .contents
            .as_ref()
            .filter(|c| c.bytes > 0)
            .map(|c| format_size(c.bytes))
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
    ui.set_items(model(r.items.iter().map(row).collect()));
    ui.set_unsure(model(r.unconfirmed.iter().map(row).collect()));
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
        app.set_screen(SCREEN);
    }
    is_on()
}

/// Connects the buttons of the Record screen.
pub fn connect(app: &MainWindow) {
    macro_rules! on {
        ($obj:expr, $set:ident, |$app:ident $(, $arg:ident)*| $body:expr) => {{
            let weak = app.as_weak();
            $obj.$set(move |$($arg),*| {
                if let Some($app) = weak.upgrade() {
                    let $app = &$app;
                    $body;
                }
            });
        }};
    }
    let r = rec(app);
    on!(app, on_show_record, |app| {
        if app.get_screen() == 1 || crate::removal::is_busy() {
            return;
        }
        if !is_on() && app.get_screen() != SCREEN {
            rec(app).set_view(0);
            say(app, "");
            refresh(app);
        }
        app.set_screen(SCREEN);
    });
    on!(r, on_choose_setup, |app| {
        if let Some(p) = win::ask_setup_file(app) {
            start(app, Some(p), true);
        }
    });
    on!(r, on_other_way, |app| start(app, None, true));
    on!(r, on_ask_again, |app| {
        let setup = with(|s| s.setup.clone());
        start(app, setup, true)
    });
    on!(r, on_record_anyway, |app| {
        let setup = with(|s| s.setup.clone());
        start(app, setup, false)
    });
    on!(r, on_finish, |app| {
        rec(app).set_ending(true);
        rec(app).set_step(step_text(Step::Comparing).into());
        order(Say::Finish)
    });
    on!(r, on_discard, |app| {
        rec(app).set_ending(true);
        rec(app).set_step("Discarding…".into());
        order(Say::Discard)
    });
    on!(r, on_view_items, |app, i| {
        let id = with(|s| s.list.get(i as usize).map(|(r, _)| r.app.id.clone()));
        view(app, id)
    });
    on!(r, on_view_result, |app| view(app, with(|s| s.last.clone())));
    on!(r, on_delete_recording, |app| {
        let Some(id) = with(|s| s.shown.take()) else {
            return;
        };
        match tape::forget(&id) {
            Ok(()) => say(app, "Recording deleted. The app wasn't changed."),
            Err(e) => say(app, format!("Couldn't delete the recording. {e}")),
        }
        rec(app).set_view(0);
        refresh(app);
    });
    on!(r, on_finish_unfinished, |app| {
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
    on!(r, on_discard_unfinished, |app| {
        tape::discard_unfinished();
        say(
            app,
            "Recording discarded. What you installed wasn't changed.",
        );
        show_unfinished(app);
    });
    on!(r, on_leave, |app, finish| {
        with(|s| s.leave = !finish);
        rec(app).set_ending(true);
        if finish {
            rec(app).set_step(step_text(Step::Comparing).into());
        }
        app.set_screen(SCREEN);
        order(if finish { Say::Finish } else { Say::Discard })
    });
    // An interrupted recording is worth a word at once, not only on this screen.
    show_unfinished(app);
}
