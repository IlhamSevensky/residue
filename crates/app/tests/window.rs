//! The window next to everything else on the PC: a second start, closing it or ending
//! the Windows session in the middle of a restore, and what the next start says about it.
//! It opens the real app on made-up folders, so it runs only where
//! `RESIDUE_PLANT_TESTS=1` is set (CI).
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use residue_core::{EvidenceClass, Target};
use residue_quarantine::{Ended, Hooks, Listed, Manifest, NoSeal, Picked, Scope, State, Store};
use residue_winops::WindowsOps;

const ITEMS: u32 = 8;

fn local() -> PathBuf {
    PathBuf::from(std::env::var("LOCALAPPDATA").unwrap())
}

fn data() -> PathBuf {
    local().join("Residue Staging")
}

fn place(n: u32) -> PathBuf {
    local().join(format!("ZqTidepool{n}"))
}

fn store() -> Store<'static> {
    Store {
        root: data().join("quarantine"),
        scope: Scope::User,
        ops: &WindowsOps,
        seal: &NoSeal,
        guard: &|_| Ok(()),
    }
}

fn record() -> Manifest {
    let mut list = store().list().unwrap();
    match (list.pop(), list.is_empty()) {
        (Some(Listed::Batch(m)), true) => m,
        other => panic!("{other:?}"),
    }
}

fn back() -> usize {
    (1..=ITEMS).filter(|n| place(*n).exists()).count()
}

