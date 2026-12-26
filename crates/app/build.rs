// Compiles the UI, and on Windows embeds the icon and file details. Staging and
// production builds get their own icon and name (see CONTRIBUTING.md).
fn main() {
    slint_build::compile("ui/app.slint").expect("Slint UI failed to compile");
    println!("cargo:rerun-if-env-changed=RESIDUE_CHANNEL");
    println!("cargo:rerun-if-changed=assets");

    let windows = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    let msvc = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    if !(windows && msvc) {
        return;
    }
    // The DLLs the program needs come from System32 only, never from next to it.
    println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    let prod = std::env::var("RESIDUE_CHANNEL").as_deref() == Ok("prod");
    let (name, icon) = if prod {
        ("Residue", "assets/residue.ico")
    } else {
        ("Residue Staging", "assets/residue-staging.ico")
    };
    let mut res = winresource::WindowsResource::new();
    res.set_icon(icon)
        .set("ProductName", name)
        .set("FileDescription", name)
        .set("LegalCopyright", "MIT License");
    res.compile()
        .expect("could not embed the Windows resources");
}
