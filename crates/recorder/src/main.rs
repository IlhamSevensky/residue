//! The service that records apps on its own. It sees which programs start, listens to
//! everything while something is being installed, and writes down what came of it in its
//! own folder. Residue reads that the next time it opens.
//!
//! It runs all day, so it can do as little as possible: it has an account of its own that
//! can neither read anyone's files nor change anything outside its folder, it doesn't use
//! the internet, and it is built without the parts of Residue that remove things. What
//! it decides is in `residue-watch`, how it listens in `residue-winsys`.
#![forbid(unsafe_code)]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
mod listen;

#[cfg(windows)]
fn main() {
    let name = residue_core::channel::Channel::current().service_name();
    // Started by hand it does nothing: only Windows can start a service.
    if residue_winsys::service::run(name, listen::until_asked).is_err() {
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("The recording service runs on Windows only.");
}
