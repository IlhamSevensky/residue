// The build channel and commit are baked in at compile time; rebuild when they change.
fn main() {
    println!("cargo:rerun-if-env-changed=RESIDUE_CHANNEL");
    println!("cargo:rerun-if-env-changed=RESIDUE_COMMIT");
}
