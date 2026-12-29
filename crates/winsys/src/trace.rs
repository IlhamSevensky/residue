//! Listens to what Windows itself reports about processes, files and registry
//! keys (Event Tracing for Windows, the kernel's own providers). It only
//! listens: no driver, nothing installed. Windows allows this to administrators, and to
//! the recording service, which setup gives the right to.
//!
//! [`Trace::start`] listens to everything for one recording that a person started.
//! [`Trace::watch`] is for the service: it hears only which programs start, until
//! [`Trace::hear_all`] asks for the rest.
//!
//! RID Uninstaller (MIT) showed that these providers are enough to follow an
//! installation; see THIRD_PARTY_NOTICES.md.

mod decode;
mod names;
mod queue;

use std::io;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use residue_core::channel::Channel;
use windows::core::{GUID, PCWSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, ERROR_TIMEOUT, WAIT_TIMEOUT, WIN32_ERROR};
use windows::Win32::System::Diagnostics::Etw::*;

use decode::Decoder;
use names::Whose;
pub use names::{key_written, written};
pub use queue::{queue, Inbox, Outbox};

/// Windows' own reports, which this program listens to.
pub const PROVIDERS: [u128; 3] = [PROCESS.to_u128(), FILE.to_u128(), REGISTRY.to_u128()];

/// The number of the service's own session, so that the right to start it can be given
/// for it alone. Two numbers, because a test build can be there next to the real one.
pub fn own_session() -> u128 {
    match Channel::current() {
        Channel::Prod => 0x7c1d_9a3e_54b2_4f0d_8e61_2b9f_c0a7_35d4,
        Channel::Staging => 0x2e8b_41f7_c6d9_4a35_b07e_91d3_5af2_684c,
    }
}

const PROCESS: GUID = GUID::from_u128(0x22fb2cd6_0e7b_422b_a0c7_2fad1fd0e716);
const FILE: GUID = GUID::from_u128(0xedd08927_9cc4_4e65_b970_c2560fb5c289);
const REGISTRY: GUID = GUID::from_u128(0x70eb4f03_c1de_4f73_a051_33d13d5413bd);

/// Which kinds of events to ask for: the providers' own keyword bits.
#[derive(Debug, Clone, Copy)]
pub struct Ask {
    pub process: u64,
    pub file: u64,
    pub registry: u64,
}

impl Default for Ask {
    fn default() -> Self {
        Ask {
            process: 0x10,
            // New files, deleted and renamed paths, opened files.
            file: 0x1000 | 0x400 | 0x800 | 0x80,
            // Created, opened, deleted and closed keys.
            registry: 0x1000 | 0x2000 | 0x4000 | 0x1,
        }
    }
}

fn check(e: WIN32_ERROR) -> io::Result<()> {
    if e.0 == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(e.0 as i32))
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// The number of the service's session, or none for a recording that a person started.
type Number = Option<GUID>;

/// `EVENT_TRACE_PROPERTIES` with room for the session's name behind it.
fn properties(name: &[u16], number: Number) -> Vec<u64> {
    let head = size_of::<EVENT_TRACE_PROPERTIES>();
    let mut buf = vec![0u64; (head + name.len() * 2).div_ceil(8)];
    let size = buf.len() * 8;
    // SAFETY: zeroed, aligned and larger than the structure.
    let p = unsafe { &mut *buf.as_mut_ptr().cast::<EVENT_TRACE_PROPERTIES>() };
    p.Wnode.BufferSize = size as u32;
    p.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
    p.Wnode.ClientContext = 1;
    // Independent: an event this session can't take is then not lost for the
    // sessions of other programs, such as antivirus software.
    p.LogFileMode = EVENT_TRACE_REAL_TIME_MODE | EVENT_TRACE_INDEPENDENT_SESSION_MODE;
    if let Some(number) = number {
        // Small, because it is there all day; it grows while something is installed.
        // Handed over ten times a second, so that a setup is noticed at once.
        const EVENT_TRACE_USE_MS_FLUSH_TIMER: u32 = 0x10;
        p.Wnode.Guid = number;
        p.LogFileMode |= EVENT_TRACE_USE_MS_FLUSH_TIMER;
        p.BufferSize = 64; // KB
        p.MinimumBuffers = 8;
        p.MaximumBuffers = 1024;
        p.FlushTimer = 100; // ms
    } else {
        p.BufferSize = 256; // KB
        p.MinimumBuffers = 32;
        p.MaximumBuffers = 256;
        p.FlushTimer = 1; // s
    }
    p.LoggerNameOffset = head as u32;
    buf
}

