// Compiles the UI, and on Windows embeds the icon and file details. Staging and
// production builds get their own icon and name (see CONTRIBUTING.md).
const LATER: [&str; 18] = [
    "dwmapi",
    "winhttp",
    "crypt32",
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
    // The texts of the window are looked up by the English text alone, as in the code.
    let config = slint_build::CompilerConfiguration::new()
        .with_bundled_translations("../text/lang")
        .with_default_translation_context(slint_build::DefaultTranslationContext::None);
    slint_build::compile_with_config("ui/app.slint", config).expect("Slint UI failed to compile");
    println!("cargo:rerun-if-env-changed=RESIDUE_CHANNEL");
    println!("cargo:rerun-if-changed=assets");

    let windows = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    let msvc = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    if !(windows && msvc) {
        return;
    }
    // The DLLs the program needs come from System32 only, never from next to it.
    println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    // That covers these DLLs, but not the ones they need in turn, and Windows would look
    // for those next to the program. So everything that isn't always loaded waits until
    // it is used, after `start_safely` has run.
    for dll in LATER {
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{dll}.dll");
    }
    println!("cargo:rustc-link-arg-bins=delayimp.lib");
    // Without a manifest of its own, one next to the program could name DLLs to load.
    let manifest = std::path::absolute("assets/residue.manifest").unwrap();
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
