//! Listens to what Windows itself reports about processes, files and registry
//! keys (Event Tracing for Windows, the kernel's own providers). It only
//! listens: no driver, nothing installed, and it ends with the recording.
//! Windows allows this to administrators only.
//!
//! RID Uninstaller (MIT) showed that these providers are enough to follow an
//! installation; see THIRD_PARTY_NOTICES.md.

use std::collections::HashMap;
use std::io;
use std::mem::size_of;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use crate::plain::{Change, Event, Hive, Key};
use windows::core::{GUID, PCWSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, WIN32_ERROR};
use windows::Win32::Storage::FileSystem::QueryDosDeviceW;
use windows::Win32::System::Diagnostics::Etw::*;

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

/// The session's own number, so that rights can be given for it alone.
pub const OWN_SESSION: u128 = 0x6b1f0c52_1d0e_4c53_9a35_5f0c6a2d7e11;

/// How a session keeps its events until someone takes them.
#[derive(Debug, Clone, Copy)]
pub struct Room {
    pub kb: u32,
    pub min: u32,
    pub max: u32,
    pub flush_ms: u32,
    /// Windows writes over the oldest events and nobody reads along.
    pub ring: bool,
}

impl Room {
    pub const TODAY: Room = Room { kb: 256, min: 32, max: 256, flush_ms: 1000, ring: false };
}

pub static ROOM: Mutex<Room> = Mutex::new(Room::TODAY);
pub static TAKEN: [std::sync::atomic::AtomicU64; 3] = [const { std::sync::atomic::AtomicU64::new(0) }; 3];
/// New keys of which only the end is known, for someone with more rights to place.
pub static UNPLACED: Mutex<Vec<String>> = Mutex::new(Vec::new());
pub static NAMES_KEPT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// `EVENT_TRACE_PROPERTIES` with room for the session's name behind it.
fn properties(name: &[u16]) -> Vec<u64> {
    let room = *ROOM.lock().unwrap();
    let head = size_of::<EVENT_TRACE_PROPERTIES>();
    let mut buf = vec![0u64; (head + name.len() * 2).div_ceil(8)];
    let size = buf.len() * 8;
    // SAFETY: zeroed, aligned and larger than the structure.
    let p = unsafe { &mut *buf.as_mut_ptr().cast::<EVENT_TRACE_PROPERTIES>() };
    p.Wnode.BufferSize = size as u32;
    p.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
    p.Wnode.ClientContext = 1;
    if std::env::var_os("PROBE_OWN_SESSION").is_some() || std::env::args().any(|a| a == "own-session") {
        p.Wnode.Guid = GUID::from_u128(OWN_SESSION);
    }
    // Independent: an event this session can't take is then not lost for the
    // sessions of other programs, such as antivirus software.
    p.LogFileMode = if room.ring {
        EVENT_TRACE_BUFFERING_MODE
    } else {
        EVENT_TRACE_REAL_TIME_MODE | EVENT_TRACE_INDEPENDENT_SESSION_MODE
    };
    p.BufferSize = room.kb;
    p.MinimumBuffers = room.min;
    p.MaximumBuffers = room.max;
    p.FlushTimer = match room.flush_ms {
        _ if room.ring => 0,
        m if m % 1000 == 0 => m / 1000,
        m => {
            p.LogFileMode |= 0x10; // EVENT_TRACE_USE_MS_FLUSH_TIMER
            m
        }
    };
    p.LoggerNameOffset = head as u32;
    buf
}

/// A running trace. It is stopped when dropped.
pub struct Trace {
    handle: CONTROLTRACE_HANDLE,
    name: Vec<u16>,
    reader: Option<JoinHandle<()>>,
}