/// A running trace. It is stopped when dropped.
pub struct Trace {
    handle: CONTROLTRACE_HANDLE,
    name: Vec<u16>,
    number: Number,
    reader: Option<JoinHandle<()>>,
    /// Set when the names of open files and keys are no longer needed.
    forget: Arc<AtomicBool>,
    /// How many reports didn't fit into the queue.
    no_room: Box<dyn Fn() -> u32 + Send + Sync>,
}

impl Trace {
    /// Starts listening and sends every change to `out`. `user` is the SID of
    /// the person whose `HKCU` is meant; keys of other people are left out.
    /// Fails with "access denied" without administrator permission.
    pub fn start(name: &str, user: &str, ask: Ask, out: Outbox) -> io::Result<Self> {
        let trace = Self::begin(
            name,
            None,
            Decoder::new(Whose::One(user.to_lowercase()), out),
        )?;
        for (provider, keywords) in [
            (PROCESS, ask.process),
            (FILE, ask.file),
            (REGISTRY, ask.registry),
        ] {
            trace.ask(provider, keywords)?;
        }
        Ok(trace)
    }

    /// Starts to listen for programs that start, for the service. Keys come with the
    /// person they belong to, and nothing is looked up, because the service may not read
    /// anyone's settings.
    pub fn watch(name: &str, out: Outbox) -> io::Result<Self> {
        let number = Some(GUID::from_u128(own_session()));
        let trace = Self::begin(name, number, Decoder::new(Whose::Everyone, out))?;
        trace.ask(PROCESS, Ask::default().process)?;
        Ok(trace)
    }

    /// Turns the reports of files and settings on or off, for a session of [`Trace::watch`].
    pub fn hear_all(&self, on: bool) -> io::Result<()> {
        let ask = Ask::default();
        self.ask(FILE, if on { ask.file } else { 0 })?;
        self.ask(REGISTRY, if on { ask.registry } else { 0 })?;
        self.forget.store(!on, Relaxed);
        Ok(())
    }

    fn begin(name: &str, number: Number, decoder: Decoder) -> io::Result<Self> {
        let name = wide(name);
        let mut handle = CONTROLTRACE_HANDLE::default();
        let begin = |handle: &mut CONTROLTRACE_HANDLE| {
            // SAFETY: the name is zero-terminated, the buffer is what the API expects.
            unsafe {
                StartTraceW(
                    handle,
                    PCWSTR(name.as_ptr()),
                    properties(&name, number).as_mut_ptr().cast(),
                )
            }
        };
        let mut e = begin(&mut handle);
        if e == ERROR_ALREADY_EXISTS {
            // A recorder that was ended by force leaves its session behind.
            control(
                CONTROLTRACE_HANDLE::default(),
                &name,
                number,
                EVENT_TRACE_CONTROL_STOP,
            );
            e = begin(&mut handle);
        }
        check(e)?;
        let mut trace = Trace {
            handle,
            name,
            number,
            reader: None,
            forget: decoder.forget.clone(),
            no_room: Box::new(decoder.out.lost()),
        };
        trace.reader = Some(read(&trace.name, decoder)?);
        Ok(trace)
    }

    /// Asks a provider for these kinds of events; none turns it off.
    fn ask(&self, provider: GUID, keywords: u64) -> io::Result<()> {
        let what = if keywords == 0 {
            EVENT_CONTROL_CODE_DISABLE_PROVIDER
        } else {
            EVENT_CONTROL_CODE_ENABLE_PROVIDER
        };
        // Who starts a program, and in which Windows session.
        let more = ENABLE_TRACE_PARAMETERS {
            Version: ENABLE_TRACE_PARAMETERS_VERSION_2,
            EnableProperty: EVENT_ENABLE_PROPERTY_SID,
            ..Default::default()
        };
        let more = (provider == PROCESS && keywords != 0).then_some(&more);
        // SAFETY: a live session handle, and parameters that live through the call. With a
        // timeout the call returns only once the provider is on.
        let said = unsafe {
            EnableTraceEx2(
                self.handle,
                &provider,
                what.0,
                5,
                keywords,
                0,
                1_000,
                more.map(std::ptr::from_ref),
            )
        };
        // The provider is on. Windows only waited for every program that says it reports the
        // same things, and any program can say so and not answer.
        if said == ERROR_TIMEOUT || said.0 == WAIT_TIMEOUT.0 {
            return Ok(());
        }
        check(said)
    }

