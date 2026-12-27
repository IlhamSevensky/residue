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