impl Trace {
    /// Starts listening and sends every change to `out`. `user` is the SID of
    /// the person whose `HKCU` is meant; keys of other people are left out.
    /// Fails with "access denied" without administrator permission.
    pub fn start(name: &str, user: &str, ask: Ask, out: Sender<Event>) -> io::Result<Self> {
        let name = wide(name);
        let mut handle = CONTROLTRACE_HANDLE::default();
        let begin = |handle: &mut CONTROLTRACE_HANDLE| {
            // SAFETY: the name is zero-terminated, the buffer is what the API expects.
            unsafe {
                StartTraceW(
                    handle,
                    PCWSTR(name.as_ptr()),
                    properties(&name).as_mut_ptr().cast(),
                )
            }
        };
        let mut e = begin(&mut handle);
        if e == ERROR_ALREADY_EXISTS {
            // A recorder that was ended by force leaves its session behind.
            control(
                CONTROLTRACE_HANDLE::default(),
                &name,
                EVENT_TRACE_CONTROL_STOP,
            );
            e = begin(&mut handle);
        }
        check(e)?;
        let mut trace = Trace {
            handle,
            name,
            reader: None,
        };
        if !ROOM.lock().unwrap().ring {
            trace.reader = Some(read(&trace.name, Decoder::new(user, out))?);
        }
        for (provider, keywords) in [
            (PROCESS, ask.process),
            (FILE, ask.file),
            (REGISTRY, ask.registry),
        ] {
            if keywords == 0 {
                continue;
            }
            // SAFETY: a live session handle. With a timeout the call returns only
            // once the provider is on.
            check(unsafe {
                EnableTraceEx2(
                    trace.handle,
                    &provider,
                    EVENT_CONTROL_CODE_ENABLE_PROVIDER.0,
                    5,
                    keywords,
                    0,
                    10_000,
                    None,
                )
            })?;
        }
        Ok(trace)
    }

    /// Ends the session of this name that a recorder left behind when it was ended by
    /// force. It would go on until Windows restarts.
    pub fn stop_left_over(name: &str) {
        let name = wide(name);
        let none = CONTROLTRACE_HANDLE::default();
        if control(none, &name, EVENT_TRACE_CONTROL_QUERY).is_some() {
            control(none, &name, EVENT_TRACE_CONTROL_STOP);
        }
    }

    /// How many events Windows had to drop because they came too fast.
    pub fn lost(&self) -> u32 {
        control(self.handle, &self.name, EVENT_TRACE_CONTROL_QUERY).unwrap_or(0)
    }

    /// Hands over now what Windows would hold for up to a second.
    pub fn flush(&self) {
        control(self.handle, &self.name, EVENT_TRACE_CONTROL_FLUSH);
    }

    /// Stops and waits until every event has been handed over. Returns how many
    /// were lost.
    /// Turns the file and registry reports of a running session on or off.
    pub fn more(&self, on: bool) -> io::Result<()> {
        let ask = Ask::default();
        for (provider, keywords) in [(FILE, ask.file), (REGISTRY, ask.registry)] {
            let what = if on { EVENT_CONTROL_CODE_ENABLE_PROVIDER.0 } else { EVENT_CONTROL_CODE_DISABLE_PROVIDER.0 };
            // SAFETY: a live session handle.
            check(unsafe { EnableTraceEx2(self.handle, &provider, what, 5, if on { keywords } else { 0 }, 0, 10_000, None) })?;
        }
        Ok(())
    }

    /// Kernel memory of the session in KB.
    pub fn kernel_kb(&self) -> u32 {
        let mut buf = properties(&self.name);
        // SAFETY: the buffer is what the API expects and is read only after success.
        unsafe {
            let e = ControlTraceW(self.handle, PCWSTR::null(), buf.as_mut_ptr().cast(), EVENT_TRACE_CONTROL_QUERY);
            let p = &*buf.as_ptr().cast::<EVENT_TRACE_PROPERTIES>();
            if e.0 == 0 { p.NumberOfBuffers * p.BufferSize } else { 0 }
        }
    }