    /// Ends the session of this name that a recorder left behind when it was ended by
    /// force. It would go on until Windows restarts.
    pub fn stop_left_over(name: &str) {
        let name = wide(name);
        let none = CONTROLTRACE_HANDLE::default();
        if control(none, &name, None, EVENT_TRACE_CONTROL_QUERY).is_some() {
            control(none, &name, None, EVENT_TRACE_CONTROL_STOP);
        }
    }

    /// How many events were dropped because they came too fast, by Windows or here.
    pub fn lost(&self) -> u32 {
        let by_windows = control(
            self.handle,
            &self.name,
            self.number,
            EVENT_TRACE_CONTROL_QUERY,
        );
        by_windows.unwrap_or(0).saturating_add((self.no_room)())
    }

    /// Hands over now what Windows would hold for up to a second.
    pub fn flush(&self) {
        control(
            self.handle,
            &self.name,
            self.number,
            EVENT_TRACE_CONTROL_FLUSH,
        );
    }

    /// Stops and waits until every event has been handed over. Returns how many
    /// were lost.
    pub fn finish(mut self) -> u32 {
        let lost = self.lost();
        self.stop();
        lost
    }

    fn stop(&mut self) {
        control(
            self.handle,
            &self.name,
            self.number,
            EVENT_TRACE_CONTROL_STOP,
        );
        if let Some(r) = self.reader.take() {
            let _ = r.join();
        }
    }
}

impl Drop for Trace {
    fn drop(&mut self) {
        if self.reader.is_some() {
            self.stop();
        }
    }
}

/// Controls a session and returns its count of lost events.
fn control(
    handle: CONTROLTRACE_HANDLE,
    name: &[u16],
    number: Number,
    what: EVENT_TRACE_CONTROL,
) -> Option<u32> {
    let mut buf = properties(name, number);
    let by_name = if handle.Value == 0 {
        PCWSTR(name.as_ptr())
    } else {
        PCWSTR::null()
    };
    // SAFETY: the buffer is what the API expects and is read only after success.
    unsafe {
        let e = ControlTraceW(handle, by_name, buf.as_mut_ptr().cast(), what);
        let p = &*buf.as_ptr().cast::<EVENT_TRACE_PROPERTIES>();
        (e.0 == 0).then(|| p.EventsLost + p.RealTimeBuffersLost)
    }
}

fn read(name: &[u16], decoder: Decoder) -> io::Result<JoinHandle<()>> {
    let decoder = Arc::new(Mutex::new(decoder));
    let mut name = name.to_vec();
    let mut log = EVENT_TRACE_LOGFILEW {
        LoggerName: PWSTR(name.as_mut_ptr()),
        Context: Arc::as_ptr(&decoder) as *mut _,
        ..Default::default()
    };
    log.Anonymous1.ProcessTraceMode =
        PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
    log.Anonymous2.EventRecordCallback = Some(on_event);
    // SAFETY: name and log live through the call; the thread below keeps the
    // callback's context alive until ProcessTrace has returned.
    let handle = unsafe { OpenTraceW(&mut log) };
    if handle.Value == u64::MAX {
        return Err(io::Error::last_os_error());
    }
    Ok(std::thread::spawn(move || {
        let keep = decoder;
        // SAFETY: opened above, closed once.
        unsafe {
            let _ = ProcessTrace(&[handle], None, None);
            let _ = CloseTrace(handle);
        }
        drop(keep);
    }))
}

unsafe extern "system" fn on_event(record: *mut EVENT_RECORD) {
    // SAFETY: Windows passes a live record whose context is ours.
    let (record, decoder) = unsafe {
        let r = &*record;
        (r, &*(r.UserContext as *const Mutex<Decoder>))
    };
    if let Ok(mut d) = decoder.lock() {
        d.take(record);
    }
}
