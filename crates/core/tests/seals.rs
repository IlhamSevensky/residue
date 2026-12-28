//! Records of apps lie where any program of the person can write. In a file of its own:
//! how they are sealed holds for the whole program.

use std::collections::HashMap;
use std::sync::Mutex;

use residue_core::app::*;
use residue_core::*;

static REMEMBERED: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

fn put(file: &str, digest: Option<&str>) {
    let mut all = REMEMBERED.lock().unwrap();
    let all = all.get_or_insert_default();
    match digest {
        Some(d) => all.insert(file.into(), d.into()),
        None => all.remove(file),
    };
}

fn holds(file: &str, digest: &str) -> bool {
    let all = REMEMBERED.lock().unwrap();
    let digests = all.as_ref().and_then(|a| a.get(file));
    digests.is_some_and(|d| d == digest)
}

fn item(path: &str, kind: EvidenceKind) -> RecordItem {
    RecordItem {
        doubted: false,
        target: Target::Folder { path: path.into() },
        evidence: vec![Evidence::new(kind, "why")],
        used_by: vec![],
        contents: None,
    }
}

fn record() -> AppRecord {
    let app = AppIdentity {
        id: "HKLM:64:Zephyr".into(),
        name: "Zephyr".into(),
        publisher: String::new(),
        version: String::new(),
        source: AppSource::Classic,
        all_users: true,
    };
    AppRecord::new(
        app,
        RecordOrigin::BeforeUninstall,
        "2026-12-26T14:00:00Z".into(),
    )
}

#[test]
fn only_what_residue_wrote_itself_is_taken_at_its_word() {
    seal_with(Seals { put, holds });
    const FILE: &str = "zephyr.json";
    let mut r = record();
    r.add(item(r"C:\Zephyr", EvidenceKind::InstallFolder));
    let bytes = serde_json::to_vec(&r).unwrap();
    let doubted = |file: &str, bytes: &[u8]| {
        let r = AppRecord::read(file, bytes).expect("it can be read");
        r.items.iter().all(|i| i.doubted)
    };
    assert!(doubted(FILE, &bytes), "nobody has sealed it");
    AppRecord::seal(FILE, &bytes);
    assert!(!doubted(FILE, &bytes));
    let changed = String::from_utf8(bytes.clone()).unwrap();
    let changed = changed.replace("Zephyr", "Orbit!").into_bytes();
    assert!(doubted(FILE, &changed));
    assert!(doubted("another.json", &bytes), "a copy under another name");
    AppRecord::forget_seal(FILE);
    assert!(doubted(FILE, &bytes));

    // It stays so when it is written again, and what it says adds nothing to what is sure.
    let mut again = AppRecord::read(FILE, &bytes).unwrap();
    let text = serde_json::to_vec(&again).unwrap();
    AppRecord::seal(FILE, &text);
    assert!(doubted(FILE, &text));
    // Nor do names and programs, without any item to tell it by.
    let mut planted = record();
    planted.names = vec!["pluginser".into()];
    planted.programs = vec![r"C:\Orbit\pluginser.exe".into()];
    let bytes = serde_json::to_vec(&planted).unwrap();
    let read = AppRecord::read("planted.json", &bytes).unwrap();
    assert!(read.doubted && read.names.is_empty());
    let mut taken = record();
    taken.take_over(read);
    assert!(taken.names.is_empty() && taken.programs.is_empty());
    let mut sure = record();
    sure.add(item(r"C:\Zephyr", EvidenceKind::CreatedDuringInstall));
    sure.add(again.items.remove(0));
    assert!(!sure.items[0].doubted);
    assert_eq!(sure.items[0].evidence.len(), 1);
}
