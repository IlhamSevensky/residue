//! From the kernel's raw events to changes with names.

use std::collections::HashMap;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;

use residue_core::trace::{Change, Event, KeyChange};
use windows::core::GUID;
use windows::Win32::System::Diagnostics::Etw::*;

use super::names::{since_1970, Names, Whose};
use super::queue::Outbox;
use super::{FILE, PROCESS, REGISTRY};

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
const MAX_BYTES: usize = 48 * 1024 * 1024;
/// Names of keys grow with every key that is opened below the last one.
const LONGEST_NAME: usize = 4096;

/// Stands for the part of a key's name that nobody told.
const UNKNOWN: &str = r"?\";

pub(super) struct Decoder {
    pub(super) out: Outbox,
    pub(super) forget: Arc<AtomicBool>,
    names: Names,
    layouts: HashMap<(GUID, u16, u8), Layout>,
    /// Names by kernel object: a rename or a relative key only gives the object.
    files: Known,
    keys: Known,
}

/// The names of what is open, in a fixed room.
#[derive(Default)]
struct Known {
    names: HashMap<u64, String>,
    bytes: usize,
}

impl Known {
    fn get(&self, object: u64) -> Option<&String> {
        self.names.get(&object)
    }

    fn remove(&mut self, object: u64) -> Option<String> {
        let old = self.names.remove(&object);
        self.bytes -= old.as_ref().map_or(0, String::len);
        old
    }

    /// Returns the name that it had before. One that is too long for any setup isn't kept.
    fn insert(&mut self, object: u64, name: String) -> Option<String> {
        let old = self.remove(object);
        if name.len() > LONGEST_NAME {
            return old;
        }
        if self.names.len() >= MAX_NAMES || self.bytes + name.len() > MAX_BYTES {
            *self = Known::default();
        }
        self.bytes += name.len();
        self.names.insert(object, name);
        old
    }
}

impl Decoder {
    pub(super) fn new(whose: Whose, out: Outbox) -> Self {
        Decoder {
            out,
            forget: Arc::default(),
            names: Names::new(whose),
            layouts: HashMap::new(),
            files: Known::default(),
            keys: Known::default(),
        }
    }

    pub(super) fn take(&mut self, r: &EVENT_RECORD) {
        if self.forget.swap(false, Relaxed) {
            self.files = Known::default();
            self.keys = Known::default();
        }
        let h = &r.EventHeader;
        let (provider, id, pid) = (h.ProviderId, h.EventDescriptor.Id, h.ProcessId);
        let wanted = match provider {
            PROCESS => matches!(id, 1 | 2),
            FILE => matches!(id, 12 | 26 | 27 | 30),
            REGISTRY => matches!(id, 1 | 2 | 3 | 13),
            _ => false,
        };
        if !wanted || brings_its_own_names(r) {
            return;
        }
        let Some(f) = self.fields(r) else { return };
        let mut e = match provider {
            PROCESS => match self.process(id, &f) {
                Some((started, change)) => Event {
                    person: sid_of(r),
                    by_starter: matches!(change, Change::Started { parent, .. } if parent == pid),
                    session: f.number("SessionID").map(|s| s as u32),
                    ..Event::new(started, change)
                },
                None => return,
            },
            FILE => match self.file(id, &f) {
                Some(change) => Event::new(pid, change),
                None => return,
            },
            _ => match self.key(id, &f) {
                Some((change, person)) => Event {
                    person,
                    ..Event::new(pid, change)
                },
                None => return,
            },
        };
        e.at = since_1970(h.TimeStamp);
        self.out.send(e);
    }

