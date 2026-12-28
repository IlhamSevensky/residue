// Makes the service load Windows' own DLLs only, like the app does, and names it.
const LATER: [&str; 17] = [
    "dwmapi",
    "winhttp",
    "rstrtmgr",
    "tdh",
    "msi",
    "uiautomationcore",
    "uxtheme",
    "dwrite",
    "opengl32",
    "comctl32",
    "propsys",
    "wtsapi32",
    "netapi32",
    "taskschd",
    "version",
    "userenv",
    "powrprof",
];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=RESIDUE_CHANNEL");
    let windows = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    let msvc = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    if !(windows && msvc) {
        return;
    }
    // The DLLs the program needs come from System32 only, never from next to it.
    println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    // That covers these DLLs, but not the ones they need in turn, and Windows would look
    // for those next to the program. So everything that isn't always loaded waits until
    // it is used.
    for dll in LATER {
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{dll}.dll");
    }
    println!("cargo:rustc-link-arg-bins=delayimp.lib");
    // Without a manifest of its own, one next to the program could name DLLs to load.
    let manifest = std::path::absolute("../app/assets/residue.manifest").unwrap();
    println!("cargo:rerun-if-changed={}", manifest.display());
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bins=/MANIFESTUAC:NO");
    println!(
        "cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}",
        manifest.display()
    );
    // Started from a USB stick or a shared folder, Windows keeps a copy of the program,
    // so it doesn't break when the stick is pulled out or the network is gone.
    println!("cargo:rustc-link-arg-bins=/SWAPRUN:CD");
    println!("cargo:rustc-link-arg-bins=/SWAPRUN:NET");
    // Not every build needs every one of them.
    println!("cargo:rustc-link-arg-bins=/IGNORE:4199");
    let prod = std::env::var("RESIDUE_CHANNEL").as_deref() == Ok("prod");
    let name = if prod { "Residue" } else { "Residue Staging" };
    let mut res = winresource::WindowsResource::new();
    // What Task Manager shows.
    res.set("ProductName", name)
        .set("FileDescription", &format!("{name} recorder"))
        .set("LegalCopyright", "MIT License");
    res.compile()
        .expect("could not embed the Windows resources");
}
