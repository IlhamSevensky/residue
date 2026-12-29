//! What is inside a folder, for one large enough that several workers share it.
#![cfg(windows)]

use std::fs;

#[test]
fn every_file_of_a_large_folder_is_counted_once() {
    let dir = std::env::temp_dir().join(format!("residue-facts-{}", std::process::id()));
    let put = |path: String, bytes: usize| {
        let path = dir.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, vec![7; bytes]).unwrap();
    };
    for n in 0..1_500 {
        put(format!(r"flat\{n}.bin"), 3);
        put(format!(r"deep\{}\{}\{n}.bin", n % 40, n % 7), 5);
    }
    for n in 0..600 {
        put(format!(r"GPUCache\{}\{n}", n % 5), 2);
        // Something of the person's in it, so it isn't taken for a cache.
        put(format!(r"More\Code Cache\{n}"), 2);
    }
    put(r"More\Code Cache\Trip.pdf".into(), 11);
    put(r"More\Local Storage\a\log".into(), 13);
    put("zephyrnote.ini".into(), 17);

    let facts = residue_winsys::folder_facts(dir.to_str().unwrap()).unwrap();
    assert!(facts.complete);
    assert_eq!(facts.files, 1_500 * 2 + 600 * 2 + 3);
    let all = 1_500 * 8 + 600 * 4 + 11 + 13 + 17;
    assert_eq!(facts.bytes, all);
    assert_eq!((facts.personal, facts.cloud), (1, 0));
    let inside = &facts.inside;
    assert_eq!(
        (inside.cache, inside.settings, inside.personal),
        (1_200, 30, 11)
    );
    let [cache] = inside.cache_folders.as_slice() else {
        panic!("{:?}", inside.cache_folders);
    };
    assert!(cache.path.ends_with(r"\GPUCache"));
    assert_eq!((cache.bytes, cache.files), (1_200, 600));

    // A removal compares two looks, so nothing may depend on which worker was first.
    for _ in 0..5 {
        let again = residue_winsys::folder_facts(dir.to_str().unwrap()).unwrap();
        assert_eq!(again, facts);
    }
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_program_with_a_file_open_is_named() {
    let dir = std::env::temp_dir().join(format!("residue-open-{}", std::process::id()));
    fs::create_dir_all(dir.join("Profile")).unwrap();
    let path = dir.join(r"Profile\mail.db");
    let open = fs::File::create(&path).unwrap();
    let names = residue_winsys::who_has_open(&dir, 100, true);
    // This test itself.
    assert_eq!(names.len(), 1, "{names:?}");
    drop(open);
    assert!(residue_winsys::who_has_open(&dir, 100, true).is_empty());
    let facts = residue_winsys::folder_facts(dir.to_str().unwrap()).unwrap();
    // Taking a file out changes the folder, but writes to no file.
    let written = facts.written_at.expect("when the file was written");
    fs::remove_file(&path).unwrap();
    fs::write(dir.join("other.txt"), "x").unwrap();
    let times = |at: &str| residue_core::time::seconds(at).unwrap();
    let after = residue_winsys::folder_facts(dir.to_str().unwrap()).unwrap();
    assert!(times(&after.written_at.unwrap()) >= times(&written));
    fs::remove_file(dir.join("other.txt")).unwrap();
    let empty = residue_winsys::folder_facts(dir.to_str().unwrap()).unwrap();
    assert!(empty.written_at.is_none() && empty.changed_at.is_some());
    fs::remove_dir_all(dir).unwrap();
}

/// What is on a drive that isn't there now is not gone, also when a folder leads to it.
#[test]
fn behind_a_link_to_a_place_that_is_not_there() {
    use residue_core::system::{PathState, SystemView};

    let dir = std::env::temp_dir().join(format!("residue-link-{}", std::process::id()));
    fs::create_dir_all(dir.join("There")).unwrap();
    let link = |name: &str, to: &str| {
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([dir.join(name).as_os_str(), to.as_ref()])
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
    };
    // As with a drive that is taken out: the place that it leads to is gone.
    let drive = dir.join("Drive");
    fs::create_dir(&drive).unwrap();
    link("Unplugged", drive.to_str().unwrap());
    fs::remove_dir(&drive).unwrap();
    link("Plugged", dir.join("There").to_str().unwrap());
    let view = residue_winsys::WindowsView::new();
    let state = |path: &str| view.path_state(dir.join(path).to_str().unwrap());
    assert_eq!(state(r"Unplugged\orbit.exe"), PathState::Unreadable);
    assert_eq!(state(r"Unplugged\bin\orbit.exe"), PathState::Unreadable);
    assert_eq!(state(r"Plugged\orbit.exe"), PathState::Missing);
    assert_eq!(state(r"There\bin\orbit.exe"), PathState::Missing);
    assert_eq!(state("Unplugged"), PathState::Exists);
    for name in ["Unplugged", "Plugged"] {
        fs::remove_dir(dir.join(name)).unwrap();
    }
    fs::remove_dir_all(&dir).unwrap();
}

/// It can lead to what another person has.
#[test]
fn nothing_is_said_of_what_a_link_leads_to() {
    let base = std::env::temp_dir().join(format!("residue-behind-{}", std::process::id()));
    let (real, link) = (base.join("real"), base.join("link"));
    fs::create_dir_all(&real).unwrap();
    fs::write(real.join("a.txt"), b"a").unwrap();
    let done = std::process::Command::new("cmd")
        .args(["/d", "/c", "mklink", "/J"])
        .args([&link, &real])
        .output()
        .unwrap();
    assert!(done.status.success());
    assert!(residue_winsys::folder_facts(real.to_str().unwrap()).is_some());
    assert!(residue_winsys::folder_facts(link.to_str().unwrap()).is_none());
    fs::remove_dir(&link).unwrap();
    fs::remove_dir_all(&base).unwrap();
}

/// Any program of the person can lead Residue to a folder that only administrators may see.
#[test]
fn files_are_looked_at_with_the_persons_rights() {
    use residue_core::system::{PathState, SystemView};
    if !residue_winsys::rights::is_elevated().unwrap() {
        return;
    }
    let all = residue_winsys::places::folder("ProgramData").unwrap();
    let dir = format!(r"{all}\ResidueTest-closed-{}", std::process::id());
    let inner = format!(r"{dir}\Merger");
    fs::create_dir_all(&inner).unwrap();
    fs::write(format!(r"{inner}\plan.txt"), b"secret").unwrap();
    let icacls = |given: &[&str]| {
        let done = std::process::Command::new("icacls")
            .arg(&dir)
            .args(given)
            .output();
        assert!(done.unwrap().status.success());
    };
    let view = residue_winsys::WindowsView::new();
    assert_eq!(view.list_files(&inner).len(), 1);
    icacls(&["/inheritance:r", "/grant", "*S-1-5-32-544:(OI)(CI)F"]);
    icacls(&["/setowner", "*S-1-5-32-544", "/T"]);
    assert!(fs::read_dir(&inner).is_ok());
    assert!(view.list_dirs(&dir).is_err() && view.list_files(&inner).is_empty());
    assert!(view.folder_facts(&dir).is_none() && view.idle_days(&inner).is_none());
    assert_eq!(view.read_text(&format!(r"{inner}\plan.txt")), None);
    assert_ne!(view.path_state(&inner), PathState::Missing);
    fs::remove_dir_all(&dir).unwrap();
}
