//! Makes Residue's setup file from its program: the same program with an ending that
//! says so. `cargo run -p residue-core --example make_setup -- residue.exe Setup.exe`

use residue_core::release;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [program, setup] = args.as_slice() else {
        eprintln!("Usage: make_setup <program> <setup file to make>");
        std::process::exit(2);
    };
    let program = std::fs::read(program).expect("the program can be read");
    assert!(program.starts_with(b"MZ"), "not a Windows program");
    assert!(release::unpack(&program).is_none(), "already a setup file");
    let packed = release::pack(&program);
    assert!(packed.len() as u64 <= release::MAX_SETUP, "too big");
    std::fs::write(setup, packed).expect("the setup file can be written");
}