    /// Writes what a ring holds to a file.
    pub fn save_ring(&self, file: &str) -> io::Result<()> {
        let head = size_of::<EVENT_TRACE_PROPERTIES>();
        let path = wide(file);
        let mut buf = vec![0u64; (head + 1024 + path.len() * 2).div_ceil(8)];
        let size = buf.len() * 8;
        // SAFETY: zeroed, aligned, and the path fits behind the structure.
        unsafe {
            let p = &mut *buf.as_mut_ptr().cast::<EVENT_TRACE_PROPERTIES>();
            p.Wnode.BufferSize = size as u32;
            p.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
            p.LoggerNameOffset = head as u32;
            p.LogFileNameOffset = head as u32 + 512;
            let at = buf.as_mut_ptr().cast::<u8>().add(head + 512).cast::<u16>();
            std::ptr::copy_nonoverlapping(path.as_ptr(), at, path.len());
            check(ControlTraceW(self.handle, PCWSTR::null(), buf.as_mut_ptr().cast(), EVENT_TRACE_CONTROL_FLUSH))
        }
    }

    pub fn finish(mut self) -> u32 {
        let lost = self.lost();
        self.stop();
        lost
    }

    fn stop(&mut self) {
        control(self.handle, &self.name, EVENT_TRACE_CONTROL_STOP);
        if let Some(r) = self.reader.take() {
            let _ = r.join();
        }
    }
}

