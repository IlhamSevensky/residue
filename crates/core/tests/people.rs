//! The folders of the other people on this PC. A program tells them only once.

use residue_core::paths::{is_someone_elses, know_people};

#[test]
fn a_moved_folder_is_someone_elses_too() {
    let bobs = r"C:\Users\Bob\Downloads\quill-setup.exe";
    let ann = r"D:\People\Ann";
    assert!(!is_someone_elses(bobs, ann));
    know_people(vec![r"C:\Users\Bob".into(), ann.into()]);
    assert!(is_someone_elses(bobs, ann));
    assert!(is_someone_elses(r"D:\People\Eve\a.txt", ann));
    for hers in [
        r"D:\People\Ann\a.txt",
        r"C:\Users\Public\a.txt",
        r"C:\Orbit\a.txt",
    ] {
        assert!(!is_someone_elses(hers, ann), "{hers}");
    }
}