/// Does something with the window of this process, or reads the texts in it.
fn ui(app: &Child, what: &str) -> String {
    let script = format!(
        r#"
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
Add-Type -Name W -Namespace R -MemberDefinition '
[DllImport("user32.dll")] public static extern bool PostMessage(System.IntPtr h, uint m, System.IntPtr w, System.IntPtr l);
[DllImport("user32.dll")] public static extern System.IntPtr SendMessage(System.IntPtr h, uint m, System.IntPtr w, System.IntPtr l);
[DllImport("user32.dll")] public static extern bool SetWindowPos(System.IntPtr h, System.IntPtr after, int x, int y, int w, int t, uint f);
[DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
[DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, int d, System.IntPtr e);
[DllImport("user32.dll")] public static extern bool SetForegroundWindow(System.IntPtr h);'
$h = (Get-Process -Id {id}).MainWindowHandle
$all = [System.Windows.Automation.Condition]::TrueCondition
$win = [System.Windows.Automation.AutomationElement]::FromHandle($h)
function Found {{ $win.FindAll([System.Windows.Automation.TreeScope]::Descendants, $all) }}
function Click($name) {{
  [R.W]::SetForegroundWindow($h) | Out-Null
  # The screen of a test machine is hardly wider than the window.
  [R.W]::SetWindowPos($h, 0, 0, 0, 0, 0, 5) | Out-Null
  Start-Sleep -Milliseconds 300
  $e = Found | Where-Object {{ $_.Current.Name -eq $name }} | Select-Object -First 1
  if (!$e) {{ "no $name here"; return }}
  $b = $e.Current.BoundingRectangle
  [R.W]::SetCursorPos([int]($b.X + $b.Width / 2), [int]($b.Y + $b.Height / 2)) | Out-Null
  Start-Sleep -Milliseconds 300
  [R.W]::mouse_event(2, 0, 0, 0, 0); Start-Sleep -Milliseconds 60; [R.W]::mouse_event(4, 0, 0, 0, 0)
}}
{what}
"#,
        id = app.id()
    );
    let out = Command::new("pwsh")
        .args(["-NoProfile", "-Command", &script])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let wrong = String::from_utf8_lossy(&out.stderr);
    println!("> {what}\n{text}{wrong}");
    text
}

const TEXTS: &str =
    r#"(Found | ForEach-Object { $_.Current.Name } | Where-Object { $_ }) -join "`n""#;

fn texts(app: &Child) -> String {
    ui(app, TEXTS)
}

fn open(slow: &str) -> Child {
    let mut app = start(slow);
    // The window is there once it answers.
    let start = Instant::now();
    while !texts(&app).contains("Quarantine") {
        assert!(app.try_wait().unwrap().is_none(), "it ended by itself");
        assert!(start.elapsed() < Duration::from_secs(60));
    }
    app
}

/// A library that a variable of the person names. Any program can set those, and the
/// graphics code would load it into Residue, which has more rights than that program.
fn planted() -> PathBuf {
    let at = std::env::temp_dir().join("residue-planted.dll");
    if !at.exists() {
        std::fs::copy(r"C:\Windows\System32\version.dll", &at).unwrap();
    }
    at
}

fn start(slow: &str) -> Child {
    Command::new(env!("CARGO_BIN_EXE_residue-app"))
        .env("RESIDUE_SLOW", slow)
        .env("GLUTIN_WGL_OPENGL_DLL", planted())
        .spawn()
        .unwrap()
}

fn ends(app: &mut Child, within: u64) -> i32 {
    let start = Instant::now();
    loop {
        if let Some(s) = app.try_wait().unwrap() {
            println!("ended after {:?}", start.elapsed());
            return s.code().unwrap_or(-1);
        }
        assert!(
            start.elapsed() < Duration::from_secs(within),
            "it is still open"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn lock_text() -> String {
    std::fs::read_to_string(data().join("open.lock")).unwrap()
}

const CLOSE: &str = "[R.W]::PostMessage($h, 0x10, 0, 0)";

fn close(app: &Child) {
    ui(app, CLOSE);
}

fn clean() {
    let _ = std::fs::remove_dir_all(data());
    for n in 1..=ITEMS {
        let _ = std::fs::remove_dir_all(place(n));
    }
}

fn plant(p: &Path) -> Picked {
    std::fs::create_dir_all(p).unwrap();
    std::fs::write(p.join("save.dat"), b"level 7").unwrap();
    Picked {
        contents: None,
        part_of: None,
        target: Target::Folder {
            path: p.to_str().unwrap().into(),
        },
        app: "Tidepool Player".into(),
        class: EvidenceClass::Proof,
        size_bytes: Some(7),
    }
}

#[test]
fn it_finishes_an_item_and_says_what_happened() {
    if std::env::var("RESIDUE_PLANT_TESTS").as_deref() != Ok("1") {
        return;
    }
    clean();
    let picked: Vec<Picked> = (1..=ITEMS).map(|n| plant(&place(n))).collect();
    let m = store().remove("g", &picked, &Hooks::none()).unwrap();
    assert!(m.items.iter().all(|i| i.state == State::Moved), "{m:?}");
    assert_eq!(back(), 0);

    // A second start brings the first window forward and ends.
    let mut app = open("0");
    let loaded = ui(
        &app,
        &format!(
            "(Get-Process -Id {} -Module).ModuleName -join ' '",
            app.id()
        ),
    );
    assert!(loaded.to_lowercase().contains("kernel32.dll"));
    assert!(!loaded.contains("residue-planted.dll"));
    let mut second = start("0");
    assert_eq!(ends(&mut second, 20), 0);
    assert!(app.try_wait().unwrap().is_none());
    // Ended by force: the next start says so, once.
    app.kill().unwrap();
    app.wait().unwrap();
    assert!(!lock_text().is_empty());
    let mut app = open("3000");
    assert!(texts(&app).contains("Residue closed unexpectedly"));

    // Closed in the middle of a restore: it finishes the item, then closes.
    // All in one go, because starting PowerShell can take longer than an item does.
    let said = ui(
        &app,
        &format!(
            "Click 'Quarantine'; Start-Sleep 1; Click 'Restore all'; Start-Sleep 1; \
             {CLOSE} | Out-Null; Start-Sleep -Milliseconds 500; {TEXTS}"
        ),
    );
    let code = ends(&mut app, 20);
    assert_eq!(code, 0);
    println!("{} of {ITEMS} back", back());
    assert!(said.contains("Finishing one item"), "{said}");
    assert_eq!(lock_text(), "");
    let m = record();
    assert_eq!(m.ended, Some(Ended::Closed), "{m:?}");
    let first = back();
    assert!(first > 0 && first < ITEMS as usize, "{first}");
    assert_eq!(m.held().count(), ITEMS as usize - first);
    assert_eq!(m.to_restore().len(), ITEMS as usize - first);

    // Windows ends the session in the middle of the rest.
    let mut app = open("1500");
    let said = texts(&app);
    assert!(said.contains("The last restore was interrupted"), "{said}");
    assert!(!said.contains("closed unexpectedly"), "{said}");
    ui(
        &app,
        "Click 'Continue'; Start-Sleep 1; $a = [R.W]::SendMessage($h, 0x11, 0, 0); \
         $w = [Diagnostics.Stopwatch]::StartNew(); [R.W]::SendMessage($h, 0x16, 1, 0) | Out-Null; \
         \"it agrees: $a, done after $($w.ElapsedMilliseconds) ms\"",
    );
    let m = record();
    assert_eq!(m.ended, Some(Ended::Shutdown), "{m:?}");
    assert_eq!(m.held().count(), ITEMS as usize - back());
    assert!(back() > first);
    assert_eq!(lock_text(), "");
    app.kill().unwrap();
    app.wait().unwrap();

    // The next start goes on with it.
    let mut app = open("0");
    ui(&app, "Click 'Continue'; Start-Sleep 3");
    assert_eq!(back(), ITEMS as usize);
    assert!(store().list().unwrap().is_empty());
    assert!(!texts(&app).contains("interrupted"));
    close(&app);
    assert_eq!(ends(&mut app, 20), 0);
    clean();
}

/// The second Residue that only shows a dialog. A question that it can't read shows none, and
/// still gets an answer.
#[test]
fn a_question_gets_an_answer_through_a_pipe() {
    use residue_winops::pipe::Pipe;
    let name = format!("residue-ask-test-{}", std::process::id());
    let mut asked = std::process::Command::new(env!("CARGO_BIN_EXE_residue-app"))
        .args(["--ask-with-normal-rights", &name, "x00"])
        .spawn()
        .unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let mut pipe = loop {
        match Pipe::connect(&name) {
            Ok(p) => break p,
            Err(e) => assert!(std::time::Instant::now() < until, "{e}"),
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    assert_eq!(pipe.server().unwrap(), asked.id());
    assert_eq!(pipe.wait().unwrap(), "null");
    drop(pipe);
    assert!(asked.wait().unwrap().success());
}
