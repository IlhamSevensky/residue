//! Windows' dialogs for a file or folder, shown by a second Residue without an
//! administrator's rights. In such a dialog the person can open a folder or its menu, and
//! what those start is a setting that any of their programs can change.

use std::time::{Duration, Instant};

use residue_quarantine::OpError;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Threading::GetProcessId;
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::pipe::{running, Pipe};
use crate::rights::{let_go, suspended, Start};
use crate::Handle;

/// Marks a Residue that only shows a dialog for the Residue that started it.
const ASK_ARG: &str = "--ask-with-normal-rights";
/// How long the answer waits for the one who asked.
const HEARD: Duration = Duration::from_secs(10);

/// Has a second Residue answer `question` with the desktop's rights, while `owner` can't be
/// used. `None` when there are no such rights to step down to: then the caller may ask
/// itself. An empty answer when there is none.
pub fn ask(question: &str, owner: Option<isize>) -> Result<Option<String>, OpError> {
    let me = std::env::current_exe().map_err(crate::fsops::io)?;
    let me = me.to_string_lossy();
    let stamp = residue_core::time::nanos();
    let name = format!("residue-ask-{}-{stamp:x}", std::process::id());
    let hex = residue_core::release::hex(question.as_bytes());
    let line = format!("\"{me}\" {ASK_ARG} {name} x{hex}");
    let process = match suspended(&me, &line, &[], false)? {
        Start::AsWeAre => return Ok(None),
        Start::WantsAdmin => return Err(OpError::Io("Windows didn't show the dialog.".into())),
        Start::Waits(info) => {
            // SAFETY: a plain call. It lets the dialog come to the front.
            let _ = unsafe { AllowSetForegroundWindow(info.dwProcessId) };
            let_go(&info)
        }
    };
    let owner = owner.map(|h| HWND(h as _));
    let _closed = owner.map(Closed::new);
    Ok(Some(answer_of(&process, &name)))
}

/// A window that takes no input, until this goes.
struct Closed(HWND);

impl Closed {
    fn new(window: HWND) -> Self {
        // SAFETY: a window of this thread.
        let _ = unsafe { EnableWindow(window, false) };
        Closed(window)
    }
}

impl Drop for Closed {
    fn drop(&mut self) {
        // SAFETY: a window of this thread, or none any more.
        unsafe {
            let _ = EnableWindow(self.0, true);
            let _ = SetForegroundWindow(self.0);
        }
    }
}

fn answer_of(process: &Handle, name: &str) -> String {
    // SAFETY: a live process handle.
    let theirs = unsafe { GetProcessId(process.0) };
    let mut pipe: Option<Pipe> = None;
    loop {
        // Read first: what was said before the end still counts.
        let over = !running(process);
        if pipe.is_none() {
            let there = Pipe::connect(name).ok();
            // Any program can make one with this name.
            pipe = there.filter(|p| p.server().is_ok_and(|pid| pid == theirs));
        }
        match pipe.as_mut().map(Pipe::poll) {
            Some(Ok(Some(line))) => return line,
            Some(Err(_)) => return String::new(),
            _ if over => return String::new(),
            _ => {}
        }
        keep_drawing();
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Lets the windows of this thread draw themselves, as Windows' own dialogs do.
fn keep_drawing() {
    let mut m = MSG::default();
    // SAFETY: a live structure; each message goes to the window it is for.
    unsafe {
        while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
            if m.message == WM_QUIT {
                PostQuitMessage(m.wParam.0 as i32);
                return;
            }
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}

/// Does what [`ask`] started this program for. Call it first in `main` and end the program
/// with the returned code.
pub fn run_if_asking(show: impl FnOnce(&str) -> String) -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [flag, name, question] = args.as_slice() else {
        return None;
    };
    if flag != ASK_ARG {
        return None;
    }
    if residue_winsys::rights::was_asked_for() {
        return Some(1);
    }
    let hex = question.strip_prefix('x').unwrap_or_default();
    let question = residue_core::release::unhex(hex).unwrap_or_default();
    let question = String::from_utf8(question).unwrap_or_default();
    // There before the dialog, so that whoever asked finds it.
    let done = Pipe::offer(name).and_then(|offered| {
        let answer = show(&question);
        let until = Instant::now() + HEARD;
        offered.give(&answer, until)
    });
    Some(i32::from(done.is_err()))
}