    fn fields(&mut self, r: &EVENT_RECORD) -> Option<Fields> {
        // Any program can send a message under the name of this source.
        const MESSAGE: u32 = EVENT_HEADER_FLAG_CLASSIC_HEADER
            | EVENT_HEADER_FLAG_TRACE_MESSAGE
            | EVENT_HEADER_FLAG_STRING_ONLY;
        if u32::from(r.EventHeader.Flags) & MESSAGE != 0 {
            return None;
        }
        let d = &r.EventHeader.EventDescriptor;
        let kind = (r.EventHeader.ProviderId, d.Id, d.Version);
        let layout = match self.layouts.get(&kind) {
            Some(known) => known.clone(),
            // One that can't be read says nothing about the next.
            None => {
                let new = layout(r)?;
                self.layouts.insert(kind, new.clone());
                new
            }
        };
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

    fn key(&mut self, id: u16, f: &Fields) -> Option<(Change, Option<String>)> {
        let object = f.number("KeyObject")?;
        if id == 13 {
            self.keys.remove(object);
            return None;
        }
        if f.number("Status")? != 0 {
            return None;
        }
        if id == 3 {
            let named = f.text("KeyName").filter(|n| n.starts_with('\\'));
            let full = named
                .map(str::to_string)
                .or_else(|| self.keys.get(object).cloned())?;
            return self.change(KeyChange::Deleted, &full);
        }
        let relative = f.text("RelativeName").unwrap_or_default();
        let base = f.text("BaseName").unwrap_or_default();
        let made = id == 1 && f.number("Disposition") == Some(1);
        let known = f.number("BaseObject").and_then(|b| self.keys.get(b));
        let mut full = match (relative.starts_with('\\'), base.is_empty(), known) {
            (true, ..) => relative.to_string(),
            (false, false, _) => format!(r"{base}\{relative}"),
            (false, true, Some(b)) => format!(r"{b}\{relative}"),
            // The program opened the key above before anyone listened. The end of the
            // name goes on to the keys below, so that at least that much is known.
            (false, true, None) => format!("{UNKNOWN}{relative}"),
        };
        full.truncate(full.trim_end_matches('\\').len());
        if full.len() > LONGEST_NAME {
            self.keys.remove(object);
            return None;
        }
        if made {
            if let Some(whole) = full
                .strip_prefix(UNKNOWN)
                .and_then(|end| self.names.guess(end))
            {
                full = whole;
            }
        }
        let what = if made {
            Some(KeyChange::Created)
        } else {
            // Setups ask for their app's line whether it is there or not.
            let again = id == 1 && matches!(self.names.whose, Whose::Everyone);
            (again && in_installed_apps(&full)).then_some(KeyChange::Reopened)
        };
        let out = what.and_then(|w| self.change(w, &full));
        self.keys.insert(object, full);
        out
    }

    fn change(&self, what: KeyChange, full: &str) -> Option<(Change, Option<String>)> {
        if let Some(end) = full.strip_prefix(UNKNOWN) {
            let end = end.to_string();
            let told = matches!(self.names.whose, Whose::Everyone) && !end.is_empty();
            return told.then_some((Change::KeyEnd { what, end }, None));
        }
        let (key, person) = self.names.key(full)?;
        let change = match what {
            KeyChange::Created => Change::KeyCreated { key },
            KeyChange::Deleted => Change::KeyDeleted { key },
            KeyChange::Reopened => Change::KeyReopened { key },
        };
        Some((change, person))
    }
}

fn in_installed_apps(name: &str) -> bool {
    name.to_lowercase().contains(r"\currentversion\uninstall\")
}

/// Whether the report itself says what its fields are. Windows' own never do: these come
/// from another program, and would decide how all later ones are read.
fn brings_its_own_names(r: &EVENT_RECORD) -> bool {
    const TRACE_LOGGING: u8 = 11;
    r.EventHeader.EventDescriptor.Channel == TRACE_LOGGING
        || extra(r)
            .iter()
            .any(|i| u32::from(i.ExtType) == EVENT_HEADER_EXT_TYPE_EVENT_SCHEMA_TL)
}

fn extra(r: &EVENT_RECORD) -> &[EVENT_HEADER_EXTENDED_DATA_ITEM] {
    if r.ExtendedData.is_null() {
        return &[];
    }
    // SAFETY: Windows gives this many items for the time of the call.
    unsafe { std::slice::from_raw_parts(r.ExtendedData, r.ExtendedDataCount as usize) }
}

/// Whose program an event is about, where the session asked Windows to say so.
fn sid_of(r: &EVENT_RECORD) -> Option<String> {
    let item = extra(r)
        .iter()
        .find(|i| u32::from(i.ExtType) == EVENT_HEADER_EXT_TYPE_SID)?;
    // A SID: revision, how many parts, six bytes for who gives them out, and the parts.
    // SAFETY: the item says where its data is and how long.
    let b =
        unsafe { std::slice::from_raw_parts(item.DataPtr as *const u8, item.DataSize as usize) };
    sid_text(b)
}

fn sid_text(b: &[u8]) -> Option<String> {
    let (head, parts) = (b.get(..8)?, b.get(8..)?);
    let by = head[2..].iter().fold(0u64, |n, x| n << 8 | u64::from(*x));
    let mut out = format!("S-{}-{by}", head[0]);
    for i in 0..head[1] as usize {
        let part: [u8; 4] = parts.get(i * 4..i * 4 + 4)?.try_into().ok()?;
        out.push_str(&format!("-{}", u32::from_le_bytes(part)));
    }
    Some(out)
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
        if TdhGetEventInformation(r, None, Some(info), &mut size) != 0
            || (*info).DecodingSource != DecodingSourceXMLFile
        {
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Any program can report keys that are opened one below the other, without end.
    #[test]
    fn names_have_a_fixed_room() {
        let mut k = Known::default();
        for n in 0..40_000u64 {
            k.insert(n, "x".repeat(LONGEST_NAME));
        }
        let all: usize = k.names.values().map(String::len).sum();
        assert!(k.bytes == all && all <= MAX_BYTES && all > 0);
        k.insert(1, "y".into());
        assert_eq!(
            k.insert(1, "z".repeat(LONGEST_NAME + 1)).as_deref(),
            Some("y")
        );
        assert_eq!(k.get(1), None);
        for n in 0..50_000 {
            k.remove(n);
        }
        assert_eq!((k.bytes, k.names.len()), (0, 0));
    }

    #[test]
    fn accounts_from_an_event() {
        let mut sid = vec![1, 5, 0, 0, 0, 0, 0, 5];
        for part in [21u32, 1, 2, 3, 1001] {
            sid.extend(part.to_le_bytes());
        }
        assert_eq!(sid_text(&sid).as_deref(), Some("S-1-5-21-1-2-3-1001"));
        assert_eq!(sid_text(&sid[..20]), None);
        assert_eq!(sid_text(&[1, 0]), None);
    }
}