impl Drop for Trace {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Controls a session and returns its count of lost events.
fn control(handle: CONTROLTRACE_HANDLE, name: &[u16], what: EVENT_TRACE_CONTROL) -> Option<u32> {
    let mut buf = properties(name);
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

/// Reads a saved ring; gives the times of the first and last event.
pub fn read_file(file: &str, user: &str, out: Sender<Event>) -> io::Result<()> {
    let decoder = Arc::new(Mutex::new(Decoder::new(user, out)));
    let mut name = wide(file);
    let mut log = EVENT_TRACE_LOGFILEW {
        LogFileName: PWSTR(name.as_mut_ptr()),
        Context: Arc::as_ptr(&decoder) as *mut _,
        ..Default::default()
    };
    log.Anonymous1.ProcessTraceMode = PROCESS_TRACE_MODE_EVENT_RECORD;
    log.Anonymous2.EventRecordCallback = Some(on_event);
    // SAFETY: everything lives through both calls.
    unsafe {
        let handle = OpenTraceW(&mut log);
        if handle.Value == u64::MAX {
            return Err(io::Error::last_os_error());
        }
        let e = ProcessTrace(&[handle], None, None);
        let _ = CloseTrace(handle);
        check(e)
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

/// One field of an event.
#[derive(Debug, Clone)]
enum Value {
    Number(u64),
    Text(String),
}

type Layout = Arc<Vec<(String, u16)>>;

/// More names than this are not kept: a program that opens things without end
/// must not use up the memory.
const MAX_NAMES: usize = 300_000;

struct Decoder {
    out: Sender<Event>,
    names: Names,
    layouts: HashMap<(GUID, u16, u8), Option<Layout>>,
    /// Names by kernel object: a rename or a relative key only gives the object.
    files: HashMap<u64, String>,
    keys: HashMap<u64, String>,
}

impl Decoder {
    fn new(user: &str, out: Sender<Event>) -> Self {
        Decoder {
            out,
            names: Names::new(user),
            layouts: HashMap::new(),
            files: HashMap::new(),
            keys: HashMap::new(),
        }
    }

    fn take(&mut self, r: &EVENT_RECORD) {
        let h = &r.EventHeader;
        let (provider, id, pid) = (h.ProviderId, h.EventDescriptor.Id, h.ProcessId);
        let n = match provider {
            PROCESS => 0,
            FILE => 1,
            REGISTRY => 2,
            _ => return,
        };
        TAKEN[n].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        NAMES_KEPT.store((self.files.len() + self.keys.len()) as u64, std::sync::atomic::Ordering::Relaxed);
        let time = h.TimeStamp;
        let wanted = match provider {
            PROCESS => matches!(id, 1 | 2),
            FILE => matches!(id, 12 | 26 | 27 | 30),
            REGISTRY => matches!(id, 1 | 2 | 3 | 13),
            _ => false,
        };
        if !wanted {
            return;
        }
        let Some(f) = self.fields(r) else { return };
        let found = match provider {
            PROCESS => self.process(id, &f),
            FILE => self.file(id, &f).map(|c| (pid, c)),
            _ => self.key(id, &f).map(|c| (pid, c)),
        };
        if let Some((pid, change)) = found {
            let _ = self.out.send(Event { pid, time, change });
        }
    }

    fn fields(&mut self, r: &EVENT_RECORD) -> Option<Fields> {
        let d = &r.EventHeader.EventDescriptor;
        let layout = self
            .layouts
            .entry((r.EventHeader.ProviderId, d.Id, d.Version))
            .or_insert_with(|| layout(r))
            .clone()?;
        let values = values(&layout, r);
        Some(Fields { layout, values })
    }

    fn process(&mut self, id: u16, f: &Fields) -> Option<(u32, Change)> {
        let pid = f.number("ProcessID")? as u32;
        if id == 2 {
            return Some((pid, Change::Ended));
        }
        let image = f.text("ImageName")?;
        let change = Change::Started {
            parent: f.number("ParentProcessID")? as u32,
            image: self.names.file(image).unwrap_or_else(|| image.to_string()),
        };
        Some((pid, change))
    }

    fn file(&mut self, id: u16, f: &Fields) -> Option<Change> {
        const FOLDER: u64 = 0x1;
        const DELETE_ON_CLOSE: u64 = 0x1000;
        let object = f.number("FileObject")?;
        let name = f.text("FileName").or_else(|| f.text("FilePath"))?;
        if self.files.len() > MAX_NAMES {
            self.files.clear();
        }
        let before = self.files.insert(object, name.to_string());
        let path = self.names.file(name)?;
        let options = f.number("CreateOptions").unwrap_or(0);
        match id {
            30 if options & DELETE_ON_CLOSE == 0 => Some(Change::Created {
                path,
                folder: options & FOLDER != 0,
            }),
            26 => Some(Change::Deleted { path }),
            27 => Some(Change::Renamed {
                from: before.and_then(|b| self.names.file(&b)),
                to: path,
            }),
            _ => None,
        }
    }

    fn key(&mut self, id: u16, f: &Fields) -> Option<Change> {
        let object = f.number("KeyObject")?;
        if id == 13 {
            self.keys.remove(&object);
            return None;
        }
        if f.number("Status")? != 0 {
            return None;
        }
        if id == 3 {
            let named = f.text("KeyName").filter(|n| n.starts_with('\\'));
            let full = named
                .map(str::to_string)
                .or_else(|| self.keys.get(&object).cloned())?;
            return Some(Change::KeyDeleted {
                key: self.names.key(&full)?,
            });
        }
        let relative = f.text("RelativeName").unwrap_or_default();
        let base = f.text("BaseName").unwrap_or_default();
        let made = id == 1 && f.number("Disposition") == Some(1);
        let known = f.number("BaseObject").and_then(|b| self.keys.get(&b));
        let full = match (relative.starts_with('\\'), base.is_empty(), known) {
            (true, ..) => relative.to_string(),
            (false, false, _) => format!(r"{base}\{relative}"),
            (false, true, Some(b)) => format!(r"{b}\{relative}"),
            // The program opened the key above before anyone listened.
            (false, true, None) if made => {
                if relative.get(..9).is_some_and(|r| r.eq_ignore_ascii_case("software\\")) {
                    UNPLACED.lock().unwrap().push(relative.to_string());
                }
                self.names.guess(relative)?
            }
            _ => return None,
        };
        let full = full.trim_end_matches('\\').to_string();
        if self.keys.len() > MAX_NAMES {
            self.keys.clear();
        }
        let key = if made { self.names.key(&full) } else { None };
        self.keys.insert(object, full);
        key.map(|key| Change::KeyCreated { key })
    }
}

struct Fields {
    layout: Layout,
    values: Vec<Value>,
}

impl Fields {
    fn get(&self, name: &str) -> Option<&Value> {
        let i = self.layout.iter().position(|(n, _)| n == name)?;
        self.values.get(i)
    }
    fn number(&self, name: &str) -> Option<u64> {
        match self.get(name)? {
            Value::Number(n) => Some(*n),
            Value::Text(_) => None,
        }
    }
    fn text(&self, name: &str) -> Option<&str> {
        match self.get(name)? {
            Value::Text(t) => Some(t),
            Value::Number(_) => None,
        }
    }
}

/// Field names and types of this kind of event, in the order they are stored.
/// Ends before the first field that is not a plain value.
fn layout(r: &EVENT_RECORD) -> Option<Layout> {
    let mut size = 0u32;
    // SAFETY: the size is asked for first; every offset is checked against it.
    unsafe {
        TdhGetEventInformation(r, None, None, &mut size);
        if (size as usize) < size_of::<TRACE_EVENT_INFO>() {
            return None;
        }
        let mut buf = vec![0u64; (size as usize).div_ceil(8)];
        let info = buf.as_mut_ptr().cast::<TRACE_EVENT_INFO>();
        if TdhGetEventInformation(r, None, Some(info), &mut size) != 0 {
            return None;
        }
        let bytes = std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), buf.len() * 8);
        let count = (*info).TopLevelPropertyCount as usize;
        let first = std::mem::offset_of!(TRACE_EVENT_INFO, EventPropertyInfoArray);
        if first + count * size_of::<EVENT_PROPERTY_INFO>() > bytes.len() {
            return None;
        }
        let list = bytes.as_ptr().add(first).cast::<EVENT_PROPERTY_INFO>();
        let mut out = Vec::new();
        for i in 0..count {
            let p = &*list.add(i);
            if p.Flags.0 & (PropertyStruct.0 | PropertyParamCount.0) != 0 {
                break;
            }
            let (name, _) = text(bytes.get(p.NameOffset as usize..)?);
            out.push((name, p.Anonymous1.nonStructType.InType));
        }
        Some(Arc::new(out))
    }
}

/// A zero-terminated text and how many bytes it takes.
fn text(bytes: &[u8]) -> (String, usize) {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .take_while(|u| *u != 0)
        .collect();
    let used = ((units.len() + 1) * 2).min(bytes.len());
    (String::from_utf16_lossy(&units), used)
}

fn values(layout: &[(String, u16)], r: &EVENT_RECORD) -> Vec<Value> {
    let small = r.EventHeader.Flags & EVENT_HEADER_FLAG_32_BIT_HEADER as u16 != 0;
    let pointer = if small { 4 } else { 8 };
    // SAFETY: Windows gives this many readable bytes for the time of the call.
    let data = unsafe {
        if r.UserData.is_null() {
            &[]
        } else {
            std::slice::from_raw_parts(r.UserData.cast::<u8>(), r.UserDataLength as usize)
        }
    };
    let mut at = 0;
    let mut out = Vec::with_capacity(layout.len());
    for (_, kind) in layout {
        let rest = data.get(at..).unwrap_or_default();
        // The documented TDH_INTYPE_* numbers.
        let len = match kind {
            1 => {
                let (t, used) = text(rest);
                out.push(Value::Text(t));
                at += used;
                continue;
            }
            2 => {
                let end = rest.iter().position(|b| *b == 0).unwrap_or(rest.len());
                out.push(Value::Text(String::from_utf8_lossy(&rest[..end]).into()));
                at += (end + 1).min(rest.len());
                continue;
            }
            3 | 4 => 1,
            5 | 6 => 2,
            7 | 8 | 11 | 13 | 20 => 4,
            9 | 10 | 12 | 17 | 21 => 8,
            15 | 18 => 16,
            16 => pointer,
            19 => match rest.get(1) {
                Some(subs) => 8 + 4 * *subs as usize,
                None => break,
            },
            _ => break,
        };
        let Some(bytes) = rest.get(..len) else { break };
        let mut n = [0u8; 8];
        let k = len.min(8);
        n[..k].copy_from_slice(&bytes[..k]);
        out.push(Value::Number(u64::from_le_bytes(n)));
        at += len;
    }
    out
}

/// From the kernel's names to the ones people know.
struct Names {
    /// Device path in lower case, and its drive (`C:`).
    drives: Vec<(String, String)>,
    user: String,
}

impl Names {
    fn new(user: &str) -> Self {
        let mut drives = Vec::new();
        for letter in 'A'..='Z' {
            let drive = format!("{letter}:");
            let w = wide(&drive);
            let mut buf = [0u16; 1024];
            // SAFETY: a zero-terminated name and a live buffer.
            let n = unsafe { QueryDosDeviceW(PCWSTR(w.as_ptr()), Some(&mut buf)) } as usize;
            if n > 0 {
                let end = buf.iter().position(|c| *c == 0).unwrap_or(n);
                drives.push((String::from_utf16_lossy(&buf[..end]).to_lowercase(), drive));
            }
        }
        Names {
            drives,
            user: user.to_lowercase(),
        }
    }

    /// `None` for what is not on a drive, such as pipes.
    fn file(&self, name: &str) -> Option<String> {
        if let Some(p) = name.strip_prefix(r"\??\") {
            return Some(p.to_string());
        }
        self.drives.iter().find_map(|(device, drive)| {
            let head = name.get(..device.len())?;
            let rest = &name[device.len()..];
            (head.eq_ignore_ascii_case(device) && rest.starts_with('\\'))
                .then(|| format!("{drive}{rest}"))
        })
    }

    /// The full name of a new key of which only the end is known: programs keep
    /// the top of a hive open, so the end starts with `Software`.
    fn guess(&self, relative: &str) -> Option<String> {
        use winreg::enums::*;
        let (first, _) = relative.split_once('\\')?;
        if !first.eq_ignore_ascii_case("software") {
            return None;
        }
        let there = |hive, path: &str| {
            winreg::RegKey::predef(hive)
                .open_subkey_with_flags(path, KEY_QUERY_VALUE | KEY_WOW64_64KEY)
                .is_ok()
        };
        let person = format!(r"{}\{relative}", self.user);
        match (
            there(HKEY_LOCAL_MACHINE, relative),
            !self.user.is_empty() && there(HKEY_USERS, &person),
        ) {
            (true, false) => Some(format!(r"\REGISTRY\MACHINE\{relative}")),
            (false, true) => Some(format!(r"\REGISTRY\USER\{person}")),
            // In both or in none: nobody can say.
            _ => None,
        }
    }

    /// Keys of the machine and of the person who records; nobody else's.
    fn key(&self, name: &str) -> Option<Key> {
        let mut parts = name.trim_start_matches('\\').splitn(3, '\\');
        if !parts.next()?.eq_ignore_ascii_case("REGISTRY") {
            return None;
        }
        let root = parts.next()?;
        let rest = parts.next()?;
        if root.eq_ignore_ascii_case("MACHINE") {
            return Some(Key {
                hive: Hive::LocalMachine,
                path: rest.to_string(),
            });
        }
        let (sid, below) = rest.split_once('\\')?;
        let sid = sid.to_lowercase();
        let path = if self.user.is_empty() || !root.eq_ignore_ascii_case("USER") {
            return None;
        } else if sid == self.user {
            below.to_string()
        } else if sid.strip_suffix("_classes") == Some(&self.user) {
            // A person's file types are a hive of their own.
            format!(r"Software\Classes\{below}")
        } else {
            return None;
        };
        Some(Key {
            hive: Hive::CurrentUser,
            path,
        })
    }
}

