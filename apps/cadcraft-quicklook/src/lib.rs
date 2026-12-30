//! CADCraft's macOS Quick Look extensions: the executables of the thumbnail and preview app
//! extensions inside `CADCraft.app/Contents/PlugIns` (packaging/macos/quicklook).
//!
//! [`picture`] reads a drawing and draws it, without `unsafe` and on every system. `mac` is the
//! Objective-C side only: the Quick Look provider classes and the extension's entry point.
#![cfg_attr(target_os = "macos", deny(unsafe_code))]
#![cfg_attr(not(target_os = "macos"), forbid(unsafe_code))]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

#[cfg(target_os = "macos")]
pub mod mac;
pub mod picture;

/// What an extension's executable does where it can't run: says so and fails.
#[cfg(not(target_os = "macos"))]
pub fn not_macos(name: &str) -> std::process::ExitCode {
    eprintln!("{name} is a macOS Quick Look extension: it runs inside CADCraft.app on macOS only");
    std::process::ExitCode::FAILURE
}
