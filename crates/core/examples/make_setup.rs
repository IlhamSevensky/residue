//! Makes Residue's setup file from its programs: Residue itself, the recorder behind it,
//! and an ending that says so.
//! `cargo run -p residue-core --example make_setup -- residue.exe recorder.exe Setup.exe`

use residue_core::release::{self, Packed};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [program, recorder, setup] = args.as_slice() else {
        eprintln!("Usage: make_setup <program> <recorder> <setup file to make>");
        std::process::exit(2);
    };
    let [program, recorder] = [program, recorder].map(|file| {
        let bytes = std::fs::read(file).expect("the program can be read");
        assert!(bytes.starts_with(b"MZ"), "not a Windows program: {file}");
        assert!(release::unpack(&bytes).is_none(), "a setup file: {file}");
        bytes
    });
    let packed = release::pack(Packed {
        program: &program,
        recorder: &recorder,
    });
    assert!(packed.len() as u64 <= release::MAX_SETUP, "too big");
    std::fs::write(setup, packed).expect("the setup file can be written");
}
