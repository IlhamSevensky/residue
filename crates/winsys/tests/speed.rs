//! How long the largest parts of the registry take to read.
#![cfg(windows)]

use residue_core::system::SystemView;

#[test]
fn reading_all_components() {
    let view = residue_winsys::WindowsView::new();
    for _ in 0..2 {
        let start = std::time::Instant::now();
        let n = view.class_entries().unwrap().items.len();
        println!(
            "{n} components, file types and menu entries in {:?}",
            start.elapsed()
        );
        assert!(n > 1000);
    }
}
