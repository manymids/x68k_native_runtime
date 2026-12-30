//! The window of XNR for Linux, as windows/ is for Windows: it starts
//! `xnr play`, shows its pictures, plays its sound and hands it the keys.
//!
//! It speaks the protocol of X11 itself (x11.rs) and plays the sound through a
//! player of the host (`pw-cat`, `pacat` or `aplay`, the first that is there),
//! so it needs no library beyond those of Rust. Under Wayland it runs through
//! Xwayland.
//!
//! Keys of the window: F11 keeps the state, F12 goes back to it, Scroll Lock
//! makes the arrows, Z and X the stick of port 0 or keys again.

#[cfg(unix)]
mod app;
#[cfg(unix)]
mod child;
#[cfg(unix)]
mod keys;
#[cfg(unix)]
mod x11;

#[cfg(unix)]
fn main() -> std::process::ExitCode {
    app::main()
}

/// The window of Windows is windows/, and this one is only for the X Window System.
#[cfg(not(unix))]
fn main() -> std::process::ExitCode {
    eprintln!("xnr-window of crates/xnr-linux runs only with the X Window System; on Windows use windows/");
    std::process::ExitCode::from(2)
}
